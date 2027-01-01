//! Stashes: save, apply, pop, drop — all undoable.

use super::undo::{self, Action};
use super::{err, open, short, signature, Error, Result};
use git2::{Oid, Repository, StashApplyOptions};
use serde::Serialize;

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StashEntry {
    pub index: usize,
    pub oid: String,
    pub message: String,
    pub branch: Option<String>,
    pub time: i64,
    pub has_untracked: bool,
}

/// "On main: message" → "message", as shown in the stash list.
fn pretty(message: &str) -> String {
    match message.split_once(": ") {
        Some((_, rest)) => rest.to_string(),
        None => message.to_string(),
    }
}

pub fn list(repo_path: &str) -> Result<Vec<StashEntry>> {
    let mut repo = open(repo_path)?;
    let mut raw: Vec<(usize, String, Oid)> = vec![];
    repo.stash_foreach(|i, msg, id| {
        raw.push((i, msg.to_string(), *id));
        true
    })?;
    let mut out = vec![];
    for (index, message, id) in raw {
        let c = repo.find_commit(id)?;
        // "On main: message" / "WIP on main: abc123 summary"
        let branch = message
            .strip_prefix("WIP on ")
            .or_else(|| message.strip_prefix("On "))
            .and_then(|r| r.split_once(':'))
            .map(|(b, _)| b.to_string());
        out.push(StashEntry {
            index,
            oid: id.to_string(),
            message: pretty(&message),
            branch,
            time: c.time().seconds(),
            has_untracked: c.parent_count() > 2,
        });
    }
    Ok(out)
}

pub fn top_oid(repo: &Repository) -> Result<Option<Oid>> {
    Ok(repo.find_reference("refs/stash").ok().and_then(|r| r.target()))
}

fn entry_at(repo: &mut Repository, index: usize) -> Result<(Oid, String)> {
    let mut found = None;
    repo.stash_foreach(|i, msg, id| {
        if i == index {
            found = Some((*id, msg.to_string()));
            false
        } else {
            true
        }
    })?;
    found.ok_or_else(|| Error::Msg("That stash no longer exists.".into()))
}

/// Where a stash is in the list now. The UI names stashes by their commit:
/// one made elsewhere since it last looked moves all the others down.
pub fn index_of(repo_path: &str, id: &str) -> Result<usize> {
    let mut found = None;
    open(repo_path)?.stash_foreach(|i, _, o| {
        if o.to_string() == id {
            found = Some(i);
        }
        found.is_none()
    })?;
    found.ok_or_else(|| Error::Msg("That stash no longer exists.".into()))
}

/// Put a stash commit back on top of the stash list.
pub fn restore_entry(repo: &Repository, id: Oid, message: &str) -> Result<()> {
    let sig = signature(repo)?;
    let mut reflog = repo.reflog("refs/stash")?;
    reflog.append(id, &sig, Some(message))?;
    reflog.write()?;
    repo.reference("refs/stash", id, true, message)?;
    // Creating the ref may log a second entry; keep exactly one.
    let mut reflog = repo.reflog("refs/stash")?;
    if reflog.len() >= 2 {
        let a = reflog.get(0).map(|e| e.id_new());
        let b = reflog.get(1).map(|e| e.id_new());
        if a == Some(id) && b == Some(id) {
            reflog.remove(0, false)?;
            reflog.write()?;
        }
    }
    Ok(())
}

/// The message a stash has in the list.
pub fn message_of(repo: &Repository, id: &str) -> Option<String> {
    let log = repo.reflog("refs/stash").ok()?;
    log.iter().find(|e| e.id_new().to_string() == id).and_then(|e| e.message().ok().flatten().map(str::to_string))
}

/// Take a stash off the list.
pub fn forget(repo: &Repository, id: Oid) -> Result<()> {
    let mut repo = Repository::open(repo.path())?;
    let at = index_of(&repo.path().to_string_lossy(), &id.to_string())?;
    Ok(repo.stash_drop(at)?)
}

