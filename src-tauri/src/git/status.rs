//! Working copy status: what's staged, what isn't, and what's conflicted.

use super::{head_branch, open, Result};
use git2::{Repository, RepositoryState, Status, StatusOptions};
use serde::Serialize;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    pub old_path: Option<String>,
    /// added | modified | deleted | renamed | typechange | untracked | conflicted
    pub status: &'static str,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WorkingStatus {
    pub staged: Vec<FileEntry>,
    pub unstaged: Vec<FileEntry>,
    pub conflicted: Vec<FileEntry>,
    /// A new value whenever a changed file is saved again: the lists above
    /// stay the same then, but an open diff is out of date.
    pub edits: String,
    /// clean | merge | squash | rebase | cherrypick | revert | other
    pub state: &'static str,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub head_summary: Option<String>,
    pub detached: bool,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    /// Message git prepared for a merge in progress (MERGE_MSG).
    pub merge_message: Option<String>,
    /// A rebase Arbor paused on a conflict.
    pub paused_rebase: Option<super::rebase::PausedInfo>,
    /// A bisect in progress.
    pub bisect: Option<super::bisect::BisectState>,
}

fn state_name(s: RepositoryState) -> &'static str {
    match s {
        RepositoryState::Clean => "clean",
        RepositoryState::Merge => "merge",
        RepositoryState::Rebase | RepositoryState::RebaseInteractive | RepositoryState::RebaseMerge => "rebase",
        RepositoryState::CherryPick | RepositoryState::CherryPickSequence => "cherrypick",
        RepositoryState::Revert | RepositoryState::RevertSequence => "revert",
        _ => "other",
    }
}

/// Most moved files can't be paired as renames in the working tree by
/// content (git doesn't even try). Past this many deleted × new files
/// the search costs more than it can find: libgit2 gives up after its
/// rename limit anyway, having spent most of a second getting there.
const WORKDIR_RENAME_PAIRS: usize = 100_000;

/// Status, finding renames in the working tree only where that's cheap.
/// (Staged ones are found by `pair_staged`.)
fn statuses_with_renames(repo: &Repository) -> Result<git2::Statuses<'_>> {
    let opts = |workdir_renames: bool| {
        let mut o = StatusOptions::new();
        o.include_untracked(true)
            .recurse_untracked_dirs(true)
            .include_ignored(false)
            .renames_index_to_workdir(workdir_renames);
        o
    };
    let first = repo.statuses(Some(&mut opts(false)))?;
    let (mut gone, mut new) = (0usize, 0usize);
    for e in first.iter() {
        let s = e.status();
        gone += s.contains(Status::WT_DELETED) as usize;
        new += s.contains(Status::WT_NEW) as usize;
    }
    if gone == 0 || new == 0 || gone.saturating_mul(new) > WORKDIR_RENAME_PAIRS {
        return Ok(first);
    }
    drop(first);
    Ok(repo.statuses(Some(&mut opts(true)))?)
}

