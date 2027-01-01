//! The undo journal.
//!
//! Every operation that changes the repository records how to reverse
//! itself. Entries are stored in `.git/arbor/undo.json`, so undo history
//! survives restarts. Undo only runs when what the operation touched still
//! looks the way it left it; otherwise it refuses rather than guess, or
//! throw away work done since (in an editor or a terminal, say).
//!
//! What was undone can be done again until something else is done. How is
//! worked out while undoing (see `reverse`), and kept in `redo.json`.

use super::{err, hard_reset_to, oid, Error, Result};
use git2::{Oid, Repository, ResetType};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const MAX_ENTRIES: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    /// Put back what the operation changed in the index: `tree` is the index
    /// before it, `after` the index it left. (Entries from older versions
    /// only have `tree`, and put the whole index back.)
    RestoreIndex {
        tree: String,
        #[serde(default)]
        after: Option<String>,
        /// Where HEAD was ("" before the first commit).
        #[serde(default)]
        head: Option<String>,
    },
    /// Move HEAD's branch back to `oid` (or delete the branch when `oid` is
    /// None, which reverses the first commit on an unborn branch).
    ResetHead {
        oid: Option<String>,
        /// "soft" keeps the changes staged and "mixed" unstaged, "hard" resets
        /// the files (and needs them unchanged), "keep" takes the commits'
        /// changes back out of the files and leaves other changes alone.
        mode: String,
        /// HEAD must still be here for undo to proceed.
        expect: String,
        branch: Option<String>,
    },
    Checkout { previous: String, expect: String },
    RecreateBranch {
        name: String,
        oid: String,
        upstream: Option<String>,
        /// All its settings ("rebase", "arborparent"…), which went with it.
        #[serde(default)]
        config: Vec<(String, String)>,
    },
    DeleteBranch { name: String, expect: String },
    RenameBranch { from: String, to: String },
    RecreateTag { name: String, target: String },
    DeleteTag { name: String },
    /// Write file contents back to the working tree.
    RestoreFiles { files: Vec<SavedFile> },
    /// Put a stash entry back on the stash list; optionally clear the working
    /// tree changes it produced (only recorded when the tree was clean before).
    RestoreStash {
        oid: String,
        message: String,
        reset_worktree: bool,
        /// The working copy as the operation left it (see `worktree_mark`).
        #[serde(default)]
        expect: Option<String>,
    },
    /// Take a stash entry off the list, leaving the files as they are
    /// (part of redoing a "pop" or "delete").
    DropStash { oid: String },
    /// Re-apply and drop the newest stash (reverses "stash changes").
    PopStash { expect: String },
    /// Discard everything in the working tree (reverses an apply onto a clean tree).
    ResetWorktree {
        /// The working copy as the operation left it (see `worktree_mark`).
        #[serde(default)]
        expect: Option<String>,
    },
    /// Throw away a merge that stopped on conflicts (or its result) and return to `oid`.
    AbortMerge { oid: String },
    RemoveRemote { name: String },
    RecreateRemote {
        name: String,
        url: String,
        /// Its settings, and which branches tracked it.
        #[serde(default)]
        config: Vec<(String, String)>,
        /// Its branches: "refs/remotes/…" and the commit (or "ref: …").
        #[serde(default)]
        refs: Vec<(String, String)>,
    },
    SetUpstream { branch: String, previous: Option<String> },
    /// Several actions recorded as one step (e.g. deleting several branches);
    /// undone in reverse order.
    Batch { actions: Vec<Action> },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedFile {
    pub path: String,
    /// Blob holding the old content (a symlink's target); None means the
    /// file did not exist.
    pub blob: Option<String>,
    pub mode: u32,
    /// What the operation left in its place (see `fingerprint`).
    #[serde(default)]
    pub after: Option<String>,
}

/// The mode git gives a symlink.
const LINK: u32 = 0o120000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub label: String,
    pub time: i64,
    pub action: Action,
}

fn journal_path(repo: &Repository) -> PathBuf {
    repo.path().join("arbor").join("undo.json")
}