/// The files a stash has something about.
pub fn paths_in(repo: &Repository, id: Oid) -> Result<Vec<String>> {
    let stash = repo.find_commit(id)?;
    let base = stash.parent(0)?.tree()?;
    let mut paths = std::collections::BTreeSet::new();
    let mut add = |from: Option<&git2::Tree>, to: &git2::Tree| -> Result<()> {
        for d in repo.diff_tree_to_tree(from, Some(to), None)?.deltas() {
            paths.extend([d.old_file().path(), d.new_file().path()].into_iter().flatten().map(super::slashes));
        }
        Ok(())
    };
    add(Some(&base), &stash.tree()?)?;
    add(Some(&base), &stash.parent(1)?.tree()?)?;
    if let Ok(untracked) = stash.parent(2) {
        add(None, &untracked.tree()?)?;
    }
    Ok(paths.into_iter().collect())
}

pub fn save(repo_path: &str, message: Option<&str>, include_untracked: bool, keep_index: bool, quiet: bool) -> Result<()> {
    save_paths(repo_path, message, include_untracked, keep_index, quiet, &[])
}

/// Stash changes, only in `paths` when given (like `git stash push -- paths`).
pub fn save_paths(repo_path: &str, message: Option<&str>, include_untracked: bool, keep_index: bool, quiet: bool, paths: &[String]) -> Result<()> {
    let repo = open(repo_path)?;
    let sig = signature(&repo)?;
    let msg = message.filter(|m| !m.trim().is_empty());
    let id = save_changes(&repo, repo_path, &sig, msg, include_untracked, keep_index, paths)?;
    let label = match (msg, paths.len()) {
        (Some(m), _) => format!("Stash \"{m}\""),
        (None, 0) => "Stash changes".to_string(),
        (None, 1) => format!("Stash {}", paths[0]),
        (None, n) => format!("Stash {n} files"),
    };
    if !quiet {
        undo::record(&repo, label, Action::PopStash { expect: id.to_string() });
    }
    Ok(())
}

/// Stash the changes in `paths` (files or folders; none: all of them), as
/// `git stash push -- paths` does, leaving every other change alone.
///
/// libgit2 can do this, but it writes through links that took a file's
/// place, leaves some staged deletions behind, puts every untracked file in
/// a partial stash, and takes seconds with a few thousand paths. So the stash
/// commits are built here (as `snapshot` does) and then just the changed
/// files are put back as they are at HEAD.
fn save_changes(repo: &Repository, repo_path: &str, sig: &git2::Signature, msg: Option<&str>, include_untracked: bool, keep_index: bool, paths: &[String]) -> Result<Oid> {
    let Some(made) = stash_commit(repo, repo_path, sig, msg, include_untracked, paths)? else {
        return err("There are no local changes to stash.");
    };
    restore_entry(repo, made.id, &made.message)?;
    // Now take the chosen changes out: the index back to HEAD for those
    // files (unless keeping the index), the files back to match it.
    let head_tree = repo.head()?.peel_to_tree()?;
    let mut index = repo.index()?;
    let root = repo.workdir().ok_or_else(|| Error::Msg("This repository has no working tree.".into()))?;
    if !keep_index {
        for p in &made.staged {
            let path = std::path::Path::new(p);
            match super::file_in(&head_tree, path) {
                Some(t) => index.add(&super::index_entry(path, &t))?,
                None => {
                    let _ = index.remove_path(path);
                }
            }
        }
        index.write()?;
    }
    for p in &made.untracked {
        remove_file(root, p);
    }
    let mut back: Vec<String> = made.staged.into_iter().chain(made.worktree).collect();
    back.sort();
    back.dedup();
    put_files_back(repo, &mut index, &back)?;
    Ok(made.id)
}

/// What `stash_commit` put in a stash.
struct Made {
    id: Oid,
    message: String,
    staged: Vec<String>,
    worktree: Vec<String>,
    untracked: Vec<String>,
}

