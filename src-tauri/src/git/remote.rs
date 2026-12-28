//! Fetch, pull and push: through the git program where there is one (see
//! net.rs), otherwise through libgit2, with SSH agent/key and
//! credential-helper auth.

use super::net::Force;
use super::undo;
use super::{advance_head, err, head_branch, open, tracked_clean, Error, Result};
use git2::{AutotagOption, BranchType, CertificateCheckStatus, Config, Cred, CredentialType, FetchOptions, FetchPrune, PushOptions, RemoteCallbacks, Repository};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

#[derive(Deserialize, Clone, Debug)]
pub struct Creds {
    pub username: String,
    pub password: String,
}

/// Receives human-readable progress lines ("Receiving objects 40%").
pub type Progress = Option<Arc<dyn Fn(String) + Send + Sync>>;

thread_local! {
    static WANTED_PASSWORD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Turn libgit2 authentication failures into AUTH_REQUIRED, so the UI can ask
/// for a username and password (or token) and retry.
pub fn map_auth(e: git2::Error) -> Error {
    let wanted = WANTED_PASSWORD.with(|w| w.get());
    if wanted && (e.code() == git2::ErrorCode::Auth || e.class() == git2::ErrorClass::Http || e.message().to_lowercase().contains("auth")) {
        return Error::AuthRequired(e.message().to_string());
    }
    if e.code() == git2::ErrorCode::Auth || e.message().contains("authentication") {
        return Error::Msg(format!(
            "Authentication failed: {}\n\nFor SSH remotes, make sure your key is loaded with ssh-add.",
            e.message()
        ));
    }
    match network_problem(e.message()) {
        Some(plain) => Error::Msg(format!("{plain}\n\n{}", e.message())),
        None => e.into(),
    }
}

/// Plain words for the network failures libgit2 reports in its own terms,
/// with what to check. The original message follows, for the details.
pub fn network_problem(msg: &str) -> Option<String> {
    let m = msg.to_lowercase();
    // libgit2's, ssh's and curl's ways of saying it, with the server's name.
    for says in ["resolve address for ", "Could not resolve hostname ", "Could not resolve host: "] {
        if let Some(rest) = msg.find(says).map(|i| &msg[i + says.len()..]) {
            let host = rest.split([':', ' ', '\n']).next().unwrap_or("").trim();
            return Some(format!("Couldn't find the server {host}. Check your internet connection, or the remote's URL."));
        }
    }
    if m.contains("could not resolve host") || m.contains("name or service not known") || m.contains("nodename nor servname") {
        return Some("Couldn't find the server. Check your internet connection, or the remote's URL.".into());
    }
    if m.contains("connection refused") || m.contains("failed to connect") || m.contains("network is unreachable") || m.contains("no route to host") {
        return Some("Couldn't connect to the server. Check your internet connection (and VPN, if it needs one).".into());
    }
    if m.contains("timed out") {
        return Some("The server took too long to answer. Check your connection and try again.".into());
    }
    if m.contains("status code: 404")
        || m.contains("repository not found")
        || m.contains("does not appear to be a git repository")
        || m.contains("could not be found or you don't have permission")
        || (m.contains("not found") && m.contains("http")) {
        return Some("The server has no repository at that URL. Check the remote's URL, and that you have access to it.".into());
    }
    if m.contains("status code: 5") || m.contains("returned error: 5") {
        return Some("The server had a problem. Try again in a while.".into());
    }
    None
}

pub fn callbacks(config: Config, creds: Option<Creds>, progress: Progress) -> RemoteCallbacks<'static> {
    WANTED_PASSWORD.with(|w| w.set(false));
    let mut cb = RemoteCallbacks::new();
    let home = dirs::home_dir().unwrap_or_default();
    let keys: Vec<_> = ["id_ed25519", "id_ecdsa", "id_rsa"].iter().map(|k| home.join(".ssh").join(k)).filter(|p| p.exists()).collect();
    let mut tried_agent = false;
    let mut key_idx = 0usize;
    let mut tried_creds = false;
    let mut tried_helper = false;
    let mut attempts = 0;
    cb.credentials(move |url, user_from_url, allowed| {
        attempts += 1;
        if attempts > 10 {
            return Err(git2::Error::from_str("authentication failed"));
        }
        let user = user_from_url.unwrap_or("git");
        if allowed.contains(CredentialType::SSH_KEY) {
            if !tried_agent {
                tried_agent = true;
                if let Ok(c) = Cred::ssh_key_from_agent(user) {
                    return Ok(c);
                }
            }
            while key_idx < keys.len() {
                let k = &keys[key_idx];
                key_idx += 1;
                let pass = creds.as_ref().map(|c| c.password.as_str());
                if let Ok(c) = Cred::ssh_key(user, None, k, pass) {
                    return Ok(c);
                }
            }
        }
        if allowed.contains(CredentialType::USER_PASS_PLAINTEXT) {
            WANTED_PASSWORD.with(|w| w.set(true));
            if let (Some(c), false) = (&creds, tried_creds) {
                tried_creds = true;
                return Cred::userpass_plaintext(&c.username, &c.password);
            }
            if !tried_helper && creds.is_none() {
                tried_helper = true;
                if let Ok(c) = Cred::credential_helper(&config, url, user_from_url) {
                    return Ok(c);
                }
            }
        }
        if allowed.contains(CredentialType::USERNAME) {
            return Cred::username(user);
        }
        if allowed.contains(CredentialType::DEFAULT) && attempts < 3 {
            return Cred::default();
        }
        Err(git2::Error::from_str("authentication failed"))
    });
    cb.certificate_check(|_, _| Ok(CertificateCheckStatus::CertificatePassthrough));
    if let Some(p) = progress {
        let p1 = p.clone();
        let mut last = 0usize;
        cb.transfer_progress(move |s| {
            let total = s.total_objects().max(1);
            let pct = s.received_objects() * 100 / total;
            if pct != last {
                last = pct;
                p1(format!("Receiving objects {pct}%"));
            }
            true
        });
        let p2 = p.clone();
        cb.push_transfer_progress(move |cur, total, _| {
            if let Some(pct) = (cur * 100).checked_div(total) {
                p2(format!("Uploading objects {pct}%"));
            }
        });
        cb.sideband_progress(move |data| {
            let line = String::from_utf8_lossy(data);
            if let Some(l) = line.split(['\r', '\n']).rfind(|l| !l.trim().is_empty()) {
                p(l.trim().to_string());
            }
            true
        });
    }
    cb
}