pub fn load(repo: &Repository) -> Vec<Entry> {
    std::fs::read_to_string(journal_path(repo))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save(repo: &Repository, entries: &[Entry]) -> Result<()> {
    super::write_whole(&journal_path(repo), serde_json::to_string_pretty(entries)?.as_bytes())
}

fn redo_path(repo: &Repository) -> PathBuf {
    repo.path().join("arbor").join("redo.json")
}

/// Something undone, and how to do it again.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Undone {
    /// Its undo entry, which goes back on the undo list.
    entry: Entry,
    again: Action,
    /// What undoing it left behind (see `standing`).
    from: String,
}

fn load_undone(repo: &Repository) -> Vec<Undone> {
    std::fs::read_to_string(redo_path(repo)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_undone(repo: &Repository, undone: &[Undone]) {
    let path = redo_path(repo);
    let saved = match undone {
        [] if !path.exists() => return,
        [] => std::fs::remove_file(&path).is_ok(),
        some => serde_json::to_string(some).is_ok_and(|s| super::write_whole(&path, s.as_bytes()).is_ok()),
    };
    // An old list would redo the wrong thing.
    if !saved {
        let _ = std::fs::remove_file(&path);
    }
}

/// Where HEAD is and what's staged, as a short text to compare later.
fn standing(repo: &Repository) -> String {
    let head = super::head_oid(repo).map(|o| o.to_string()).unwrap_or_default();
    format!("{} {head} {}", super::branches::head_target(repo), index_tree(repo).unwrap_or_else(|| "conflicts".into()))
}

pub fn record(repo: &Repository, label: impl Into<String>, action: Action) {
    let mut entries = load(repo);
    entries.push(Entry { label: label.into(), time: chrono::Utc::now().timestamp(), action });
    if entries.len() > MAX_ENTRIES {
        let drop = entries.len() - MAX_ENTRIES;
        entries.drain(..drop);
    }
    // Failing to write the journal must never fail the operation itself.
    let _ = save(repo, &entries);
    // What was undone before belongs to a course not taken any more.
    save_undone(repo, &[]);
}

/// Take back the newest entry: what it recorded didn't last.
pub fn forget_newest(repo: &Repository) {
    let mut entries = load(repo);
    entries.pop();
    let _ = save(repo, &entries);
}

/// The newest entry, to compare later.
pub fn newest(repo: &Repository) -> Option<String> {
    load(repo).last().and_then(|e| serde_json::to_string(e).ok())
}

/// Rename the newest entry, if one was recorded since `before` was the
/// newest (an operation built on another, like a pull on a merge, shows
/// under its own name).
pub fn relabel_newest(repo: &Repository, before: &Option<String>, label: impl Into<String>) {
    if newest(repo) == *before {
        return;
    }
    let mut entries = load(repo);
    if let Some(last) = entries.last_mut() {
        last.label = label.into();
        let _ = save(repo, &entries);
    }
}

/// Record an operation that changed the index from the tree `before` (from
/// `index_tree`, called before it) to what it is now.
pub fn record_index(repo: &Repository, label: impl Into<String>, before: Option<String>) {
    let Some(tree) = before else { return };
    let after = index_tree(repo);
    if after.as_deref() == Some(tree.as_str()) {
        return;
    }
    let head = super::head_oid(repo).map(|o| o.to_string()).unwrap_or_default();
    record(repo, label, Action::RestoreIndex { tree, after, head: Some(head) });
}

/// Record an operation that changed files in the working tree, whose earlier
/// contents `save_files` kept.
pub fn record_files(repo: &Repository, label: impl Into<String>, mut files: Vec<SavedFile>) {
    let mut changed = false;
    if let Some(root) = repo.workdir() {
        for f in &mut files {
            let Ok(p) = super::in_workdir(root, &f.path) else { continue };
            let now = fingerprint(&p);
            changed |= match &f.blob {
                None => now != "none",
                Some(b) if f.mode == LINK => now != format!("link {b}"),
                Some(b) => now != *b || mode_of(&p) != f.mode,
            };
            f.after = Some(now);
        }
    }
    // Nothing happened (the file was like that already): nothing to undo.
    if changed {
        record(repo, label, Action::RestoreFiles { files });
    }
}

fn mode_of(full: &std::path::Path) -> u32 {
    #[cfg(unix)]
    return full.symlink_metadata().map(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions())).unwrap_or(0);
    #[cfg(not(unix))]
    return if full.exists() { 0o644 } else { 0 };
}

/// What's at a path, as a short text to compare later: a file's or a
/// symlink's hash, "none" when there's nothing.
fn fingerprint(full: &std::path::Path) -> String {
    match full.symlink_metadata() {
        Ok(m) if m.file_type().is_symlink() => {
            let target = std::fs::read_link(full).unwrap_or_default();
            let id = Oid::hash_object(git2::ObjectType::Blob, target.to_string_lossy().as_bytes());
            format!("link {}", id.map(|o| o.to_string()).unwrap_or_default())
        }
        Ok(m) if m.is_dir() => "folder".into(),
        Ok(_) => Oid::hash_file(git2::ObjectType::Blob, full).map(|o| o.to_string()).unwrap_or_else(|_| "unreadable".into()),
        Err(_) => "none".into(),
    }
}

/// The state of the working copy as a short text to compare later: which
/// files are changed or untracked, and their contents.
pub fn worktree_mark(repo: &Repository) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let root = repo.workdir()?;
    let mut o = git2::StatusOptions::new();
    o.include_untracked(true).recurse_untracked_dirs(true).include_ignored(false);
    let mut h = std::hash::DefaultHasher::new();
    for path in super::absent::changed(repo, &mut o).ok()? {
        let path = String::from_utf8_lossy(&path).into_owned();
        path.hash(&mut h);
        if let Ok(full) = super::in_workdir(root, &path) {
            fingerprint(&full).hash(&mut h);
        }
    }
    Some(format!("{:016x}", h.finish()))
}