/// Build a stash's commits, as `git stash create` does: nothing in the
/// working tree or the index changes. None when there's nothing to put in it.
fn stash_commit(repo: &Repository, repo_path: &str, sig: &git2::Signature, msg: Option<&str>, include_untracked: bool, paths: &[String]) -> Result<Option<Made>> {
    if super::unborn(repo) {
        return err("Stashing needs a first commit to compare your changes with. Make the first commit, then try again.");
    }
    let index = repo.index()?;
    if index.has_conflicts() {
        return err("Some files still have conflicts. Resolve them (or abort the merge) first.");
    }
    let root = repo.workdir().ok_or_else(|| Error::Msg("This repository has no working tree.".into()))?.to_path_buf();
    let head = repo.head()?.peel_to_commit()?;
    let head_tree = head.tree()?;
    let branch = super::head_branch(repo).unwrap_or_else(|| "(no branch)".into());
    let head_line = format!("{} {}", short(head.id()), super::summary(&head));

    // What changed among the chosen paths. A chosen file that was staged as
    // a rename brings the file it was renamed from along.
    let some = chooser(paths);
    let chosen = |p: &str| paths.is_empty() || some(p);
    let mut so = git2::StatusOptions::new();
    so.include_untracked(include_untracked || !paths.is_empty()).recurse_untracked_dirs(true).include_ignored(false).renames_head_to_index(!paths.is_empty());
    let mut staged: Vec<String> = vec![];
    let mut worktree: Vec<String> = vec![];
    let mut untracked: Vec<String> = vec![];
    let left = super::absent::LeftOut::of(repo);
    for e in repo.statuses(Some(&mut so))?.iter() {
        let Ok(path) = e.path() else { continue };
        // A staged rename is one entry; the list shows it by its new name.
        let renamed = e.head_to_index().and_then(|d| {
            let new = d.new_file().path()?.to_string_lossy().into_owned();
            let old = d.old_file().path()?.to_string_lossy().into_owned();
            (new != old).then_some((new, old))
        });
        if !chosen(path) && !renamed.as_ref().is_some_and(|(n, o)| chosen(n) || chosen(o)) {
            continue;
        }
        let mut st = left.status(&e);
        if st.contains(git2::Status::WT_NEW) {
            // A repository of its own inside this one: git leaves it be, too.
            if path.ends_with('/') {
                continue;
            }
            if head_tree.get_path(std::path::Path::new(path)).is_err() {
                if include_untracked {
                    untracked.push(path.to_string());
                }
                continue;
            }
            // Taken out of the index and kept on disk: still HEAD's file.
            st |= git2::Status::WT_MODIFIED;
        }
        // A submodule's own changes stay in it, as with git; which commit of
        // it is staged is this repository's business.
        if index.get_path(std::path::Path::new(path), 0).is_some_and(|e| e.mode == 0o160000) {
            st &= !(git2::Status::WT_MODIFIED | git2::Status::WT_TYPECHANGE | git2::Status::WT_DELETED);
        }
        if st.intersects(git2::Status::INDEX_NEW | git2::Status::INDEX_MODIFIED | git2::Status::INDEX_DELETED | git2::Status::INDEX_RENAMED | git2::Status::INDEX_TYPECHANGE) {
            match &renamed {
                Some((n, o)) => {
                    staged.push(n.clone());
                    staged.push(o.clone());
                }
                None => staged.push(path.to_string()),
            }
        }
        if st.intersects(git2::Status::WT_MODIFIED | git2::Status::WT_DELETED | git2::Status::WT_TYPECHANGE | git2::Status::WT_RENAMED) {
            worktree.push(renamed.as_ref().map(|(n, _)| n.clone()).unwrap_or_else(|| path.to_string()));
        }
    }
    // Staged as deleted, but there (again) on disk: that's a change to keep too.
    let on_disk = |p: &String| root.join(p).symlink_metadata().is_ok_and(|m| !m.is_dir());
    worktree.extend(staged.iter().filter(|p| index.get_path(std::path::Path::new(p), 0).is_none() && on_disk(p)).cloned());
    worktree.sort();
    worktree.dedup();
    if staged.is_empty() && worktree.is_empty() && untracked.is_empty() {
        return Ok(None);
    }

    // Index commit: HEAD with the chosen files as they're staged.
    let mut i_idx = git2::Index::new()?;
    i_idx.read_tree(&head_tree)?;
    for p in &staged {
        match index.get_path(std::path::Path::new(p), 0) {
            Some(e) => i_idx.add(&e)?,
            None => {
                let _ = i_idx.remove_path(std::path::Path::new(p));
            }
        }
    }
    let i_tree = i_idx.write_tree_to(repo)?;

    // The other two go through a second handle with a throwaway index, so
    // files are read with the repository's filters (line endings, LFS).
    let dir = tempfile::tempdir()?;
    let scratch = |file: &str, start: Option<Oid>, add: &dyn Fn(&mut git2::Index) -> std::result::Result<(), git2::Error>| -> Result<Oid> {
        let other = open(repo_path)?;
        let mut idx = git2::Index::open(&dir.path().join(file))?;
        if let Some(t) = start {
            idx.read_tree(&other.find_tree(t)?)?;
        }
        other.set_index(&mut idx)?;
        let mut idx = other.index()?;
        add(&mut idx)?;
        Ok(idx.write_tree_to(&other)?)
    };
    // Working-tree commit: the index commit plus the chosen files as they are on disk.
    let w_tree = scratch("work", Some(i_tree), &|idx| {
        for p in &worktree {
            // (A folder in a file's place holds files of its own.)
            if on_disk(p) {
                idx.add_path(std::path::Path::new(p))?;
            } else {
                let _ = idx.remove_path(std::path::Path::new(p));
            }
        }
        Ok(())
    })?;
    let u_tree = if untracked.is_empty() {
        None
    } else {
        Some(scratch("untracked", None, &|idx| {
            for p in &untracked {
                idx.add_path(std::path::Path::new(p))?;
            }
            Ok(())
        })?)
    };

    let i = repo.find_commit(repo.commit(None, sig, sig, &format!("index on {branch}: {head_line}\n"), &repo.find_tree(i_tree)?, &[&head])?)?;
    let u = match u_tree {
        Some(t) => Some(repo.find_commit(repo.commit(None, sig, sig, &format!("untracked files on {branch}: {head_line}\n"), &repo.find_tree(t)?, &[])?)?),
        None => None,
    };
    let mut parents = vec![&head, &i];
    if let Some(u) = &u {
        parents.push(u);
    }
    let message = match msg {
        Some(m) => format!("On {branch}: {m}"),
        None => format!("WIP on {branch}: {head_line}"),
    };
    let w = repo.commit(None, sig, sig, &format!("{message}\n"), &repo.find_tree(w_tree)?, &parents)?;
    Ok(Some(Made { id: w, message, staged, worktree, untracked }))
}

