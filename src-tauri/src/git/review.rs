//! Looking back and across: the reflog (to recover lost commits and
//! branches), Branches Review (which branches are merged, stale or gone),
//! and comparing two branches.

use super::log::{ahead_behind_all, DateWalk};
use super::{err, open, short, summary, Error, Result};
use git2::{BranchType, Oid, Repository, Sort};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

// ------------------------------------------------------------------ reflog

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ReflogEntry {
    pub oid: String,
    pub short: String,
    /// What moved the ref there ("commit: …", "checkout: moving from a to b", …).
    pub message: String,
    pub time: i64,
    /// The commit's own first line, if the commit still exists.
    pub summary: Option<String>,
    pub author: Option<String>,
    /// Not reachable from any branch, tag or remote branch: only the reflog
    /// still points at it, so it's what you'd want to recover.
    pub lost: bool,
}

/// Recent positions of `refname` ("HEAD" or "refs/heads/<branch>"), newest first.
pub fn reflog(repo_path: &str, refname: &str, limit: usize) -> Result<Vec<ReflogEntry>> {
    let repo = open(repo_path)?;
    let log = repo.reflog(refname)?;
    let mut out = vec![];
    for e in log.iter().take(limit) {
        let id = e.id_new();
        if id.is_zero() {
            continue;
        }
        let c = repo.find_commit(id).ok();
        out.push(ReflogEntry {
            oid: id.to_string(),
            short: short(id),
            message: e.message().ok().flatten().unwrap_or("").to_string(),
            time: e.committer().when().seconds(),
            summary: c.as_ref().map(summary),
            author: c.as_ref().and_then(|c| c.author().name().ok().map(|s| s.to_string())),
            lost: false,
        });
    }
    // Mark entries no ref reaches. Walk from every ref until all the reflog's
    // commits have been seen (usually quickly, as they're recent).
    let mut unseen: HashSet<Oid> = out.iter().filter_map(|e| Oid::from_str(&e.oid).ok()).collect();
    if !unseen.is_empty() {
        // Newest first, lazily: libgit2's sorted revwalk reads everything up
        // front, while the reflog's commits are almost always recent.
        // (From HEAD too: a commit you're on without a branch isn't lost yet.)
        let mut walk = DateWalk::new(&repo).from_head();
        for r in repo.references()?.flatten() {
            if let Some(t) = r.resolve().ok().and_then(|r| r.target()) {
                walk.push(t);
            }
        }
        // Once the walk is well past the oldest unaccounted entry (a week of
        // slack for clocks that disagree), whatever's left is lost: a commit
        // turns up no later than its own date.
        let oldest = unseen.iter().filter_map(|o| repo.find_commit(*o).ok()).map(|c| c.time().seconds()).min().unwrap_or(i64::MIN);
        for c in walk.flatten() {
            unseen.remove(&c.id());
            if unseen.is_empty() || c.time().seconds() < oldest.saturating_sub(7 * 86400) {
                break;
            }
        }
    }
    for e in &mut out {
        e.lost = Oid::from_str(&e.oid).map(|o| unseen.contains(&o)).unwrap_or(false) && e.summary.is_some();
    }
    Ok(out)
}

// -------------------------------------------------------- branches review

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRow {
    pub name: String,
    pub is_head: bool,
    pub is_base: bool,
    /// merged | squashed (its changes are in the base, e.g. via a squash or
    /// rebase merge) | unmerged | new (nothing committed on it yet)
    pub merged: &'static str,
    /// Commits on this branch that the base doesn't have, and the reverse.
    pub ahead: usize,
    pub behind: usize,
    pub upstream: Option<String>,
    pub upstream_gone: bool,
    /// Commits to push / pull relative to the upstream.
    pub to_push: usize,
    pub to_pull: usize,
    pub time: i64,
    pub author: String,
    pub summary: String,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    /// The branch everything is compared with.
    pub base: String,
    pub rows: Vec<ReviewRow>,
}