/// A remote that's a folder on this computer and isn't there. libgit2 calls
/// that an "unsupported URL protocol", which sends people looking in the
/// wrong place.
pub fn check_local_url(url: &str, what: &str) -> Result<()> {
    let path = url.strip_prefix("file://").unwrap_or(url);
    let b = path.as_bytes();
    let absolute = path.starts_with('/') || (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'));
    if absolute && !std::path::Path::new(path).exists() {
        return err(format!("There's no repository at {path}{what}. Check the URL."));
    }
    Ok(())
}

/// `key`: the path the UI knows the repository by, to report progress and
/// stop it. `quiet`: work nobody asked for (the automatic fetch), which asks
/// nothing and runs no program the repository's own config names.
fn fetch_one(repo: &Repository, key: &str, name: &str, prune: bool, quiet: bool, creds: Option<Creds>, progress: Progress) -> Result<()> {
    let mut remote = repo.find_remote(name)?;
    check_local_url(remote.url().unwrap_or(""), &format!(", where {name} points (Repository settings → Remotes)"))?;
    let with_git = super::net::usable(repo, quiet);
    let mut fo = FetchOptions::new();
    if !with_git {
        let config = if quiet { Config::open_default()? } else { repo.config()? };
        fo.remote_callbacks(callbacks(config, creds.clone(), progress.clone()));
        fo.download_tags(AutotagOption::Auto);
        if prune {
            fo.prune(FetchPrune::On);
        }
    }
    let specs: [&str; 0] = [];
    // Another Git program updating the same refs (an editor's auto-fetch, a
    // terminal) holds their lock files for a moment: wait and try again rather
    // than fail. A dropped connection gets one more try too.
    let mut net_retried = false;
    for attempt in 0.. {
        let (e, said) = if with_git {
            match super::net::fetch(key, name, &[], prune, quiet, creds.clone(), &progress) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    let said = e.to_string();
                    (e, said)
                }
            }
        } else {
            match remote.fetch(&specs, Some(&mut fo), None) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    let said = e.message().to_string();
                    (if e.code() == git2::ErrorCode::Locked { Error::Git(e) } else { map_auth(e) }, said)
                }
            }
        };
        let locked = is_lock_error(&said) || matches!(&e, Error::Git(g) if g.code() == git2::ErrorCode::Locked);
        if locked {
            if attempt >= 4 {
                return Err(lock_error(repo, &said));
            }
            std::thread::sleep(Duration::from_millis(200 << attempt));
        } else if is_transient(&said) && !matches!(e, Error::AuthRequired(_)) && !net_retried {
            net_retried = true;
            std::thread::sleep(Duration::from_secs(1));
        } else {
            return Err(e);
        }
    }
    unreachable!()
}

/// One remote operation at a time per repository: Fetch all, the background
/// fetch, a pull and a push of the same repository wait for each other
/// instead of colliding on Git's lock files. Keyed by the shared .git folder,
/// so a repository's worktrees take turns too.
fn repo_lock(repo: &Repository) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let dir = repo.commondir();
    let key = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    LOCKS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_default().clone()
}

/// Hold `lock` (from repo_lock) for as long as the returned guard lives.
fn hold(lock: &Mutex<()>) -> std::sync::MutexGuard<'_, ()> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

fn is_lock_error(said: &str) -> bool {
    ["Failed to lock file", ".lock' for writing", ".lock': File exists", "cannot lock ref"].iter().any(|p| said.contains(p))
}

/// A dropped or timed-out connection, worth one more try. Not a refused
/// sign-in, a bad certificate or a missing repository: those won't change.
fn is_transient(said: &str) -> bool {
    let m = said.to_lowercase();
    if ["auth", "certificate", "status code: 4", "permission denied", "cancelled:"].iter().any(|p| m.contains(p)) {
        return false;
    }
    ["timed out", "connection reset", "early eof", "unexpected disconnect", "broken pipe", "connection was reset", "transfer closed"]
        .iter()
        .any(|p| m.contains(p))
}