/// Make these files as the index has them, whatever they are now.
fn put_files_back(repo: &Repository, index: &mut git2::Index, paths: &[String]) -> Result<()> {
    let root = repo.workdir().ok_or_else(|| Error::Msg("This repository has no working tree.".into()))?;
    let mut co = super::forced(repo);
    co.disable_pathspec_match(true);
    let mut any = false;
    for p in paths {
        if index.get_path(std::path::Path::new(p), 0).is_some() {
            co.path(p.as_str());
            any = true;
        } else {
            remove_file(root, p);
        }
    }
    if any {
        repo.checkout_index(Some(index), Some(&mut co))?;
    }
    Ok(())
}

/// Delete a file from the working tree, and the folders it leaves empty.
fn remove_file(root: &std::path::Path, path: &str) {
    let Ok(full) = super::in_workdir(root, path) else { return };
    let _ = std::fs::remove_file(&full);
    super::remove_empty_folders(root, &full);
}

fn apply_opts() -> StashApplyOptions<'static> {
    let mut o = StashApplyOptions::new();
    o.reinstantiate_index();
    o
}

/// Apply a stash, also when other changes are staged (libgit2 refuses
/// then, git doesn't): those are unstaged for the moment and staged again
/// afterwards. Their files in the working tree are never touched.
fn apply_stash(repo: &mut Repository, index: usize) -> std::result::Result<(), git2::Error> {
    let staged = staged_entries(repo)?;
    if staged.is_empty() {
        return repo.stash_apply(index, Some(&mut apply_opts()));
    }
    let head_id = repo.head()?.peel_to_commit()?.id();
    super::patch::unstage_exactly(repo, &repo.find_commit(head_id)?.tree()?, staged.iter().map(|(p, _)| p.as_str()))?;
    let result = repo.stash_apply(index, Some(&mut apply_opts()));
    let head_tree = repo.find_commit(head_id)?.tree()?;
    let mut idx = repo.index()?;
    for (path, entry) in staged {
        // Where the stash staged the same file, its version wins.
        let mine = idx.get_path(std::path::Path::new(&path), 0);
        let at_head = in_tree(&head_tree, std::path::Path::new(&path));
        if result.is_ok() && mine.is_some_and(|e| Some((e.id, e.mode)) != at_head) {
            continue;
        }
        match entry {
            Some(e) => idx.add(&e)?,
            None => {
                let _ = idx.remove_path(std::path::Path::new(&path));
            }
        }
    }
    idx.write()?;
    result
}