/// The branch to compare others with: what origin/HEAD points at, else
/// main, master, trunk or develop (local or on origin), else HEAD's branch.
pub fn default_base(repo: &Repository) -> Option<String> {
    if let Ok(r) = repo.find_reference("refs/remotes/origin/HEAD") {
        if let Ok(Some(t)) = r.symbolic_target() {
            let name = t.trim_start_matches("refs/remotes/origin/").to_string();
            if repo.find_branch(&name, BranchType::Local).is_ok() {
                return Some(name);
            }
            return Some(format!("origin/{name}"));
        }
    }
    for n in ["main", "master", "trunk", "develop"] {
        if repo.find_branch(n, BranchType::Local).is_ok() {
            return Some(n.to_string());
        }
    }
    for n in ["main", "master", "trunk", "develop"] {
        if repo.find_branch(&format!("origin/{n}"), BranchType::Remote).is_ok() {
            return Some(format!("origin/{n}"));
        }
    }
    super::head_branch(repo)
}

/// What a branch is to the base: "merged" when all of it is in there,
/// "squashed" when its changes got there another way (squash merge, rebase,
/// cherry-picks), "unmerged" when it has something the base never had.
/// `walk` goes back from the base.
fn merge_state(repo: &Repository, walk: &mut DateWalk, base: Oid, tip: Oid) -> Result<&'static str> {
    if base == tip || walk.reaches(tip, repo.find_commit(tip)?.time().seconds()) {
        return Ok("merged");
    }
    // Two commits never change what they are to each other: remember where
    // the base took a branch's changes in, or up to where it hasn't.
    static TAKEN: Mutex<BTreeMap<Oid, Oid>> = Mutex::new(BTreeMap::new());
    static NOT_BY: Mutex<BTreeMap<Oid, Oid>> = Mutex::new(BTreeMap::new());
    let recall = |m: &Mutex<BTreeMap<Oid, Oid>>| m.lock().unwrap_or_else(|e| e.into_inner()).get(&tip).copied();
    let note = |m: &Mutex<BTreeMap<Oid, Oid>>, at: Oid| {
        let mut m = m.lock().unwrap_or_else(|e| e.into_inner());
        if m.len() >= 8192 {
            m.clear();
        }
        m.insert(tip, at);
    };
    if let Some(at) = recall(&TAKEN) {
        if repo.find_commit(at).is_ok_and(|c| walk.reaches(at, c.time().seconds())) {
            return Ok("squashed");
        }
    }
    let not_by = recall(&NOT_BY);
    if not_by == Some(base) {
        return Ok("unmerged");
    }
    // Where it left the base: the newest of its commits that the base has.
    let mut own = DateWalk::new(repo);
    own.push(tip);
    let fork = own.flatten().find(|c| walk.reaches(c.id(), c.time().seconds()));
    let at = match fork {
        Some(fork) => taken_in(repo, &fork, base, tip, not_by)?,
        None => None,
    };
    match at {
        Some(at) => note(&TAKEN, at),
        None => note(&NOT_BY, base),
    }
    Ok(if at.is_some() { "squashed" } else { "unmerged" })
}

/// The commit by which the base had all the changes made since `fork` on the
/// way to `tip`. Usually it still has them, but the same lines may have been
/// changed again since: so look back along its own line of commits as well,
/// as far as the fork or `until` (where it's known not to have them yet).
fn taken_in(repo: &Repository, fork: &git2::Commit, base: Oid, tip: Oid, until: Option<Oid>) -> Result<Option<Oid>> {
    let (was, want) = (fork.tree()?, repo.find_commit(tip)?.tree()?);
    let file = |tree: &git2::Tree, path: &Path| tree.get_path(path).ok().map(|e| (e.id(), e.filemode()));
    let mut changed = vec![];
    for d in repo.diff_tree_to_tree(Some(&was), Some(&want), None)?.deltas() {
        if let Some(p) = d.new_file().path().or(d.old_file().path()) {
            changed.push((p.to_path_buf(), file(&was, p), file(&want, p)));
        }
    }
    let (mut at, mut last, mut tries) = (repo.find_commit(base)?, None, 0);
    // (An old branch is stale, whatever became of it: one look will do.)
    let old = at.time().seconds() - repo.find_commit(tip)?.time().seconds() > 365 * 86400;
    for _ in 0..if old { 1 } else { 1000 } {
        let tree = at.tree()?;
        // Mostly the first file says no: still as it was when the branch left.
        let mut have = Vec::with_capacity(changed.len().min(64));
        for (path, was, want) in &changed {
            let is = file(&tree, path);
            if is == *was && is != *want {
                have.clear();
                break;
            }
            have.push(is);
        }
        // (No news since the commit after this one: no need to look again.)
        if have.len() == changed.len() && last.as_ref() != Some(&have) {
            if have.iter().zip(&changed).all(|(is, (.., want))| is == want) {
                return Ok(Some(at.id()));
            }
            // Changed on both sides: merging it there tells. That reads the
            // whole of three trees, so not for ever.
            if tries < 12 {
                tries += 1;
                let index = repo.merge_trees(&was, &tree, &want, None)?;
                if !index.has_conflicts() && repo.diff_tree_to_index(Some(&tree), Some(&index), None)?.deltas().len() == 0 {
                    return Ok(Some(at.id()));
                }
            }
        }
        last = Some(have);
        match at.parent(0) {
            Ok(p) if p.id() != fork.id() && Some(p.id()) != until && p.time().seconds() >= fork.time().seconds() - 7 * 86400 => at = p,
            _ => break,
        }
    }
    Ok(None)
}