/// Snapshot the index as a tree so it can be restored later. None when the
/// index has conflicts (a conflicted index can't be written as a tree).
pub fn index_tree(repo: &Repository) -> Option<String> {
    let mut index = repo.index().ok()?;
    // git itself may have written it since (staging Git LFS files does).
    let _ = index.read(false);
    if index.has_conflicts() {
        return None;
    }
    super::absent::tree_of(repo, &mut index).ok().map(|t| t.to_string())
}

/// Record `ResetHead` after an operation moved HEAD from `before` to the current HEAD.
pub fn record_head_move(repo: &Repository, label: impl Into<String>, before: Option<Oid>, mode: &str) {
    if let Some(after) = super::head_oid(repo) {
        if Some(after) == before {
            return;
        }
        record(
            repo,
            label,
            Action::ResetHead {
                oid: before.map(|o| o.to_string()),
                mode: mode.into(),
                expect: after.to_string(),
                branch: super::head_branch(repo),
            },
        );
    }
}

/// Save the current working-tree content of `paths` as blobs.
pub fn save_files(repo: &Repository, paths: &[String]) -> Result<Vec<SavedFile>> {
    let root = repo.workdir().ok_or_else(|| Error::Msg("bare repository".into()))?;
    let mut out = Vec::new();
    for p in paths {
        let full = super::in_workdir(root, p)?;
        let kind = full.symlink_metadata().ok();
        let (blob, mode) = match kind {
            // The link itself, not the file it points to.
            Some(m) if m.file_type().is_symlink() => {
                let target = std::fs::read_link(&full)?;
                (Some(repo.blob(target.to_string_lossy().as_bytes())?), LINK)
            }
            Some(m) if m.is_file() => (Some(repo.blob(&std::fs::read(&full)?)?), mode_of(&full)),
            _ => (None, 0),
        };
        out.push(SavedFile { path: p.clone(), blob: blob.map(|b| b.to_string()), mode, after: None });
    }
    Ok(out)
}