/// A file's contents and mode in a tree, as an index entry has them.
fn in_tree(tree: &git2::Tree, path: &std::path::Path) -> Option<(Oid, u32)> {
    super::file_in(tree, path).map(|e| (e.id(), e.filemode() as u32))
}

/// Paths whose index entry differs from HEAD, with that entry (None: deleted in the index).
fn staged_entries(repo: &Repository) -> std::result::Result<Vec<(String, Option<git2::IndexEntry>)>, git2::Error> {
    let head = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
    let index = repo.index()?;
    let diff = repo.diff_tree_to_index(head.as_ref(), Some(&index), None)?;
    Ok(diff
        .deltas()
        .filter_map(|d| d.new_file().path().or(d.old_file().path()).map(super::slashes))
        .map(|p| {
            let e = index.get_path(std::path::Path::new(&p), 0);
            (p, e)
        })
        .collect())
}

fn map_apply(e: git2::Error) -> Error {
    if e.code() == git2::ErrorCode::Conflict {
        Error::Msg("Applying this stash would overwrite your local changes. Commit or stash them first.".into())
    } else if e.code() == git2::ErrorCode::MergeConflict {
        Error::Msg("This stash conflicts with your current files. Conflicting files were left marked.".into())
    } else {
        e.into()
    }
}

pub fn apply(repo_path: &str, index: usize) -> Result<()> {
    let mut repo = open(repo_path)?;
    let (id, msg) = entry_at(&mut repo, index)?;
    let before = undo::Before::of(&repo, &paths_in(&repo, id)?)?;
    let applied = apply_stash(&mut repo, index);
    let conflicted = repo.index()?.has_conflicts();
    if !conflicted {
        applied.map_err(map_apply)?;
    }
    if let Some(back) = before.back(&repo, None) {
        undo::record(&repo, format!("Apply stash \"{}\"", pretty(&msg)), back);
    }
    if conflicted {
        return err(CONFLICTED);
    }
    Ok(())
}

const CONFLICTED: &str = "The stashed changes conflict with the files in your working copy. \
     The conflicts are marked in the affected files, and the stash is kept in the list so nothing is lost.";