/// The base's own line of commits: the base, its first parent, and so on.
struct Line<'r> {
    seen: HashSet<Oid>,
    next: Option<git2::Commit<'r>>,
}

impl Line<'_> {
    fn has(&mut self, id: Oid, time: i64) -> bool {
        while !self.seen.contains(&id) {
            let Some(c) = self.next.take_if(|c| c.time().seconds() >= time - 7 * 86400) else { return false };
            self.seen.insert(c.id());
            self.next = c.parent(0).ok();
        }
        true
    }
}

/// Has nothing been committed on this branch since it was made? Such a
/// branch is part of the base and so looks merged, with the work on it still
/// to come.
fn untouched(repo: &Repository, b: &BranchTip, line: &mut Line) -> bool {
    let Ok(log) = repo.reflog(&format!("refs/heads/{}", b.name)) else { return false };
    let Some(made) = log.get(0).filter(|_| log.len() == 1) else { return false };
    let Some(from) = made.message().ok().flatten().and_then(|m| m.strip_prefix("branch: Created from ")) else { return false };
    // Someone else's, checked out here: the work was done before.
    let remote = from.trim_start_matches("refs/remotes/");
    if remote.ends_with(&format!("/{}", b.name)) && repo.find_branch(remote, BranchType::Remote).is_ok() {
        return false;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    now - made.committer().when().seconds() < 7 * 86400 || repo.find_commit(b.tip).is_ok_and(|c| line.has(b.tip, c.time().seconds()))
}

/// `merge_state` of every branch, or "new" for one with nothing on it yet.
/// One walk back from the base serves them all: comparing each branch with
/// it on its own took a minute with some hundred branches on git's history.
fn merge_states(repo: &Repository, base: Oid, tips: &[BranchTip]) -> Result<Vec<&'static str>> {
    let mut walk = DateWalk::new(repo);
    walk.push(base);
    let mut line = Line { seen: HashSet::new(), next: Some(repo.find_commit(base)?) };
    tips.iter()
        .map(|b| {
            let state = merge_state(repo, &mut walk, base, b.tip)?;
            Ok(if state == "merged" && untouched(repo, b, &mut line) { "new" } else { state })
        })
        .collect()
}

/// What's needed about a branch before the (slow) graph work.
struct BranchTip {
    name: String,
    tip: Oid,
    is_head: bool,
    upstream: Option<String>,
    upstream_tip: Option<Oid>,
}

fn author_name(c: &git2::Commit) -> String {
    c.author().name().unwrap_or("").to_string()
}