/// Write a saved file back to the working tree (or remove it, if it didn't
/// exist when it was saved).
fn put_back(repo: &Repository, root: &std::path::Path, f: &SavedFile) -> Result<()> {
    // The journal is a file on disk: never trust its paths blindly.
    let full = super::in_workdir(root, &f.path)?;
    let there = full.symlink_metadata().ok();
    let Some(b) = &f.blob else {
        if there.is_some_and(|m| !m.is_dir()) {
            std::fs::remove_file(&full)?;
            super::remove_empty_folders(root, &full);
        }
        return Ok(());
    };
    let blob = repo.find_blob(oid(b)?)?;
    if let Some(dir) = full.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // A link in the way would have its target written to instead.
    if there.is_some_and(|m| m.file_type().is_symlink()) || f.mode == LINK {
        let _ = std::fs::remove_file(&full);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if f.mode == LINK {
            use std::os::unix::ffi::OsStrExt;
            std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(blob.content()), &full)?;
            return Ok(());
        }
        std::fs::write(&full, blob.content())?;
        if f.mode != 0 {
            let _ = std::fs::set_permissions(&full, std::fs::Permissions::from_mode(f.mode & 0o777));
        }
    }
    #[cfg(not(unix))]
    std::fs::write(&full, blob.content())?;
    Ok(())
}

pub fn list(repo_path: &str) -> Result<Vec<Entry>> {
    let repo = super::open(repo_path)?;
    let mut e = load(&repo);
    e.reverse();
    Ok(e)
}

/// Reverse the most recent operation. Returns its label.
pub fn undo(repo_path: &str) -> Result<String> {
    let repo = super::open(repo_path)?;
    super::rebase::require_not_paused(&repo)?;
    let mut entries = load(&repo);
    let Some(entry) = entries.pop() else {
        return err("Nothing to undo.");
    };
    let again = reverse(&repo, &entry.action)?;
    save(&repo, &entries)?;
    let mut undone = vec![];
    if let Some(again) = again {
        undone = load_undone(&repo);
        undone.push(Undone { entry: entry.clone(), again, from: standing(&repo) });
    }
    save_undone(&repo, &undone);
    Ok(entry.label)
}

/// What `redo` would do again, if it still can.
pub fn undone(repo_path: &str) -> Result<Option<Entry>> {
    let repo = super::open(repo_path)?;
    let Some(last) = load_undone(&repo).pop() else { return Ok(None) };
    Ok((last.from == standing(&repo)).then_some(last.entry))
}

/// Do again what was undone last. Returns its label.
pub fn redo(repo_path: &str) -> Result<String> {
    let repo = super::open(repo_path)?;
    super::rebase::require_not_paused(&repo)?;
    let mut undone = load_undone(&repo);
    let Some(last) = undone.pop() else {
        return err("Nothing to redo.");
    };
    if last.from != standing(&repo) {
        return err("The repository changed since this was undone, so it can't be redone safely.");
    }
    apply(&repo, &last.again)?;
    let mut entries = load(&repo);
    entries.push(last.entry.clone());
    save(&repo, &entries)?;
    save_undone(&repo, &undone);
    Ok(last.entry.label)
}