pub fn pop(repo_path: &str, index: usize, quiet: bool) -> Result<()> {
    let mut repo = open(repo_path)?;
    let (id, msg) = entry_at(&mut repo, index)?;
    let before = if quiet { None } else { Some(undo::Before::of(&repo, &paths_in(&repo, id)?)?) };
    // Apply, then drop only if nothing conflicted, like `git stash pop`:
    // a conflicted pop keeps the stash so the changes can't be lost.
    let applied = apply_stash(&mut repo, index);
    let conflicted = repo.index()?.has_conflicts();
    let mut list = None;
    if !conflicted {
        applied.map_err(map_apply)?;
        repo.stash_drop(index)?;
        list = Some(Action::RestoreStash { oid: id.to_string(), message: msg.clone(), reset_worktree: false, expect: None });
    }
    if let Some(back) = before.and_then(|b| b.back(&repo, list)) {
        undo::record(&repo, format!("Pop stash \"{}\"", pretty(&msg)), back);
    }
    if conflicted {
        return err(CONFLICTED);
    }
    Ok(())
}

/// Apply and drop the newest stash: what undoing a stash does.
pub fn put_back(repo: &mut Repository) -> Result<()> {
    let (id, _) = entry_at(repo, 0)?;
    clear_kept(repo, id)?;
    apply_stash(repo, 0).map_err(map_apply)?;
    if repo.index()?.has_conflicts() {
        return err(CONFLICTED);
    }
    Ok(repo.stash_drop(0)?)
}

/// Staged changes that were stashed and kept as well ("keep staged") are in
/// the way of their own copies: take them out, they come back with the rest.
fn clear_kept(repo: &Repository, id: Oid) -> Result<()> {
    let stash = repo.find_commit(id)?;
    let (base, was_staged) = (stash.parent(0)?.tree()?, stash.parent(1)?.tree()?);
    let kept: Vec<String> = staged_entries(repo)?
        .into_iter()
        .filter(|(p, e)| {
            let path = std::path::Path::new(p);
            let same = in_tree(&was_staged, path) == e.as_ref().map(|e| (e.id, e.mode));
            same && repo.status_file(path).is_ok_and(|s| !s.intersects(git2::Status::WT_MODIFIED | git2::Status::WT_DELETED | git2::Status::WT_TYPECHANGE | git2::Status::WT_NEW))
        })
        .map(|(p, _)| p)
        .collect();
    if kept.is_empty() {
        return Ok(());
    }
    super::patch::unstage_exactly(repo, &base, kept.iter().map(String::as_str))?;
    put_files_back(repo, &mut repo.index()?, &kept)
}

pub fn drop(repo_path: &str, index: usize) -> Result<()> {
    let mut repo = open(repo_path)?;
    let (id, msg) = entry_at(&mut repo, index)?;
    repo.stash_drop(index)?;
    undo::record(&repo, format!("Delete stash \"{}\"", pretty(&msg)), Action::RestoreStash { oid: id.to_string(), message: msg, reset_worktree: false, expect: None });
    Ok(())
}

/// Delete several stashes, identified by commit id (indexes shift as entries
/// are dropped), as one undoable step. Undo puts them back in their original
/// relative order, on top of the list.
pub fn drop_many(repo_path: &str, oids: &[String]) -> Result<usize> {
    let mut repo = open(repo_path)?;
    let mut entries: Vec<(usize, Oid, String)> = vec![];
    repo.stash_foreach(|i, msg, id| {
        if oids.iter().any(|o| *o == id.to_string()) {
            entries.push((i, *id, msg.to_string()));
        }
        true
    })?;
    if entries.len() != oids.len() {
        return err("Some of those stashes no longer exist. Nothing was deleted.");
    }
    // Drop from the highest index down so the remaining indexes stay valid.
    entries.sort_by_key(|e| std::cmp::Reverse(e.0));
    for (i, _, _) in &entries {
        repo.stash_drop(*i)?;
    }
    // Undo runs a batch backwards; record newest-first so the oldest is
    // restored first and ends up lowest in the list.
    entries.reverse();
    let n = entries.len();
    let label = match entries.first() {
        Some((_, _, msg)) if n == 1 => format!("Delete stash \"{}\"", pretty(msg)),
        _ => format!("Delete {n} stashes"),
    };
    let mut actions: Vec<Action> = entries
        .into_iter()
        .map(|(_, id, message)| Action::RestoreStash { oid: id.to_string(), message, reset_worktree: false, expect: None })
        .collect();
    if n == 1 {
        undo::record(&repo, label, actions.pop().unwrap());
    } else if n > 1 {
        undo::record(&repo, label, Action::Batch { actions });
    }
    Ok(n)
}