/// Still locked after waiting: most likely a Git program that crashed left
/// its lock file behind. Say which file, and what to do.
fn lock_error(repo: &Repository, said: &str) -> Error {
    let quoted: Vec<&str> = said.split('\'').skip(1).step_by(2).collect();
    let file = quoted.iter().find(|q| q.ends_with(".lock")).or(quoted.first()).map(|q| q.to_string());
    let name = repo.workdir().and_then(|w| w.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "this repository".into());
    Error::Msg(match file {
        Some(f) => format!(
            "Another Git program is updating {name} (an editor's auto-fetch, perhaps), so it couldn't be fetched. Try again in a moment.\n\nIf this keeps happening, a Git program that crashed left a lock file behind: close other Git programs and delete {f}"
        ),
        None => format!("Another Git program is updating {name}, so it couldn't be fetched. Try again in a moment.\n\n{said}"),
    })
}

/// A remote branch a fetch moved or brought in, as Tower reports them.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BranchNews {
    /// "origin/feature".
    pub name: String,
    /// Commits it has now that it didn't have (for a new branch: the ones
    /// on no other branch). Capped at NEWS_CAP.
    pub commits: usize,
    /// It didn't exist before the fetch.
    pub created: bool,
    /// It was force-pushed: some of its old commits are gone from it.
    pub forced: bool,
}

/// Counting stops here: "1000+ new commits" says enough.
pub const NEWS_CAP: usize = 1000;

/// Every remote-tracking branch and where it points (symbolic ones like origin/HEAD left out).
fn remote_tips(repo: &Repository) -> HashMap<String, git2::Oid> {
    let mut out = HashMap::new();
    if let Ok(refs) = repo.references_glob("refs/remotes/*") {
        for r in refs.flatten() {
            if r.kind() != Some(git2::ReferenceType::Direct) {
                continue;
            }
            if let (Ok(name), Some(oid)) = (r.shorthand(), r.target()) {
                if !name.ends_with("/HEAD") {
                    out.insert(name.to_string(), oid);
                }
            }
        }
    }
    out
}

/// What changed among the remote branches between two snapshots.
fn news_between(repo: &Repository, before: &HashMap<String, git2::Oid>, after: &HashMap<String, git2::Oid>) -> Vec<BranchNews> {
    let count = |push: git2::Oid, hide: &[git2::Oid]| -> usize {
        let Ok(mut walk) = repo.revwalk() else { return 0 };
        if walk.push(push).is_err() {
            return 0;
        }
        for h in hide {
            let _ = walk.hide(*h);
        }
        walk.take(NEWS_CAP).count()
    };
    // For a new branch: what's on no other branch, local or remote.
    let locals: Vec<git2::Oid> = repo
        .branches(Some(BranchType::Local))
        .map(|it| it.flatten().filter_map(|(b, _)| b.get().target()).collect())
        .unwrap_or_default();
    // Counting a new branch's own commits walks past every other branch: for
    // a first fetch that brings in dozens of branches, just name them.
    let created = after.keys().filter(|n| !before.contains_key(*n)).count();
    let mut news: Vec<BranchNews> = after
        .iter()
        .filter_map(|(name, &new)| match before.get(name) {
            Some(&old) if old == new => None,
            Some(&old) => Some(BranchNews {
                name: name.clone(),
                commits: count(new, &[old]),
                created: false,
                forced: !repo.graph_descendant_of(new, old).unwrap_or(true),
            }),
            None if created > 25 => Some(BranchNews { name: name.clone(), commits: 0, created: true, forced: false }),
            None => {
                let others: Vec<git2::Oid> = after.iter().filter(|(n, _)| *n != name).map(|(_, &o)| o).chain(locals.iter().copied()).collect();
                Some(BranchNews { name: name.clone(), commits: count(new, &others), created: true, forced: false })
            }
        })
        .collect();
    news.sort_by(|a, b| b.commits.cmp(&a.commits).then_with(|| a.name.cmp(&b.name)));
    news
}

/// Fetch one remote, or all remotes when `remote` is None, and say what's
/// new: every remote branch that moved or appeared, whichever is checked out.
pub fn fetch(repo_path: &str, remote: Option<&str>, prune: bool, creds: Option<Creds>, progress: Progress) -> Result<Vec<BranchNews>> {
    fetch_as(repo_path, remote, prune, false, creds, progress)
}