/// Undo `action`, and work out what would do it again. None for a merge that
/// stopped on conflicts: doing that again is merging again.
fn reverse(repo: &Repository, action: &Action) -> Result<Option<Action>> {
    let some = |v: &str| (!v.is_empty()).then(|| v.to_string());
    let at_head = || super::head_oid(repo).map(|o| o.to_string()).unwrap_or_default();
    let again = match action {
        Action::Batch { actions } => {
            // Undone last to first, so that's the order to put them in for
            // a batch that does them first to last.
            let mut again = Some(vec![]);
            for a in actions.iter().rev() {
                let one = reverse(repo, a)?;
                again = again.zip(one).map(|(mut all, one)| {
                    all.push(one);
                    all
                });
            }
            return Ok(again.map(|actions| Action::Batch { actions }));
        }
        // These change files in ways only a look at them tells.
        Action::RestoreStash { oid: id, reset_worktree, .. } => {
            let list = Action::DropStash { oid: id.clone() };
            if !reset_worktree {
                apply(repo, action)?;
                return Ok(Some(list));
            }
            return with_files(repo, action, Some(list), changed_paths(repo)?);
        }
        Action::PopStash { expect } => {
            let message = super::stash::message_of(repo, expect);
            let list = message.map(|message| Action::RestoreStash { oid: expect.clone(), message, reset_worktree: false, expect: None });
            return with_files(repo, action, list, super::stash::paths_in(repo, oid(expect)?)?);
        }
        Action::ResetWorktree { .. } => return with_files(repo, action, None, changed_paths(repo)?),
        Action::RestoreFiles { files } => {
            let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
            let mut now = save_files(repo, &paths)?;
            apply(repo, action)?;
            note_after(repo, &mut now);
            return Ok(Some(Action::RestoreFiles { files: now }));
        }
        Action::Checkout { .. } => {
            let from = super::branches::head_target(repo);
            apply(repo, action)?;
            return Ok(Some(Action::Checkout { previous: from, expect: at_head() }));
        }
        Action::RestoreIndex { tree, after, head } => after.as_ref().map(|a| Action::RestoreIndex { tree: a.clone(), after: Some(tree.clone()), head: head.clone() }),
        Action::ResetHead { oid: to, mode, expect, branch } => Some(Action::ResetHead {
            oid: some(expect),
            mode: if to.is_none() { "soft".into() } else { mode.clone() },
            expect: to.clone().unwrap_or_default(),
            branch: branch.clone(),
        }),
        Action::RecreateBranch { name, oid, .. } => Some(Action::DeleteBranch { name: name.clone(), expect: oid.clone() }),
        Action::DeleteBranch { name, .. } => Some(super::branches::branch_as_it_is(repo, name)?),
        Action::RenameBranch { from, to } => Some(Action::RenameBranch { from: to.clone(), to: from.clone() }),
        Action::RecreateTag { name, .. } => Some(Action::DeleteTag { name: name.clone() }),
        Action::DeleteTag { name } => {
            let target = repo.find_reference(&format!("refs/tags/{name}"))?.target();
            target.map(|t| Action::RecreateTag { name: name.clone(), target: t.to_string() })
        }
        Action::RemoveRemote { name } => Some(super::branches::remote_as_it_is(repo, name)?),
        Action::RecreateRemote { name, .. } => Some(Action::RemoveRemote { name: name.clone() }),
        Action::SetUpstream { branch, .. } => {
            let now = repo.find_branch(branch, git2::BranchType::Local)?.upstream().ok().and_then(|u| u.name().ok().flatten().map(str::to_string));
            Some(Action::SetUpstream { branch: branch.clone(), previous: now })
        }
        Action::AbortMerge { .. } | Action::DropStash { .. } => None,
    };
    apply(repo, action)?;
    Ok(again)
}

/// Run `action`, which changes the files `paths` and the index. Again is
/// putting those back as they were, and `list` for the stash list.
fn with_files(repo: &Repository, action: &Action, list: Option<Action>, paths: Vec<String>) -> Result<Option<Action>> {
    let before = Before::of(repo, &paths)?;
    apply(repo, action)?;
    if index_tree(repo).is_none() {
        return Ok(None);
    }
    Ok(before.back(repo, list))
}

/// Some files and the index as they are, before something changes them.
pub struct Before {
    files: Vec<SavedFile>,
    staged: Option<String>,
}

impl Before {
    pub fn of(repo: &Repository, paths: &[String]) -> Result<Before> {
        Ok(Before { files: save_files(repo, paths)?, staged: index_tree(repo) })
    }

    /// What puts them back as they were, from how they are now; `list` does
    /// the same for the stash list. None when the index had conflicts.
    pub fn back(self, repo: &Repository, list: Option<Action>) -> Option<Action> {
        let mut files = self.files;
        note_after(repo, &mut files);
        let head = super::head_oid(repo).map(|o| o.to_string());
        let index = Action::RestoreIndex { tree: self.staged?, after: index_tree(repo), head };
        // (Run last to first: the files first, as they're what can refuse.)
        Some(Action::Batch { actions: list.into_iter().chain([index, Action::RestoreFiles { files }]).collect() })
    }
}

