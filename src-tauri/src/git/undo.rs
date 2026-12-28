//! The undo journal.
//!
//! Every operation that changes the repository records how to reverse
//! itself. Entries are stored in `.git/arbor/undo.json`, so undo history
//! survives restarts. Undo only runs when what the operation touched still
//! looks the way it left it; otherwise it refuses rather than guess, or
//! throw away work done since (in an editor or a terminal, say).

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
    RecreateBranch { name: String, oid: String, upstream: Option<String> },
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

pub fn record(repo: &Repository, label: impl Into<String>, action: Action) {
    let mut entries = load(repo);
    entries.push(Entry { label: label.into(), time: chrono::Utc::now().timestamp(), action });
    if entries.len() > MAX_ENTRIES {
        let drop = entries.len() - MAX_ENTRIES;
        entries.drain(..drop);
    }
    // Failing to write the journal must never fail the operation itself.
    let _ = save(repo, &entries);
}

/// Take back the newest entry: what it recorded didn't last.
pub fn forget_newest(repo: &Repository) {
    let mut entries = load(repo);
    entries.pop();
    let _ = save(repo, &entries);
}

/// Rename the newest entry, if one was recorded since the journal held
/// `before` entries (an operation built on another, like a pull on a merge,
/// shows under its own name).
pub fn relabel_newest(repo: &Repository, before: usize, label: impl Into<String>) {
    let mut entries = load(repo);
    if entries.len() > before {
        if let Some(last) = entries.last_mut() {
            last.label = label.into();
            let _ = save(repo, &entries);
        }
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
    for e in repo.statuses(Some(&mut o)).ok()?.iter() {
        let path = String::from_utf8_lossy(e.path_bytes()).into_owned();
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
    index.write_tree().ok().map(|t| t.to_string())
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
    apply(&repo, &entry.action)?;
    save(&repo, &entries)?;
    Ok(entry.label)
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
        Action::RecreateBranch { name, oid: o, upstream } => {
            let c = repo.find_commit(oid(o)?)?;
            let mut b = repo.branch(name, &c, false)?;
            if let Some(u) = upstream {
                let _ = b.set_upstream(Some(u));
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
            for f in files {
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
    repo.checkout_head(Some(super::forced(repo).remove_untracked(true)))?;
    Ok(())
}