/// Fetch for the person, or (`quiet`) on Arbor's own initiative: see `fetch_one`.
pub fn fetch_as(repo_path: &str, remote: Option<&str>, prune: bool, quiet: bool, creds: Option<Creds>, progress: Progress) -> Result<Vec<BranchNews>> {
    let repo = open(repo_path)?;
    let names: Vec<String> = match remote {
        Some(r) => vec![r.to_string()],
        None => repo.remotes()?.iter().flatten().flatten().map(|s| s.to_string()).collect(),
    };
    if names.is_empty() {
        return err("This repository has no remotes.");
    }
    let lock = repo_lock(&repo);
    let _turn = hold(&lock);
    let before = remote_tips(&repo);
    for n in names {
        fetch_one(&repo, repo_path, &n, prune, quiet, creds.clone(), progress.clone())?;
    }
    Ok(news_between(&repo, &before, &remote_tips(&repo)))
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PullOutcome {
    /// up-to-date | fast-forward | merged | rebased | conflicts
    pub result: String,
    pub conflicts: Vec<String>,
    /// The branch pulled from ("origin/main").
    pub from: String,
    /// Local changes stashed to make room for the pull (`autostash`):
    /// "restored" (put back), "kept" (the pull stopped on conflicts, so they
    /// wait in the stash list), "conflicted" (putting them back conflicted:
    /// marked in the files, and kept in the stash list too). None when
    /// nothing was stashed.
    pub stash: Option<String>,
}

/// Pull the current branch's upstream.
pub fn pull(repo_path: &str, rebase: bool, creds: Option<Creds>, progress: Progress) -> Result<PullOutcome> {
    pull_from(repo_path, None, rebase, false, creds, progress)
}

/// Split "origin/feature/x" into its remote ("origin") and branch
/// ("feature/x"), by the repository's remotes (the longest that fits, as
/// remote names can contain slashes too).
pub fn split_remote_branch(repo: &Repository, full: &str) -> Option<(String, String)> {
    let remotes = repo.remotes().ok()?;
    remotes
        .iter()
        .filter_map(|r| r.ok().flatten())
        .filter(|r: &&str| full.len() > r.len() + 1 && full.starts_with(r) && full.as_bytes()[r.len()] == b'/')
        .max_by_key(|r| r.len())
        .map(|r| (r.to_string(), full[r.len() + 1..].to_string()))
}

/// Pull into the current branch: fetch, then bring in `from` (a remote
/// branch such as "origin/feature"; None: the branch's upstream) by
/// fast-forward if possible, else by merging or (`rebase`) rebasing onto it.
/// `autostash`: put uncommitted changes aside first and back afterwards, as
/// a merge or rebase needs a clean working copy.
pub fn pull_from(repo_path: &str, from: Option<&str>, rebase: bool, autostash: bool, creds: Option<Creds>, progress: Progress) -> Result<PullOutcome> {
    let repo = open(repo_path)?;
    let Some(branch) = head_branch(&repo) else {
        return err("Check out a branch before pulling.");
    };
    if repo.state() != git2::RepositoryState::Clean {
        return err("Finish or abort the operation in progress first.");
    }
    super::rebase::require_not_paused(&repo)?;
    let lock = repo_lock(&repo);
    let _turn = hold(&lock);
    let source = match from {
        Some(f) => {
            let (remote, name) = split_remote_branch(&repo, f)
                .ok_or_else(|| Error::Msg(format!("'{f}' isn't a branch of one of this repository's remotes.")))?;
            fetch_one(&repo, repo_path, &remote, true, false, creds, progress)?;
            let full = format!("{remote}/{name}");
            repo.find_branch(&full, BranchType::Remote)
                .map_err(|_| Error::Msg(format!("{remote} has no branch '{name}' (any more).")))?;
            full
        }
        None => {
            let refname = format!("refs/heads/{branch}");
            let remote = repo
                .branch_upstream_remote(&refname)
                .ok()
                .and_then(|b| b.as_str().ok().map(|s| s.to_string()))
                .ok_or_else(|| Error::Msg(format!("'{branch}' doesn't track a remote branch. Push it first, or set its upstream.")))?;
            fetch_one(&repo, repo_path, &remote, true, false, creds, progress)?;
            let b = repo.find_branch(&branch, BranchType::Local)?;
            let up = b.upstream().map_err(|_| Error::Msg(format!("The upstream of '{branch}' no longer exists on {remote}.")))?;
            let name = up.name()?.unwrap_or("").to_string();
            name
        }
    };
    let up_oid = repo.find_branch(&source, BranchType::Remote)?.get().target().ok_or_else(|| Error::Msg(format!("{source} doesn't point at a commit.")))?;
    let head = repo.head()?.peel_to_commit()?;
    let annotated = repo.find_annotated_commit(up_oid)?;
    let (analysis, _) = repo.merge_analysis(&[&annotated])?;
    let outcome = |result: &str, conflicts: Vec<String>, stash: Option<&str>| PullOutcome {
        result: result.into(),
        conflicts,
        from: source.clone(),
        stash: stash.map(str::to_string),
    };
    if analysis.is_up_to_date() {
        return Ok(outcome("up-to-date", vec![], None));
    }

    // Uncommitted changes in the way: put them aside (tracked files only,
    // like git's --autostash; untracked files stay where they are).
    let stashed = autostash && !tracked_clean(&repo)?;
    if stashed {
        super::stash::save(repo_path, Some(&format!("Changes stashed to pull {source}")), false, false, true)?;
    }
    let journal = undo::newest(&repo);
    let integrated = (|| -> Result<(String, Vec<String>)> {
        if analysis.is_fast_forward() {
            advance_head(&repo, up_oid, &format!("pull: fast-forward to {source}"))?;
            undo::record_head_move(&repo, format!("Pull {source}"), Some(head.id()), "keep");
            super::hooks::post_merge(&repo, false);
            Ok(("fast-forward".into(), vec![]))
        } else if rebase {
            let r = super::rebase::rebase(repo_path, &source)?;
            Ok((r.result.into(), r.conflicts))
        } else {
            let m = super::merge::merge(repo_path, &source, false)?;
            Ok((m.result.into(), m.conflicts))
        }
    })();
    let (result, conflicts) = match integrated {
        Ok(r) => {
            // Undo shows it as the pull it was, not the merge or rebase inside.
            let how = if r.0 == "rebased" { " with rebase" } else { "" };
            undo::relabel_newest(&repo, &journal, format!("Pull {source} into {branch}{how}"));
            r
        }
        Err(e) => {
            // Nothing happened: put the changes back where they were.
            if stashed {
                let _ = super::stash::pop(repo_path, 0, true);
            }
            return Err(e);
        }
    };
    if !stashed {
        return Ok(outcome(&result, conflicts, None));
    }
    if result == "conflicts" {
        return Ok(outcome(&result, conflicts, Some("kept")));
    }
    match super::stash::pop(repo_path, 0, true) {
        Ok(()) => Ok(outcome(&result, conflicts, Some("restored"))),
        Err(_) => Ok(outcome(&result, conflicts, Some("conflicted"))),
    }
}

/// The remote to push through. libgit2 pushes to a remote's fetch URL even
/// when it has a separate push URL (remote.<name>.pushurl), unlike git, so
/// for those we push through an anonymous remote made from the push URL.
/// The bool says whether that happened (remote-tracking branches then have
/// to be updated by hand).
fn push_remote<'r>(repo: &'r Repository, name: &str) -> Result<(git2::Remote<'r>, bool)> {
    let r = repo.find_remote(name)?;
    let url = r.pushurl().ok().flatten().or(r.url().ok()).unwrap_or("").to_string();
    check_local_url(&url, &format!(", where {name} pushes (Repository settings → Remotes)"))?;
    match r.pushurl().ok().flatten().map(str::to_string) {
        Some(push) if Some(push.as_str()) != r.url().ok() => Ok((repo.remote_anonymous(&push)?, true)),
        _ => Ok((r, false)),
    }
}