/// What a hard reset to `target` throws away: changes that aren't committed,
/// and files not in git where `target` has one.
pub fn before_hard_reset(repo: &Repository, target: Oid) -> Result<Before> {
    let mut o = git2::StatusOptions::new();
    o.include_untracked(false).include_ignored(false);
    let mut paths: Vec<String> = super::absent::changed(repo, &mut o)?.into_iter().filter_map(|p| String::from_utf8(p).ok()).collect();
    let (index, to) = (repo.index()?, repo.find_commit(target)?.tree()?);
    let head = super::head_oid(repo).and_then(|h| repo.find_commit(h).ok()?.tree().ok());
    for d in repo.diff_tree_to_tree(head.as_ref(), Some(&to), None)?.deltas() {
        let Some(p) = d.new_file().path() else { continue };
        if index.get_path(p, 0).is_none() && super::file_in(&to, p).is_some() {
            paths.push(super::slashes(p));
        }
    }
    paths.sort();
    paths.dedup();
    let mut before = Before::of(repo, &paths)?;
    // (Nothing there: nothing lost, and going back removes the target's.)
    before.files.retain(|f| f.blob.is_some() || head.as_ref().is_some_and(|h| super::file_in(h, std::path::Path::new(&f.path)).is_some()));
    Ok(before)
}

/// Record a hard reset from `head`, with what it threw away.
pub fn record_hard_reset(repo: &Repository, label: impl Into<String>, head: Option<Oid>, lost: Before) {
    let now = super::head_oid(repo);
    let tree = head.and_then(|h| repo.find_commit(h).ok()?.tree().ok());
    let (Some(from), Some(to), Some(tree), Some(staged)) = (head, now, tree, lost.staged) else {
        return record_head_move(repo, label, head, "hard");
    };
    if lost.files.is_empty() && staged == tree.id().to_string() {
        return record_head_move(repo, label, head, "hard");
    }
    let mut files = lost.files;
    note_after(repo, &mut files);
    let mut actions = vec![Action::RestoreIndex { tree: staged, after: Some(tree.id().to_string()), head: Some(from.to_string()) }];
    let moved = from != to;
    if moved {
        // They're put back after going back to `head`, which leaves its own
        // files there (it refuses when those have changed since).
        for f in &mut files {
            f.after = super::file_in(&tree, std::path::Path::new(&f.path)).is_none().then(|| "none".into());
        }
    }
    actions.push(Action::RestoreFiles { files });
    if moved {
        actions.push(Action::ResetHead { oid: Some(from.to_string()), mode: "hard".into(), expect: to.to_string(), branch: super::head_branch(repo) });
    }
    // Run last to first.
    record(repo, label, Action::Batch { actions });
}

/// Files that differ from HEAD, untracked ones too.
fn changed_paths(repo: &Repository) -> Result<Vec<String>> {
    let mut o = git2::StatusOptions::new();
    o.include_untracked(true).recurse_untracked_dirs(true).include_ignored(false);
    Ok(super::absent::changed(repo, &mut o)?.into_iter().filter_map(|p| String::from_utf8(p).ok()).filter(|p| !p.ends_with('/')).collect())
}

fn note_after(repo: &Repository, files: &mut [SavedFile]) {
    let Some(root) = repo.workdir() else { return };
    for f in files {
        f.after = super::in_workdir(root, &f.path).ok().map(|p| fingerprint(&p));
    }
}

fn check_head(repo: &Repository, expect: &str) -> Result<()> {
    let now = super::head_oid(repo).map(|o| o.to_string()).unwrap_or_default();
    if now != expect {
        return err("The repository changed since this operation, so it can't be undone safely.");
    }
    Ok(())
}

/// "a.txt", "a.txt and b.txt", "a.txt, b.txt and 3 more".
fn name_some(paths: &[String]) -> String {
    match paths {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
    }
}

/// Refuse when the working copy isn't as the operation left it.
fn check_worktree(repo: &Repository, expect: &Option<String>) -> Result<()> {
    if expect.is_some() && worktree_mark(repo) != *expect {
        return err("Files have changed since, and undoing this would throw those changes away. To go ahead anyway, discard them first.");
    }
    Ok(())
}