pub fn branches_review(repo_path: &str, base: Option<&str>) -> Result<Review> {
    let repo = open(repo_path)?;
    let base_name = match base {
        Some(b) if !b.is_empty() => b.to_string(),
        _ => default_base(&repo).ok_or_else(|| Error::Msg("This repository has no branches yet.".into()))?,
    };
    // A new repository: nothing to review yet (the base branch is unborn).
    if repo.head().is_err() && repo.branches(None)?.next().is_none() {
        return Ok(Review { base: base_name, rows: vec![] });
    }
    let base_oid = super::branches::resolve(&repo, &base_name)?;
    let tips = local_tips(&repo)?;
    let states = merge_states(&repo, base_oid, &tips)?;
    let counts = ahead_behind_all(&repo, base_oid, &tips.iter().map(|b| b.tip).collect::<Vec<_>>());
    let mut rows = vec![];
    for ((b, merged), (ahead, behind)) in tips.into_iter().zip(states).zip(counts) {
        let c = repo.find_commit(b.tip)?;
        let (to_push, to_pull) = match b.upstream_tip {
            Some(u) => super::ahead_behind(&repo, b.tip, u)?,
            None => (0, 0),
        };
        rows.push(ReviewRow {
            is_head: b.is_head,
            is_base: b.name == base_name,
            merged,
            ahead,
            behind,
            upstream_gone: b.upstream.is_some() && b.upstream_tip.is_none(),
            upstream: b.upstream,
            to_push,
            to_pull,
            time: c.time().seconds(),
            author: author_name(&c),
            summary: summary(&c),
            name: b.name,
        });
    }
    rows.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.name.cmp(&b.name)));
    Ok(Review { base: base_name, rows })
}

fn local_tips(repo: &Repository) -> Result<Vec<BranchTip>> {
    let mut tips = vec![];
    for b in repo.branches(Some(BranchType::Local))? {
        let (b, _) = b?;
        let Some(name) = b.name().ok().flatten().map(|s| s.to_string()) else { continue };
        let Some(tip) = b.get().target() else { continue };
        let upstream = repo
            .branch_upstream_name(&format!("refs/heads/{name}"))
            .ok()
            .and_then(|s| s.as_str().ok().map(|s| s.trim_start_matches("refs/remotes/").to_string()));
        let upstream_tip = b.upstream().ok().and_then(|u| u.get().target());
        tips.push(BranchTip { name, tip, is_head: b.is_head(), upstream, upstream_tip });
    }
    Ok(tips)
}

/// Branches that live on however often they're merged.
const LASTING: &[&str] = &["main", "master", "trunk", "develop", "development", "dev", "next", "stable", "staging", "production", "release", "gh-pages"];

#[derive(Serialize, Debug)]
pub struct Quiet {
    pub name: String,
    /// Everything on it is in the base; if not, how long nobody has worked
    /// on it says whether it's stale.
    pub merged: bool,
    pub time: i64,
}

#[derive(Serialize, Debug, Default)]
pub struct QuietBranches {
    pub base: String,
    pub branches: Vec<Quiet>,
}

/// The local branches that may be done with, for keeping the sidebar tidy:
/// not the one you're on (here or in a linked worktree), the base, the ones
/// that live on, or the ones that have yet to start.
pub fn quiet_branches(repo_path: &str) -> Result<QuietBranches> {
    let repo = open(repo_path)?;
    let Some(base_name) = default_base(&repo) else { return Ok(QuietBranches::default()) };
    let Ok(mut base) = super::branches::resolve(&repo, &base_name) else { return Ok(QuietBranches::default()) };
    // Merged on the server counts once it's fetched, before you've pulled.
    if let Some(up) = repo.find_branch(&base_name, BranchType::Local).ok().and_then(|b| b.upstream().ok()?.get().target()) {
        if super::ahead_behind(&repo, base, up)?.0 == 0 {
            base = up;
        }
    }
    let mut busy: HashSet<String> = LASTING.iter().map(|s| s.to_string()).collect();
    busy.extend([base_name.clone()]);
    if let Some(flow) = super::gitflow::read(&repo) {
        busy.extend([flow.main, flow.develop]);
    }
    let heads = std::fs::read_dir(repo.commondir().join("worktrees")).into_iter().flatten().flatten().map(|d| d.path().join("HEAD"));
    for head in heads.chain([repo.commondir().join("HEAD"), repo.path().join("HEAD")]) {
        if let Some(b) = std::fs::read_to_string(head).ok().as_deref().and_then(|s| s.trim().strip_prefix("ref: refs/heads/")) {
            busy.insert(b.to_string());
        }
    }
    let tips: Vec<_> = local_tips(&repo)?.into_iter().filter(|b| !busy.contains(&b.name)).collect();
    let states = merge_states(&repo, base, &tips)?;
    let branches = tips.into_iter().zip(states).filter(|(_, state)| *state != "new");
    let branches = branches.map(|(b, state)| Ok(Quiet { merged: state != "unmerged", time: repo.find_commit(b.tip)?.time().seconds(), name: b.name }));
    Ok(QuietBranches { base: base_name, branches: branches.collect::<Result<_>>()? })
}