/// After pushing through an anonymous remote: move `refs/remotes/<remote>/…`
/// the way a normal push would have.
fn update_tracking(repo: &Repository, remote: &str, specs: &[String]) -> Result<()> {
    for spec in specs {
        let spec = spec.trim_start_matches('+');
        let Some((src, dst)) = spec.split_once(':') else { continue };
        let Some(name) = dst.strip_prefix("refs/heads/") else { continue };
        let tracking = format!("refs/remotes/{remote}/{name}");
        if src.is_empty() {
            if let Ok(mut r) = repo.find_reference(&tracking) {
                r.delete()?;
            }
        } else {
            let target = repo.revparse_single(src)?.peel_to_commit()?.id();
            repo.reference(&tracking, target, true, &format!("update by push to {remote}"))?;
        }
    }
    Ok(())
}

/// Push through git, which runs the pre-push hook, uploads Git LFS files and
/// checks a lease with the server in one go; or do each of those here.
#[allow(clippy::too_many_arguments)]
fn push_refspecs(repo: &Repository, key: &str, remote: &str, specs: &[String], force: &Force, skip_hooks: bool, creds: Option<Creds>, progress: Progress) -> Result<()> {
    let (mut r, anonymous) = push_remote(repo, remote)?;
    if super::net::usable(repo, false) {
        return super::net::push(key, remote, specs, force, skip_hooks, creds, &progress);
    }
    let url = r.url().unwrap_or("").to_string();
    if let Force::Lease { branch, expect } = force {
        let actual = remote_tip(repo, remote, branch, creds.clone(), progress.clone())?;
        if actual.is_some() && actual.map(|o| o.to_string()) != *expect {
            return err(format!("LEASE:{}", branch.trim_start_matches("refs/heads/")));
        }
    }
    let specs: Vec<String> = specs.iter().map(|s| if *force == Force::No { s.clone() } else { format!("+{s}") }).collect();
    let specs = specs.as_slice();
    if !skip_hooks {
        let zero = git2::Oid::ZERO_SHA1.to_string();
        let id = |name: &str| repo.revparse_single(name).ok().map(|o| o.id().to_string()).unwrap_or_else(|| zero.clone());
        let updates: String = specs
            .iter()
            .filter_map(|s| s.trim_start_matches('+').split_once(':'))
            .map(|(src, dst)| {
                let there = id(&dst.replace("refs/heads/", &format!("refs/remotes/{remote}/")));
                if src.is_empty() { format!("(delete) {zero} {dst} {there}\n") } else { format!("{src} {} {dst} {there}\n", id(src)) }
            })
            .collect();
        super::hooks::pre_push(repo, remote, &url, &updates)?;
    }
    let rejected: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(vec![]));
    let rej = rejected.clone();
    let mut cb = callbacks(repo.config()?, creds, progress);
    cb.push_update_reference(move |refname, status| {
        if let Some(s) = status {
            rej.lock().unwrap().push(format!("{refname}: {s}"));
        }
        Ok(())
    });
    let mut po = PushOptions::new();
    po.remote_callbacks(cb);
    let pushed = r.push(specs, Some(&mut po));
    // libgit2 can't push to a repository with a working tree on this
    // computer; git can (when that repository allows it). Nor, on Windows,
    // to a folder with nothing new for it twice: the empty pack it writes
    // each time is there already, and read-only.
    if let Err(e) = &pushed {
        if e.message().contains("non-bare") || e.message().contains("rename lockfile") {
            return push_with_git(repo, remote, specs);
        }
    }
    pushed.map_err(|e| {
        let m = e.message().to_lowercase();
        if e.code() == git2::ErrorCode::NotFastForward || m.contains("non-fast") || m.contains("fastforward") || m.contains("fast-forward") || m.contains("not present locally") {
            Error::Msg(format!("REJECTED:The remote has commits you don't have. Pull first, or force push. ({})", e.message()))
        } else {
            map_auth(e)
        }
    })?;
    let rej = rejected.lock().unwrap();
    if !rej.is_empty() {
        return err(format!("The server refused the push:\n{}", rej.join("\n")));
    }
    if anonymous {
        update_tracking(repo, remote, specs)?;
    }
    Ok(())
}