/// Put back the index entries that differ between the trees `before` and
/// `after`, leaving alone what has been staged differently since.
fn restore_index(repo: &Repository, before: &git2::Tree, after: &git2::Tree) -> Result<()> {
    let diff = repo.diff_tree_to_tree(Some(after), Some(before), None)?;
    let mut index = repo.index()?;
    let (mut done, mut skipped) = (0, vec![]);
    for d in diff.deltas() {
        let Some(path) = d.new_file().path().or(d.old_file().path()) else { continue };
        let left = after.get_path(path).ok().map(|e| (e.id(), e.filemode() as u32));
        let now = index.get_path(path, 0).map(|e| (e.id, e.mode));
        if now != left {
            skipped.push(path.to_string_lossy().into_owned());
            continue;
        }
        match super::file_in(before, path) {
            Some(e) => index.add(&super::index_entry(path, &e))?,
            None => index.remove(path, 0)?,
        }
        done += 1;
    }
    if done == 0 && !skipped.is_empty() {
        return err(format!("{} changed in the staged files since, so this can't be undone.", name_some(&skipped)));
    }
    index.write()?;
    Ok(())
}

fn apply(repo: &Repository, action: &Action) -> Result<()> {
    match action {
        Action::RestoreIndex { tree, after, head } => {
            // After a commit made elsewhere, the old index would show up as
            // changes that take that commit back.
            if let Some(h) = head {
                check_head(repo, h)?;
            }
            let tree = repo.find_tree(oid(tree)?)?;
            match after {
                Some(a) => restore_index(repo, &tree, &repo.find_tree(oid(a)?)?)?,
                None => {
                    let mut index = repo.index()?;
                    index.read_tree(&tree)?;
                    index.write()?;
                }
            }
        }
        Action::ResetHead { oid: target, mode, expect, branch } => {
            check_head(repo, expect)?;
            match target {
                Some(t) if mode == "keep" => super::advance_head(repo, oid(t)?, "undo: moving back")?,
                Some(t) if mode == "hard" => {
                    if !super::tracked_clean(repo)? {
                        return err("Commit or stash your changes before undoing this.");
                    }
                    hard_reset_to(repo, oid(t)?)?;
                }
                Some(t) => {
                    let obj = repo.find_object(oid(t)?, None)?;
                    repo.reset(&obj, if mode == "mixed" { ResetType::Mixed } else { ResetType::Soft }, None)?;
                }
                None => {
                    // Undo the first commit: delete the branch, keep the index.
                    let name = branch.clone().ok_or_else(|| Error::Msg("No branch to reset.".into()))?;
                    repo.find_reference(&format!("refs/heads/{name}"))?.delete()?;
                }
            }
        }
        Action::Checkout { previous, expect } => {
            check_head(repo, expect)?;
            super::branches::checkout_target(repo, previous)?;
        }
        Action::RecreateBranch { name, oid: o, upstream, config } => {
            let c = repo.find_commit(oid(o)?)?;
            let mut b = repo.branch(name, &c, false)?;
            if let Some(u) = upstream {
                let _ = b.set_upstream(Some(u));
            }
            let mut local = repo.config()?.open_level(git2::ConfigLevel::Local)?;
            for (k, v) in config {
                local.set_str(&format!("branch.{name}.{k}"), v)?;
            }
        }
        Action::DeleteBranch { name, expect } => {
            let mut b = repo.find_branch(name, git2::BranchType::Local)?;
            if b.get().target().map(|o| o.to_string()).as_deref() != Some(expect.as_str()) {
                return err(format!("Branch '{name}' has new commits, so it wasn't deleted."));
            }
            if b.is_head() {
                return err(format!("Switch away from '{name}' before undoing its creation."));
            }
            b.delete()?;
        }
        Action::RenameBranch { from, to } => {
            let mut b = repo.find_branch(to, git2::BranchType::Local)?;
            b.rename(from, false)?;
            super::stack::renamed(repo, to, from)?;
        }
        Action::RecreateTag { name, target } => {
            repo.reference(&format!("refs/tags/{name}"), oid(target)?, false, "arbor: undo delete tag")?;
        }
        Action::DeleteTag { name } => {
            repo.tag_delete(name)?;
        }
        Action::RestoreFiles { files } => {
            let root = repo.workdir().ok_or_else(|| Error::Msg("bare repository".into()))?;
            // Edited since: putting the old contents back would lose that.
            let edited: Vec<String> = files
                .iter()
                .filter(|f| f.after.is_some() && super::in_workdir(root, &f.path).is_ok_and(|p| Some(fingerprint(&p)) != f.after))
                .map(|f| f.path.clone())
                .collect();
            if !edited.is_empty() {
                return err(format!(
                    "{} changed since, and undoing this would overwrite {} changes.",
                    name_some(&edited),
                    if edited.len() == 1 { "its" } else { "their" }
                ));
            }
            // Those that go first: one can be in a folder where a file was.
            let (put, gone): (Vec<_>, Vec<_>) = files.iter().partition(|f| f.blob.is_some());
            for f in gone.into_iter().chain(put) {
                put_back(repo, root, f)?;
            }
        }
        Action::RestoreStash { oid: o, message, reset_worktree, expect } => {
            if *reset_worktree {
                check_worktree(repo, expect)?;
                reset_worktree_hard(repo)?;
            }
            super::stash::restore_entry(repo, oid(o)?, message)?;
        }
        Action::DropStash { oid: o } => super::stash::forget(repo, oid(o)?)?,
        Action::PopStash { expect } => {
            let top = super::stash::top_oid(repo)?;
            if top.map(|o| o.to_string()).as_deref() != Some(expect.as_str()) {
                return err("The stash list changed, so the stash wasn't restored.");
            }
            super::stash::put_back(&mut Repository::open(repo.path())?)?;
        }
        Action::ResetWorktree { expect } => {
            check_worktree(repo, expect)?;
            reset_worktree_hard(repo)?;
        }
        Action::AbortMerge { oid: o } => {
            check_head(repo, o)?;
            hard_reset_to(repo, oid(o)?)?;
            repo.cleanup_state()?;
        }
        Action::RemoveRemote { name } => repo.remote_delete(name)?,
        Action::RecreateRemote { name, url, config, refs } => {
            if repo.find_remote(name).is_ok() {
                return err(format!("There's already a remote called '{name}'."));
            }
            if config.is_empty() {
                repo.remote(name, url)?;
            }
            let mut local = repo.config()?.open_level(git2::ConfigLevel::Local)?;
            for (k, v) in config {
                // What a branch tracks now stays, if it's something else.
                if k.starts_with("branch.") {
                    if local.get_entry(k).is_err() {
                        local.set_str(k, v)?;
                    }
                } else {
                    // Added, not replaced: a remote can have several of each.
                    // (libgit2 writes the value as it is here, unlike set_str.)
                    let mut quoted = String::new();
                    for c in v.chars() {
                        match c {
                            '\\' | '"' => quoted.extend(['\\', c]),
                            '\n' => quoted.push_str("\\n"),
                            '\t' => quoted.push_str("\\t"),
                            c => quoted.push(c),
                        }
                    }
                    local.set_multivar(k, "a^", &quoted)?;
                }
            }
            for (full, to) in refs {
                let _ = match to.strip_prefix("ref: ") {
                    Some(t) => repo.reference_symbolic(full, t, false, "arbor: undo remove remote"),
                    None => repo.reference(full, oid(to)?, false, "arbor: undo remove remote"),
                };
            }
        }
        Action::SetUpstream { branch, previous } => {
            let mut b = repo.find_branch(branch, git2::BranchType::Local)?;
            b.set_upstream(previous.as_deref())?;
        }
        Action::Batch { actions } => {
            for a in actions.iter().rev() {
                apply(repo, a)?;
            }
        }
    }
    Ok(())
}

/// Reset tracked files to HEAD and remove untracked files.
pub fn reset_worktree_hard(repo: &Repository) -> Result<()> {
    if let Some(h) = super::head_oid(repo) {
        hard_reset_to(repo, h)?;
    }
    if !super::absent::sparse(repo) {
        repo.checkout_head(Some(super::forced(repo).remove_untracked(true)))?;
        return Ok(());
    }
    // (That would write the files a sparse checkout leaves out.)
    let Some(root) = repo.workdir() else { return Ok(()) };
    for p in changed_paths(repo)? {
        let full = super::in_workdir(root, &p)?;
        let _ = std::fs::remove_file(&full);
        super::remove_empty_folders(root, &full);
    }
    Ok(())
}