// ----------------------------------------------------------------- compare

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CompareCommit {
    pub oid: String,
    pub short: String,
    pub summary: String,
    pub author: String,
    pub time: i64,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub base: String,
    pub target: String,
    pub merge_base: Option<String>,
    /// Commits in `target` that `base` doesn't have (newest first), and the reverse.
    pub ahead: Vec<CompareCommit>,
    pub behind: Vec<CompareCommit>,
    /// More commits than were listed.
    pub ahead_total: usize,
    pub behind_total: usize,
    /// What `target` would bring to `base`: the changes since their merge
    /// base (like `git diff base...target`).
    pub files: Vec<super::diff::FileDiff>,
}

fn only_in(repo: &Repository, include: Oid, exclude: Oid, limit: usize) -> Result<(Vec<CompareCommit>, usize)> {
    let mut walk = repo.revwalk()?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME)?;
    walk.push(include)?;
    walk.hide(exclude)?;
    let mut out = vec![];
    let mut total = 0;
    for id in walk {
        let id = id?;
        total += 1;
        if out.len() < limit {
            let c = repo.find_commit(id)?;
            out.push(CompareCommit {
                oid: id.to_string(),
                short: short(id),
                summary: summary(&c),
                author: c.author().name().unwrap_or("").to_string(),
                time: c.time().seconds(),
            });
        }
    }
    Ok((out, total))
}

/// What `target` changed since it split from `base` (what merging it would
/// bring; all of it when they share no history), or with `direct`, everything
/// that differs from `base` to `target`.
fn changes<'a>(repo: &'a Repository, base: Oid, target: Oid, s: super::diff::DiffSettings, direct: bool) -> Result<super::diff::Changes<'a>> {
    let from = if direct { base } else { repo.merge_base(base, target).unwrap_or(base) };
    let old = repo.find_commit(from)?.tree()?;
    let new = repo.find_commit(target)?.tree()?;
    super::diff::Changes::between(repo, Some(&old), &new, s, &[])
}

pub fn compare(repo_path: &str, base: &str, target: &str, direct: bool) -> Result<Comparison> {
    let range = format!("{base}{}{target}", if direct { ".." } else { "..." });
    super::absent::with_downloads(repo_path, &["diff", "--stat", "-M", "--no-textconv", "--no-ext-diff", &range, "--"], || comparison(repo_path, base, target, direct))
}

fn comparison(repo_path: &str, base: &str, target: &str, direct: bool) -> Result<Comparison> {
    let repo = super::open_for_reading(repo_path)?;
    let b = super::branches::resolve(&repo, base)?;
    let t = super::branches::resolve(&repo, target)?;
    if b == t {
        return err(format!("{base} and {target} point at the same commit."));
    }
    let (ahead, ahead_total) = only_in(&repo, t, b, 500)?;
    let (behind, behind_total) = only_in(&repo, b, t, 500)?;
    let files = changes(&repo, b, t, Default::default(), direct)?.files()?;
    Ok(Comparison {
        base: base.into(),
        target: target.into(),
        merge_base: repo.merge_base(b, t).ok().map(|o| o.to_string()),
        ahead,
        behind,
        ahead_total,
        behind_total,
        files,
    })
}

/// One file's diff within a comparison.
pub fn compare_file(repo_path: &str, base: &str, target: &str, path: &str, s: super::diff::DiffSettings, direct: bool) -> Result<Option<super::diff::FileDiff>> {
    let range = format!("{base}{}{target}", if direct { ".." } else { "..." });
    super::absent::with_downloads(repo_path, &["diff", "--stat", "-M", "--no-textconv", "--no-ext-diff", &range, "--"], || compared_file(repo_path, base, target, path, s, direct))
}

fn compared_file(repo_path: &str, base: &str, target: &str, path: &str, s: super::diff::DiffSettings, direct: bool) -> Result<Option<super::diff::FileDiff>> {
    let repo = super::open_for_reading(repo_path)?;
    let b = super::branches::resolve(&repo, base)?;
    let t = super::branches::resolve(&repo, target)?;
    let changes = changes(&repo, b, t, s, direct)?;
    changes.file(path, s.max_lines)
}