/// Push to a repository with a working tree on this computer, where net.rs
/// isn't used: git also updates the remote-tracking branches.
fn push_with_git(repo: &Repository, remote: &str, specs: &[String]) -> Result<()> {
    let dir = repo.workdir().unwrap_or(repo.path());
    let out = crate::platform::quiet_command("git")
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        // (The pre-push hook has had its say.)
        .args(["push", "--no-verify"])
        // A remote can't be mistaken for an option, whatever it's called.
        .arg("--")
        .arg(remote)
        .args(specs)
        .output()
        .map_err(|_| Error::Msg("Arbor can't push to a repository that has a working tree (a non-bare repository) on this computer, and git isn't installed to do it instead.".into()))?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr);
    let text = text.lines().map(|l| l.trim_start_matches("remote: ").trim_start_matches("error: ").trim()).filter(|l| !l.is_empty() && !l.starts_with("To ") && !l.starts_with("hint:")).collect::<Vec<_>>().join("\n");
    if text.contains("non-fast-forward") || text.contains("fetch first") {
        return err(format!("REJECTED:The remote has commits you don't have. Pull first, or force push. ({text})"));
    }
    if text.contains("checked out") || text.contains("denyCurrentBranch") {
        return err(format!("That branch is checked out in the remote repository, which refuses pushes to it. Push to another branch, or make the remote a bare repository.\n({text})"));
    }
    err(format!("The push failed:\n{text}"))
}

/// Repositories with a push under way: one push at a time per repository
/// (two tabs can still push to different repositories at once).
static PUSHING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Holds a repository's place in PUSHING until dropped, even on an early return.
struct PushGuard(String);
impl PushGuard {
    fn take(repo_path: &str) -> Option<PushGuard> {
        let key = std::fs::canonicalize(repo_path).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| repo_path.to_string());
        let mut busy = PUSHING.lock().unwrap_or_else(|e| e.into_inner());
        if busy.contains(&key) {
            return None;
        }
        busy.push(key.clone());
        Some(PushGuard(key))
    }
}
impl Drop for PushGuard {
    fn drop(&mut self) {
        PUSHING.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| k != &self.0);
    }
}

/// Where `refname` points on the remote right now (None: it doesn't exist there).
fn remote_tip(repo: &Repository, remote: &str, refname: &str, creds: Option<Creds>, progress: Progress) -> Result<Option<git2::Oid>> {
    let (mut r, _) = push_remote(repo, remote)?;
    let cb = callbacks(repo.config()?, creds, progress);
    let conn = r.connect_auth(git2::Direction::Push, Some(cb), None).map_err(map_auth)?;
    let tip = conn.list()?.iter().find(|h| h.name() == refname).map(|h| h.oid());
    Ok(tip)
}

/// `lease`: with `force`, only replace the server's branch if it's still
/// where the last fetch saw it.
#[allow(clippy::too_many_arguments)]
pub fn push(
    repo_path: &str,
    branch: Option<&str>,
    remote: Option<&str>,
    force: bool,
    lease: bool,
    set_upstream: bool,
    skip_hooks: bool,
    creds: Option<Creds>,
    progress: Progress,
) -> Result<String> {
    push_to(repo_path, branch, remote, None, force, lease, set_upstream, skip_hooks, creds, progress)
}