/// Create a branch from a stash and apply it there (like `git stash branch`).
pub fn branch(repo_path: &str, index: usize, name: &str) -> Result<()> {
    let mut repo = open(repo_path)?;
    if !super::tracked_clean(&repo)? {
        return err("Commit or stash your changes before creating a branch from a stash.");
    }
    let (id, _) = entry_at(&mut repo, index)?;
    let base = repo.find_commit(id)?.parent_id(0)?;
    drop_repo(repo);
    super::branches::create_branch(repo_path, name, Some(&base.to_string()), true)?;
    pop(repo_path, index, false)
}

fn drop_repo(_r: Repository) {}

/// Whether a path is one of `paths` or inside one of them. A set lookup
/// per folder of the path, so thousands of paths against thousands of
/// changes stays quick.
fn chooser(paths: &[String]) -> impl Fn(&str) -> bool {
    let set: std::collections::HashSet<String> = paths.iter().map(|p| p.trim_end_matches('/').to_string()).collect();
    move |p: &str| {
        if set.contains(p) {
            return true;
        }
        let mut rest = p;
        while let Some(i) = rest.rfind('/') {
            rest = &rest[..i];
            if set.contains(rest) {
                return true;
            }
        }
        false
    }
}

/// Save a snapshot: every current change (staged, unstaged and untracked)
/// stored as a stash, while the working tree and index stay exactly as they
/// are. Files are never rewritten, which matters for Git LFS ones (libgit2
/// can't smudge those back).
pub fn snapshot(repo_path: &str, name: Option<&str>) -> Result<String> {
    let repo = open(repo_path)?;
    if super::unborn(&repo) {
        return err("Snapshots need a first commit to compare your changes with. Make the first commit, then try again.");
    }
    let label = match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => format!("Snapshot: {n}"),
        None => format!("Snapshot {}", chrono::Local::now().format("%Y-%m-%d %H:%M")),
    };
    let Some(made) = stash_commit(&repo, repo_path, &signature(&repo)?, Some(&label), true, &[])? else {
        return err("There are no changes to snapshot.");
    };
    restore_entry(&repo, made.id, &made.message)?;
    Ok(label)
}

/// Go back to a stash (typically a snapshot): save what's there now as a new
/// snapshot first, so nothing is lost, then clear the working copy and
/// restore the stash's changes, staged ones staged again. Returns the label
/// of the snapshot taken of the current state, if there was anything to keep.
pub fn restore_snapshot(repo_path: &str, stash_oid: &str) -> Result<Option<String>> {
    let target = super::oid(stash_oid)?;
    let label = {
        let repo = open(repo_path)?;
        let summary = super::summary(&repo.find_commit(target)?);
        // "On main: Snapshot: first try" → "first try"
        let rest = summary.split_once(": ").map(|(_, n)| n).unwrap_or(&summary);
        let name = rest.strip_prefix("Snapshot: ").unwrap_or(rest).trim().to_string();
        match snapshot(repo_path, Some(&format!("before going back to “{name}”"))) {
            Ok(l) => Some(l),
            Err(Error::Msg(m)) if m.starts_with("There are no changes") => None,
            Err(e) => return Err(e),
        }
    };
    let mut repo = open(repo_path)?;
    let mut index = None;
    repo.stash_foreach(|i, _, id| {
        if *id == target {
            index = Some(i);
            false
        } else {
            true
        }
    })?;
    let index = index.ok_or_else(|| Error::Msg("That stash no longer exists.".into()))?;
    undo::reset_worktree_hard(&repo)?;
    apply_stash(&mut repo, index).map_err(map_apply)?;
    Ok(label)
}