/// libgit2 never saves what it learns about unchanged files, so when the
/// index's record of file times and sizes is out of date (files touched by
/// a build, a fresh copy of the repository, a tool that rewrites files
/// without changing them), every refresh reads and hashes those files again:
/// five times slower on a large working tree, forever. `git status` would
/// fix it as a side effect. When a status was slow, have git bring the
/// record up to date, in the background and at most once a minute per
/// repository. git takes the index lock before reading the index, so this
/// can't lose a change made meanwhile (writing it from here could).
fn refresh_stat_cache_later(repo: &Repository, took: std::time::Duration) {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static LAST: Mutex<Option<HashMap<std::path::PathBuf, Instant>>> = Mutex::new(None);
    if took < Duration::from_millis(250) {
        return;
    }
    let Some(dir) = repo.workdir().map(|d| d.to_path_buf()) else { return };
    // Refreshing puts changed files through their filters: not through
    // programs the repository's own config names, as nobody asked for this.
    if super::unasked::names_filters(repo) {
        return;
    }
    let Some(mut git) = super::unasked::command(repo) else { return };
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let map = last.get_or_insert_with(HashMap::new);
        if map.get(&dir).is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return;
        }
        map.insert(dir.clone(), Instant::now());
    }
    git.args(["update-index", "-q", "--refresh", "--ignore-submodules"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    std::thread::spawn(move || {
        let _ = git.status();
    });
}

pub fn status(repo_path: &str) -> Result<WorkingStatus> {
    let repo = open(repo_path)?;
    let started = std::time::Instant::now();
    let statuses = statuses_with_renames(&repo)?;
    refresh_stat_cache_later(&repo, started.elapsed());
    if super::lfs::recheck(&repo, &statuses) {
        // git rewrote the index; don't use libgit2's cached copy.
        let repo = open(repo_path)?;
        let statuses = statuses_with_renames(&repo)?;
        return describe(&repo, &statuses);
    }
    describe(&repo, &statuses)
}

/// Turn a deleted and a new file in `staged` into one renamed file, where
/// that's what happened.
fn pair_staged(repo: &Repository, statuses: &git2::Statuses, staged: &mut Vec<FileEntry>) -> Result<()> {
    let some = |kind: &str| staged.iter().any(|f| f.status == kind);
    if !some("deleted") || !some("added") {
        return Ok(());
    }
    let head = repo.head()?.peel_to_tree()?;
    let compare = |paths: &[&str]| {
        let mut o = git2::DiffOptions::new();
        o.disable_pathspec_match(true);
        for p in paths {
            o.pathspec(p);
        }
        Ok(repo.diff_tree_to_index(Some(&head), None, Some(&mut o))?)
    };
    let (gone, new) = super::renames::sides_of(statuses.iter().filter_map(|e| e.head_to_index()));
    let pairs = super::renames::pairs(gone, new, compare)?;
    let was: std::collections::HashSet<&str> = pairs.iter().map(|(g, _)| g.path.as_str()).collect();
    let old: std::collections::HashMap<&str, &str> = pairs.iter().map(|(g, n)| (n.path.as_str(), g.path.as_str())).collect();
    staged.retain(|f| f.status != "deleted" || !was.contains(f.path.as_str()));
    for f in staged.iter_mut().filter(|f| f.status == "added") {
        if let Some(from) = old.get(f.path.as_str()) {
            f.old_path = Some(from.to_string());
            f.status = "renamed";
        }
    }
    Ok(())
}

fn describe(repo: &Repository, statuses: &git2::Statuses) -> Result<WorkingStatus> {
    let mut staged = Vec::new();
    let mut unstaged = Vec::new();
    let mut conflicted = Vec::new();

    let left = super::absent::LeftOut::of(repo);
    let index = repo.index()?;
    for e in statuses.iter() {
        let mut s = left.status(&e);
        let path = String::from_utf8_lossy(e.path_bytes()).into_owned();
        // `git add -N`: still a new file, for all that's in the index.
        if s.contains(Status::INDEX_NEW) && index.get_path(std::path::Path::new(&path), 0).is_some_and(|e| super::absent::announced(&e)) {
            s = if s.contains(Status::WT_DELETED) { Status::CURRENT } else { Status::WT_NEW };
        }
        if s.contains(Status::CONFLICTED) {
            conflicted.push(FileEntry { path, old_path: None, status: "conflicted" });
            continue;
        }
        let index_kind = if s.contains(Status::INDEX_NEW) {
            Some("added")
        } else if s.contains(Status::INDEX_DELETED) {
            Some("deleted")
        } else if s.contains(Status::INDEX_RENAMED) {
            Some("renamed")
        } else if s.contains(Status::INDEX_TYPECHANGE) {
            Some("typechange")
        } else if s.contains(Status::INDEX_MODIFIED) {
            Some("modified")
        } else {
            None
        };
        if let Some(kind) = index_kind {
            let (p, old) = match e.head_to_index() {
                Some(d) => {
                    let new = d.new_file().path().map(|p| p.to_string_lossy().to_string()).unwrap_or(path.clone());
                    let old = d.old_file().path().map(|p| p.to_string_lossy().to_string());
                    (new.clone(), if kind == "renamed" { old.filter(|o| *o != new) } else { None })
                }
                None => (path.clone(), None),
            };
            staged.push(FileEntry { path: p, old_path: old, status: kind });
        }
        let wt_kind = if s.contains(Status::WT_NEW) {
            Some("untracked")
        } else if s.contains(Status::WT_DELETED) {
            Some("deleted")
        } else if s.contains(Status::WT_RENAMED) {
            Some("renamed")
        } else if s.contains(Status::WT_TYPECHANGE) {
            Some("typechange")
        } else if s.contains(Status::WT_MODIFIED) {
            Some("modified")
        } else {
            None
        };
        if let Some(kind) = wt_kind {
            let (p, old) = match e.index_to_workdir() {
                Some(d) if kind == "renamed" => {
                    let new = d.new_file().path().map(|p| p.to_string_lossy().to_string()).unwrap_or(path.clone());
                    let old = d.old_file().path().map(|p| p.to_string_lossy().to_string());
                    (new, old)
                }
                _ => (path.clone(), None),
            };
            unstaged.push(FileEntry { path: p, old_path: old, status: kind });
        }
    }
    pair_staged(repo, statuses, &mut staged)?;
    staged.sort_by(|a, b| a.path.cmp(&b.path));
    unstaged.sort_by(|a, b| a.path.cmp(&b.path));
    conflicted.sort_by(|a, b| a.path.cmp(&b.path));

    let (upstream, ahead, behind) = upstream_info(repo);
    let head = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
    // A squash merge leaves no merge state, only its message: it's under way
    // while there's something staged (or conflicted) to commit.
    let squash = repo.path().join("SQUASH_MSG");
    let squashing = repo.state() == git2::RepositoryState::Clean && (!staged.is_empty() || !conflicted.is_empty()) && squash.exists();
    let merge_message = std::fs::read_to_string(repo.path().join(if squashing { "SQUASH_MSG" } else { "MERGE_MSG" }))
        .ok()
        .map(|m| m.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("\n").trim().to_string());

    Ok(WorkingStatus {
        edits: edits(repo, unstaged.iter().chain(conflicted.iter())),
        staged,
        unstaged,
        conflicted,
        state: if super::rebase::paused(repo).is_some() {
            "rebase"
        } else if squashing {
            "squash"
        } else {
            state_name(repo.state())
        },
        branch: head_branch(repo),
        head: head.as_ref().map(|c| c.id().to_string()),
        head_summary: head.as_ref().map(super::summary),
        detached: repo.head_detached().unwrap_or(false),
        upstream,
        ahead,
        behind,
        merge_message,
        paused_rebase: super::rebase::paused_info(repo),
        bisect: super::bisect::state_of(repo).ok().flatten(),
    })
}

/// A new value whenever something happens to the repository elsewhere (a
/// commit, a checkout, a fetch, staging) or `file` is saved. It takes the
/// times of a few files, where status() has to look at every one: cheap
/// enough for every second.
pub fn glance(path: &str, file: Option<&str>) -> Result<String> {
    use std::hash::{Hash, Hasher};
    let repo = open(path)?;
    let mut h = std::hash::DefaultHasher::new();
    let own = ["HEAD", "index", "logs/HEAD", "FETCH_HEAD", "MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply", "BISECT_LOG"];
    let shared = ["packed-refs", "refs/heads", "refs/tags", "refs/remotes", "refs/stash", "config"];
    let files = own.iter().map(|f| repo.path().join(f)).chain(shared.iter().map(|f| repo.commondir().join(f)));
    for f in files.chain(file.and_then(|f| Some(repo.workdir()?.join(f)))) {
        std::fs::symlink_metadata(f).ok().map(|m| (m.len(), m.modified().ok())).hash(&mut h);
    }
    Ok(format!("{:016x}", h.finish()))
}

/// A hash of the sizes and times of changed files on disk.
fn edits<'a>(repo: &Repository, files: impl Iterator<Item = &'a FileEntry>) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    if let Some(root) = repo.workdir() {
        for f in files {
            if let Ok(m) = std::fs::symlink_metadata(root.join(&f.path)) {
                (&f.path, m.len(), m.modified().ok()).hash(&mut h);
            }
        }
    }
    format!("{:016x}", h.finish())
}

fn upstream_info(repo: &Repository) -> (Option<String>, usize, usize) {
    let Some(name) = head_branch(repo) else { return (None, 0, 0) };
    let Ok(b) = repo.find_branch(&name, git2::BranchType::Local) else { return (None, 0, 0) };
    let Ok(up) = b.upstream() else { return (None, 0, 0) };
    let up_name = up.name().ok().flatten().map(|s| s.to_string());
    match (b.get().target(), up.get().target()) {
        (Some(l), Some(u)) => {
            let (a, bh) = super::ahead_behind(repo, l, u).unwrap_or((0, 0));
            (up_name, a, bh)
        }
        _ => (up_name, 0, 0),
    }
}