/// Push to the remote's branch `to`, whatever it's called here. (Without
/// one: the branch this one tracks, or the branch of the same name, which
/// it tracks from then on if it tracked nothing.)
#[allow(clippy::too_many_arguments)]
pub fn push_to(
    repo_path: &str,
    branch: Option<&str>,
    remote: Option<&str>,
    to: Option<&str>,
    force: bool,
    lease: bool,
    set_upstream: bool,
    skip_hooks: bool,
    creds: Option<Creds>,
    progress: Progress,
) -> Result<String> {
    if let Some(to) = to {
        super::branches::validate_name(to)?;
    }
    let Some(_guard) = PushGuard::take(repo_path) else {
        return err("A push is already running in this repository.");
    };
    (|| {
        let repo = open(repo_path)?;
        let lock = repo_lock(&repo);
        let _turn = hold(&lock);
        let branch = match branch {
            Some(b) => b.to_string(),
            None => head_branch(&repo).ok_or_else(|| Error::Msg("Check out a branch before pushing.".into()))?,
        };
        let refname = format!("refs/heads/{branch}");
        let upstream_remote = repo.branch_upstream_remote(&refname).ok().and_then(|b| b.as_str().ok().map(|s| s.to_string()));
        let remotes: Vec<String> = repo.remotes()?.iter().flatten().flatten().map(|s| s.to_string()).collect();
        let remote = remote
            .map(|s| s.to_string())
            .or(upstream_remote.clone())
            .or_else(|| remotes.iter().find(|r| *r == "origin").cloned())
            .or_else(|| remotes.first().cloned())
            .ok_or_else(|| Error::Msg("This repository has no remotes. Add one first.".into()))?;
        // Push to the upstream branch's name when it lives on this remote.
        let dest = if to.is_some() {
            None
        } else if upstream_remote.as_deref() == Some(remote.as_str()) {
            repo.branch_upstream_name(&refname).ok().and_then(|b| b.as_str().ok().map(|s| s.to_string()))
        } else {
            None
        };
        let dest_ref = dest
            .and_then(|d| d.strip_prefix(&format!("refs/remotes/{remote}/")).map(|s| format!("refs/heads/{s}")))
            .unwrap_or_else(|| to.map(|t| format!("refs/heads/{t}")).unwrap_or_else(|| refname.clone()));
        // Force with lease: only overwrite the remote branch if it's still where
        // we last saw it (our remote-tracking branch). If someone pushed since
        // our last fetch, their commits would be lost, so refuse instead.
        let short = dest_ref.trim_start_matches("refs/heads/");
        let force = match (force, lease) {
            (false, _) => Force::No,
            (true, false) => Force::Yes,
            (true, true) => Force::Lease {
                branch: dest_ref.clone(),
                expect: repo.find_reference(&format!("refs/remotes/{remote}/{short}")).ok().and_then(|r| r.target()).map(|o| o.to_string()),
            },
        };
        push_refspecs(&repo, repo_path, &remote, &[format!("{refname}:{dest_ref}")], &force, skip_hooks, creds, progress).map_err(|e| match e {
            Error::Msg(m) if m.starts_with("LEASE:") => Error::Msg(format!(
                "LEASE:{remote}/{short} has commits you haven't fetched: someone else pushed since you last fetched. \
                 Force pushing now would delete their work."
            )),
            e => e,
        })?;
        if set_upstream || (to.is_none() && upstream_remote.is_none()) {
            let mut b = repo.find_branch(&branch, BranchType::Local)?;
            let short_dest = dest_ref.trim_start_matches("refs/heads/");
            let _ = b.set_upstream(Some(&format!("{remote}/{short_dest}")));
        }
        Ok(format!("{remote}/{}", dest_ref.trim_start_matches("refs/heads/")))
    })()
}

pub fn push_tag(repo_path: &str, tag: &str, remote: &str, creds: Option<Creds>, progress: Progress) -> Result<()> {
    let repo = open(repo_path)?;
    if repo.find_reference(&format!("refs/tags/{tag}")).is_err() {
        return err(format!("There's no tag called '{tag}'."));
    }
    let lock = repo_lock(&repo);
    let _turn = hold(&lock);
    push_refspecs(&repo, repo_path, remote, &[format!("refs/tags/{tag}:refs/tags/{tag}")], &Force::No, false, creds, progress)
}

/// Push every tag the remote doesn't have. Those it has stay as they are
/// there; when they're something else here, the error names them.
pub fn push_tags(repo_path: &str, remote: &str, creds: Option<Creds>, progress: Progress) -> Result<()> {
    let repo = open(repo_path)?;
    let lock = repo_lock(&repo);
    let _turn = hold(&lock);
    if repo.tag_names(None)?.is_empty() {
        return Ok(());
    }
    if super::net::usable(&repo, false) {
        return push_refspecs(&repo, repo_path, remote, &["refs/tags/*:refs/tags/*".into()], &Force::No, false, creds, progress);
    }
    let there = {
        let (mut r, _) = push_remote(&repo, remote)?;
        let cb = callbacks(repo.config()?, creds.clone(), progress.clone());
        let conn = r.connect_auth(git2::Direction::Push, Some(cb), None).map_err(map_auth)?;
        let there: HashMap<String, git2::Oid> = conn.list()?.iter().map(|h| (h.name().to_string(), h.oid())).collect();
        there
    };
    let (mut new, mut other) = (vec![], vec![]);
    for r in repo.references_glob("refs/tags/*")?.flatten() {
        let (Ok(name), Some(id)) = (r.name(), r.target()) else { continue };
        match there.get(name) {
            None => new.push(format!("{name}:{name}")),
            Some(o) if *o != id => other.push(name.to_string()),
            Some(_) => {}
        }
    }
    if !new.is_empty() {
        push_refspecs(&repo, repo_path, remote, &new, &Force::No, false, creds, progress)?;
    }
    if other.is_empty() { Ok(()) } else { Err(tags_differ(&other)) }
}

/// Why tags weren't pushed that the remote has, pointing somewhere else.
pub fn tags_differ(names: &[String]) -> Error {
    let names: Vec<&str> = names.iter().map(|n| n.trim_start_matches("refs/tags/")).collect();
    Error::Msg(match names.as_slice() {
        [one] => format!("The remote has a tag {one} already, on something else. To replace it, delete it on the remote first."),
        all => format!("The remote has these tags already, on something else: {}. To replace them, delete them on the remote first.", all.join(", ")),
    })
}

/// Check out a pull (or merge) request: `server_ref` is where the server
/// keeps it ("refs/pull/12/head"), `branch` the local branch it goes on.
/// Checking it out again brings that branch up to date.
pub fn checkout_request(repo_path: &str, remote: &str, server_ref: &str, branch: &str, creds: Option<Creds>, progress: Progress) -> Result<()> {
    const FETCHED: &str = "refs/arbor/request";
    let repo = open(repo_path)?;
    let oid = {
        let lock = repo_lock(&repo);
        let _turn = hold(&lock);
        let spec = format!("+{server_ref}:{FETCHED}");
        let missing = || Error::Msg(format!("{remote} has no request with that number."));
        if super::net::usable(&repo, false) {
            super::net::fetch(repo_path, remote, &[spec], false, false, creds, &progress).map_err(|e| {
                if e.to_string().contains("couldn't find remote ref") { missing() } else { e }
            })?;
        } else {
            let mut fo = FetchOptions::new();
            fo.remote_callbacks(callbacks(repo.config()?, creds, progress));
            fo.download_tags(AutotagOption::None);
            repo.find_remote(remote)?.fetch(&[&spec], Some(&mut fo), None).map_err(map_auth)?;
        }
        let mut r = repo.find_reference(FETCHED).map_err(|_| missing())?;
        let oid = r.peel_to_commit()?.id();
        r.delete()?;
        oid
    };
    let existing = repo.find_branch(branch, BranchType::Local).ok().and_then(|b| b.get().target());
    match existing {
        None => super::branches::create_branch(repo_path, branch, Some(&oid.to_string()), true),
        Some(tip) if tip == oid || repo.graph_descendant_of(tip, oid)? => super::branches::checkout_branch(repo_path, branch),
        Some(tip) if repo.graph_descendant_of(oid, tip)? => {
            if head_branch(&repo).as_deref() == Some(branch) {
                advance_head(&repo, oid, "request: fast-forward")?;
                undo::record_head_move(&repo, format!("Update {branch}"), Some(tip), "keep");
                return Ok(());
            }
            repo.reference(&format!("refs/heads/{branch}"), oid, true, "request: fast-forward")?;
            super::branches::checkout_branch(repo_path, branch)
        }
        Some(_) => err(format!("The request was rewritten since you checked it out as {branch}. Delete or rename that branch, then check the request out again.")),
    }
}

/// Delete a tag on a server (the one here stays).
pub fn delete_remote_tag(repo_path: &str, tag: &str, remote: &str, creds: Option<Creds>, progress: Progress) -> Result<()> {
    let repo = open(repo_path)?;
    let lock = repo_lock(&repo);
    let _turn = hold(&lock);
    push_refspecs(&repo, repo_path, remote, &[format!(":refs/tags/{tag}")], &Force::No, false, creds, progress).map_err(|e| {
        let m = e.to_string().to_lowercase();
        if m.contains("remote ref does not exist") || m.contains("not found") && m.contains("ref") {
            Error::Msg(format!("{remote} has no tag called '{tag}'."))
        } else {
            e
        }
    })
}

pub fn delete_remote_branch(repo_path: &str, full_name: &str, creds: Option<Creds>, progress: Progress) -> Result<()> {
    let repo = open(repo_path)?;
    // By the repository's remotes: a remote's name can have a slash in it too.
    let (remote, name) = split_remote_branch(&repo, full_name)
        .ok_or_else(|| Error::Msg(format!("'{full_name}' isn't a branch of one of this repository's remotes.")))?;
    let lock = repo_lock(&repo);
    let _turn = hold(&lock);
    push_refspecs(&repo, repo_path, &remote, &[format!(":refs/heads/{name}")], &Force::No, false, creds, progress)?;
    // libgit2 doesn't always drop the tracking ref after a delete push.
    if let Ok(mut r) = repo.find_reference(&format!("refs/remotes/{full_name}")) {
        let _ = r.delete();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::network_problem;
    #[test]
    fn network_errors_in_plain_words() {
        let dns = network_problem("Failed to resolve address for example.invalid: Name or service not known").unwrap();
        assert!(dns.starts_with("Couldn't find the server example.invalid."), "{dns}");
        assert!(network_problem("failed to connect to github.com: Connection refused").unwrap().starts_with("Couldn't connect"));
        assert!(network_problem("unexpected http status code: 404").unwrap().contains("no repository at that URL"));
        assert!(network_problem("operation timed out").unwrap().contains("too long"));
        assert_eq!(network_problem("reference 'refs/heads/x' not found"), None);
    }
}
