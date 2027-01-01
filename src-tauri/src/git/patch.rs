//! Staging, unstaging and discarding: whole files, hunks or single lines.
//!
//! Partial operations build a unified diff containing only the selected
//! lines and apply it with libgit2 — to the index for stage/unstage, to the
//! working tree for discard.

#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use super::diff::{self, DiffSettings, FileDiff, Hunk};
use super::undo;
use super::{err, open, Error, Result};
use git2::{ApplyLocation, Diff, Repository};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize, Debug, Clone)]
pub struct Selection {
    /// Index of the hunk in the diff the UI showed.
    pub hunk: usize,
    /// Indexes into that hunk's `lines` (only '+' and '-' lines matter).
    pub lines: Vec<usize>,
}

/// The mode git gives a submodule.
const GITLINK: u32 = 0o160000;

fn label_for(paths: &[String], verb: &str) -> String {
    match paths.len() {
        1 => format!("{verb} {}", paths[0]),
        n => format!("{verb} {n} files"),
    }
}

// ---------------------------------------------------------------- whole files

pub fn stage_files(repo_path: &str, paths: &[String]) -> Result<()> {
    let repo = open(repo_path)?;
    let before = undo::index_tree(&repo);
    let root = repo.workdir().unwrap().to_path_buf();
    // LFS files go through `git add`, which stores them as LFS pointers, and
    // so do those with another filter.
    let lfs = super::lfs::lfs_paths(&repo, paths);
    let filters = super::filters::Filters::of(&repo);
    let filtered: Vec<String> = paths.iter().filter(|p| filters.as_ref().is_some_and(|f| f.why(p).is_some())).cloned().collect();
    let by_git: HashSet<&String> = lfs.iter().chain(&filtered).collect();
    let mut index = repo.index()?;
    for p in paths {
        if by_git.contains(p) && root.join(p).exists() {
            continue;
        }
        let full = root.join(p);
        if full.symlink_metadata().is_ok() {
            index.add_path(std::path::Path::new(p))?;
        } else if p.contains('\u{fffd}') {
            return err(format!("{p} has characters in its name that aren't UTF-8, so it can't be staged on its own. Stage all does it."));
        } else {
            index.remove_path(std::path::Path::new(p))?;
        }
    }
    index.write()?;
    let there = |l: Vec<String>| l.into_iter().filter(|p| root.join(p).exists()).collect::<Vec<_>>();
    super::lfs::add(&repo, &there(lfs))?;
    super::filters::add(&repo, &there(filtered))?;
    undo::record_index(&repo, label_for(paths, "Stage"), before);
    Ok(())
}

/// Put just these paths back in the index as `head` has them. (libgit2's own
/// takes them for patterns: unstaging "[id].tsx" would unstage "i.tsx" too.)
pub(crate) fn unstage_exactly<'a>(repo: &Repository, head: &git2::Tree, paths: impl Iterator<Item = &'a str>) -> std::result::Result<(), git2::Error> {
    let mut index = repo.index()?;
    for p in paths {
        let path = std::path::Path::new(p);
        // (A conflict here has no entry of its own.)
        if index.get_path(path, 0).is_none() {
            let _ = index.conflict_remove(path);
        }
        match super::file_in(head, path) {
            Some(e) => index.add(&super::index_entry(path, &e))?,
            None => {
                let _ = index.remove(path, 0);
            }
        }
    }
    index.write()
}

pub fn unstage_files(repo_path: &str, paths: &[String]) -> Result<()> {
    let repo = open(repo_path)?;
    let before = undo::index_tree(&repo);
    match repo.head().ok().and_then(|h| h.peel_to_commit().ok()) {
        Some(c) => unstage_exactly(&repo, &c.tree()?, paths.iter().map(String::as_str))?,
        None => {
            let mut index = repo.index()?;
            for p in paths {
                let _ = index.remove_path(std::path::Path::new(p));
            }
            index.write()?;
        }
    }
    undo::record_index(&repo, label_for(paths, "Unstage"), before);
    Ok(())
}

pub fn stage_all(repo_path: &str) -> Result<()> {
    let repo = open(repo_path)?;
    let before = undo::index_tree(&repo);
    let (lfs, all) = (super::lfs::used(&repo), [".".to_string()]);
    if lfs || super::filters::used(&repo) || super::absent::sparse(&repo) {
        // Let git do it, with its filters (LFS or others), and without the
        // files a sparse checkout leaves out.
        if lfs {
            super::lfs::add(&repo, &all)?;
        } else {
            super::filters::add(&repo, &all)?;
        }
    } else {
        let mut index = repo.index()?;
        index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)?;
        index.update_all(["*"].iter(), None)?;
        index.write()?;
    }
    undo::record_index(&repo, "Stage all changes", before);
    Ok(())
}

pub fn unstage_all(repo_path: &str) -> Result<()> {
    let repo = open(repo_path)?;
    let before = undo::index_tree(&repo);
    match repo.head().ok().and_then(|h| h.peel_to_commit().ok()) {
        // Only the index: a reset would also end a merge that's under way,
        // and take its conflicts with it.
        Some(c) => {
            let tree = c.tree()?;
            let mut index = repo.index()?;
            if index.has_conflicts() {
                let diff = repo.diff_tree_to_index(Some(&tree), Some(&index), None)?;
                let staged: Vec<std::path::PathBuf> = diff
                    .deltas()
                    .filter(|d| d.status() != git2::Delta::Conflicted)
                    .filter_map(|d| d.new_file().path().or(d.old_file().path()).map(|p| p.to_path_buf()))
                    .collect();
                for p in staged {
                    match super::file_in(&tree, &p) {
                        Some(e) => index.add(&super::index_entry(&p, &e))?,
                        None => index.remove(&p, 0)?,
                    }
                }
            } else {
                index.read_tree(&tree)?;
            }
            index.write()?;
        }
        None => {
            let mut index = repo.index()?;
            index.clear()?;
            index.write()?;
        }
    }
    undo::record_index(&repo, "Unstage all changes", before);
    Ok(())
}

/// Remove the folders a deleted file leaves empty, up to the working tree,
/// as `git clean` does. Stops at the first folder that still holds anything.
fn remove_empty_parents(root: &std::path::Path, file: &std::path::Path) {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d == root || !d.starts_with(root) || std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

/// Put tracked files back as the index has them: all of them in one go, as
/// each checkout goes through the whole index.
fn restore_from_index(repo: &Repository, root: &std::path::Path, files: &[(&String, git2::IndexEntry)]) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let is_link = |e: &git2::IndexEntry| e.mode == 0o120000;
    let mut co = super::forced(repo);
    co.disable_pathspec_match(true);
    let mut left = git2::StatusOptions::new();
    left.show(git2::StatusShow::Workdir).include_untracked(false).disable_pathspec_match(true);
    for (path, entry) in files {
        let full = super::in_workdir(root, path)?;
        // libgit2 won't turn a symlink back into a file (or the reverse) in place.
        if let Ok(m) = full.symlink_metadata() {
            if m.is_dir() {
                std::fs::remove_dir_all(&full)?;
            } else if m.file_type().is_symlink() != is_link(entry) {
                std::fs::remove_file(&full)?;
            }
        }
        co.path(path.as_str());
        left.pathspec(path.as_str());
    }
    repo.checkout_index(None, Some(&mut co))?;
    // libgit2's checkout skips some names (a backslash in a path, for one);
    // write those out ourselves.
    let left: HashSet<Vec<u8>> = repo.statuses(Some(&mut left))?.iter().filter(|e| !e.status().is_conflicted()).map(|e| e.path_bytes().to_vec()).collect();
    for (path, entry) in files.iter().filter(|(p, _)| left.contains(p.as_bytes())) {
        let full = super::in_workdir(root, path)?;
        let blob = repo.find_blob(entry.id)?;
        let _ = std::fs::remove_file(&full);
        if let Some(d) = full.parent() {
            std::fs::create_dir_all(d)?;
        }
        if is_link(entry) {
            #[cfg(unix)]
            std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(blob.content()), &full)?;
            #[cfg(not(unix))]
            std::fs::write(&full, blob.content())?;
        } else {
            std::fs::write(&full, blob.content())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = if entry.mode == 0o100755 { 0o755 } else { 0o644 };
                std::fs::set_permissions(&full, std::fs::Permissions::from_mode(mode))?;
            }
        }
    }
    Ok(())
}

/// Whether the folder at `dir` has files other than those named in `paths`.
fn holds_more(root: &std::path::Path, dir: &str, paths: &[String]) -> bool {
    let named: HashSet<&str> = paths.iter().map(String::as_str).collect();
    let mut look = vec![root.join(dir)];
    while let Some(d) = look.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { return true };
        for e in entries.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                look.push(e.path());
            } else if !e.path().strip_prefix(root).is_ok_and(|p| named.contains(super::slashes(p).as_str())) {
                return true;
            }
        }
    }
    false
}

/// Throw away unstaged changes to `paths`. Untracked files are deleted.
/// The old contents are kept as blobs so the discard can be undone.
///
/// A folder among them is a repository of its own: a submodule, or one that
/// was cloned or made inside this one. Its history and changes aren't saved
/// here, so nothing could bring them back; as with `git clean`, it stays.
pub fn discard_files(repo_path: &str, paths: &[String]) -> Result<()> {
    let repo = open(repo_path)?;
    let root = repo.workdir().unwrap().to_path_buf();
    let mut index = repo.index()?;
    for p in paths {
        let folder = super::in_workdir(&root, p)?.symlink_metadata().is_ok_and(|m| m.is_dir());
        match index.get_path(std::path::Path::new(p), 0) {
            Some(e) if e.mode == GITLINK => {
                return err(format!("{p} is a submodule. Open it to discard changes inside it, or update it from Submodules in the sidebar to go back to the recorded commit."));
            }
            None if folder => {
                return err(format!("{} is a Git repository of its own, so Arbor won't delete it. If you don't need it, delete the folder yourself.", p.trim_end_matches('/')));
            }
            // A folder took the file's place, and holds files that aren't
            // being discarded: they'd be gone for good.
            Some(_) if folder && holds_more(&root, p, paths) => {
                return err(format!("There's a folder called {p} now, so the file can't be put back. Move the folder first, or discard what's in it too."));
            }
            _ => {}
        }
    }
    let saved = undo::save_files(&repo, paths)?;
    // New files first: they can be in the way of the others.
    let mut announced = false;
    for p in paths {
        if super::absent::staged(&index, p).is_none() {
            announced |= index.remove(std::path::Path::new(p), 0).is_ok();
            let full = super::in_workdir(&root, p)?;
            if full.symlink_metadata().is_ok() {
                std::fs::remove_file(&full)?;
            }
            remove_empty_parents(&root, &full);
        }
    }
    if announced {
        index.write()?;
    }
    let tracked: Vec<_> = paths.iter().filter_map(|p| Some((p, index.get_path(std::path::Path::new(p), 0)?))).collect();
    restore_from_index(&repo, &root, &tracked)?;
    undo::record_files(&repo, label_for(paths, "Discard changes to"), saved);
    Ok(())
}

// --------------------------------------------------------------- partial ops

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    /// Apply the selected part of an old→new diff to the old side.
    Forward,
    /// Revert the selected part of an old→new diff on the new side.
    Reverse,
}

/// The lines were picked by their place in the diff on screen. When the file
/// was saved again meanwhile (`expect` isn't this diff's stamp), those places
/// hold other lines: do nothing, and let the UI show the new diff first.
fn check_stamp(fd: &FileDiff, expect: Option<&str>) -> Result<()> {
    match expect {
        Some(e) if e != fd.stamp => err(format!("STALE:{} changed while you were choosing, so nothing was done. This is how it looks now.", fd.path)),
        _ => Ok(()),
    }
}

fn selected_map(sel: &[Selection]) -> HashMap<usize, HashSet<usize>> {
    let mut m: HashMap<usize, HashSet<usize>> = HashMap::new();
    for s in sel {
        m.entry(s.hunk).or_default().extend(s.lines.iter().copied());
    }
    m
}

/// The file's diff, and which of its lines were picked on screen (hunk → lines).
///
/// A diff that ignores whitespace leaves changes out, and shows unchanged
/// lines as only one side has them: no patch can be made of it. The same
/// lines are then picked in the whole diff, so what was hidden stays as it is.
fn picked<'r>(
    path: &str,
    area: &str,
    sel: &[Selection],
    s: DiffSettings,
    expect: Option<&str>,
    raw: impl Fn(DiffSettings) -> Result<Diff<'r>>,
) -> Result<(FileDiff, HashMap<usize, HashSet<usize>>)> {
    let read = |s: DiffSettings| -> Result<FileDiff> {
        let d = raw(s)?;
        let found = (0..d.deltas().len()).find_map(|i| diff::file_diff(&d, i, true, None).ok().filter(|f| f.path == path));
        found.ok_or_else(|| Error::Msg(format!("That file has no {area} changes any more.")))
    };
    let shown = read(s)?;
    check_stamp(&shown, expect)?;
    let map = selected_map(sel);
    if !s.ignore_whitespace.unwrap_or(false) {
        return Ok((shown, map));
    }
    let number = |l: &diff::Line| (l.origin, if l.origin == '-' { l.old_no } else { l.new_no });
    let mut wanted: HashSet<_> =
        map.iter().filter_map(|(h, lines)| Some((shown.hunks.get(*h)?, lines))).flat_map(|(h, lines)| lines.iter().filter_map(|i| h.lines.get(*i))).filter(|l| l.origin != ' ').map(number).collect();
    let whole = read(DiffSettings { ignore_whitespace: Some(false), ..s })?;
    let mut there: HashMap<usize, HashSet<usize>> = HashMap::new();
    for (hi, h) in whole.hunks.iter().enumerate() {
        for (li, l) in h.lines.iter().enumerate() {
            if l.origin != ' ' && wanted.remove(&number(l)) {
                there.entry(hi).or_default().insert(li);
            }
        }
    }
    if !wanted.is_empty() {
        return err("These lines are mixed up with changes in whitespace, which aren't shown now. Turn off Ignore whitespace to pick them.");
    }
    Ok((whole, there))
}

/// True when every added/removed line of the file is selected.
fn selects_everything(fd: &FileDiff, sel: &HashMap<usize, HashSet<usize>>) -> bool {
    fd.hunks.iter().enumerate().all(|(hi, h)| {
        h.lines.iter().enumerate().all(|(li, l)| l.origin == ' ' || sel.get(&hi).is_some_and(|s| s.contains(&li)))
    })
}

fn push_line(out: &mut Vec<u8>, origin: char, line: &diff::Line, nl: bool) {
    out.push(origin as u8);
    out.extend_from_slice(&line.bytes());
    out.push(b'\n');
    if !nl {
        out.extend_from_slice(b"\\ No newline at end of file\n");
    }
}

/// Build the body (hunks only) of a patch for the selected lines.
fn build_hunks(hunks: &[Hunk], sel: &HashMap<usize, HashSet<usize>>, dir: Direction) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut delta: i64 = 0;
    let mut any = false;
    for (hi, h) in hunks.iter().enumerate() {
        let Some(chosen) = sel.get(&hi) else { continue };
        if !h.lines.iter().enumerate().any(|(li, l)| l.origin != ' ' && chosen.contains(&li)) {
            continue;
        }
        let mapped = h.lines.iter().enumerate().filter_map(|(li, l)| {
            let picked = chosen.contains(&li);
            let origin = match (dir, l.origin, picked) {
                (_, ' ', _) => Some(' '),
                (Direction::Forward, '-', true) => Some('-'),
                (Direction::Forward, '-', false) => Some(' '),
                (Direction::Forward, '+', true) => Some('+'),
                (Direction::Forward, '+', false) => None,
                (Direction::Reverse, '+', true) => Some('-'),
                (Direction::Reverse, '+', false) => Some(' '),
                (Direction::Reverse, '-', true) => Some('+'),
                (Direction::Reverse, '-', false) => None,
                _ => None,
            };
            origin.map(|o| (o, l))
        });
        let mapped: Vec<(char, &diff::Line)> = mapped.collect();
        let count = |without: char| mapped.iter().filter(|(o, _)| *o != without).count() as i64;
        let (pre, post) = (count('+'), count('-'));
        // Only the last line of a file can lack its newline. One that has
        // something put after it gets one, or the two would run together.
        let last = mapped.iter().rposition(|(o, _)| *o != '-');
        let mut body = Vec::new();
        for (i, (o, l)) in mapped.iter().enumerate() {
            let inner = !l.nl && *o != '-' && Some(i) != last;
            if inner && *o == ' ' {
                push_line(&mut body, '-', l, false);
                push_line(&mut body, '+', l, true);
            } else {
                push_line(&mut body, *o, l, l.nl || inner);
            }
        }
        // Where the preimage starts (1-based) in the file the patch applies to.
        let (start, count) = match dir {
            Direction::Forward => (h.old_start as i64, h.old_lines as i64),
            Direction::Reverse => (h.new_start as i64, h.new_lines as i64),
        };
        let first = if count == 0 { start + 1 } else { start };
        // libgit2 finds hunks by their position in the partly patched result,
        // so new_start must be exact.
        let new_start = first + delta;
        let old_hdr = if pre == 0 { first - 1 } else { first };
        out.extend_from_slice(format!("@@ -{},{} +{},{} @@\n", old_hdr.max(0), pre, new_start.max(1), post).as_bytes());
        out.extend_from_slice(&body);
        delta += post - pre;
        any = true;
    }
    any.then_some(out)
}

fn apply_patch(repo: &Repository, text: &[u8], loc: ApplyLocation) -> Result<()> {
    let diff = Diff::from_buffer(text)?;
    repo.apply(&diff, loc, None).map_err(|e| {
        Error::Msg(format!(
            "Couldn't apply that selection ({}). Try selecting the whole hunk.",
            e.message()
        ))
    })
}

/// A name in a patch's header: in quotes, as git has it, when it has spaces
/// or anything else that would end it early.
fn quoted(side: char, path: &str) -> String {
    if !path.contains(|c: char| c == ' ' || c == '"' || c == '\\' || c.is_ascii_control()) {
        return format!("{side}/{path}");
    }
    let mut out = format!("\"{side}/");
    for c in path.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_ascii_control() => out.push_str(&format!("\\{:03o}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `mode`: Some for a new file (its mode), None for an existing one.
fn file_header(path: &str, new_file: Option<u32>, body: Vec<u8>) -> Vec<u8> {
    let (a, b) = (quoted('a', path), quoted('b', path));
    let head = match new_file {
        Some(mode) => {
            let mode = if mode == 0o100755 { "100755" } else { "100644" };
            format!("diff --git {a} {b}\nnew file mode {mode}\n--- /dev/null\n+++ {b}\n")
        }
        None => format!("diff --git {a} {b}\n--- {a}\n+++ {b}\n"),
    };
    let mut out = head.into_bytes();
    out.extend(body);
    out
}

pub fn stage_lines(repo_path: &str, path: &str, sel: &[Selection], s: DiffSettings, expect: Option<&str>) -> Result<()> {
    let repo = open(repo_path)?;
    let (fd, map) = picked(path, "unstaged", sel, s, expect, |s| diff::raw_unstaged(&repo, path, s))?;
    if selects_everything(&fd, &map) {
        return stage_files(repo_path, &[path.to_string()]);
    }
    // The lines are those on disk, and what's stored would be made from them.
    if let Some(why) = super::filters::Filters::of(&repo).and_then(|f| f.why(path)) {
        return err(format!("{path} {why}, so it can only be staged as a whole."));
    }
    let Some(body) = build_hunks(&fd.hunks, &map, Direction::Forward) else { return Ok(()) };
    let untracked = fd.status == "untracked" || fd.status == "added";
    let text = file_header(path, untracked.then_some(fd.new_mode), body);
    let before = undo::index_tree(&repo);
    apply_patch(&repo, &text, ApplyLocation::Index)?;
    undo::record_index(&repo, format!("Stage lines in {path}"), before);
    Ok(())
}

pub fn unstage_lines(repo_path: &str, path: &str, old_path: Option<&str>, sel: &[Selection], s: DiffSettings, expect: Option<&str>) -> Result<()> {
    let repo = open(repo_path)?;
    let (fd, map) = picked(path, "staged", sel, s, expect, |s| diff::raw_staged(&repo, path, old_path, s))?;
    if selects_everything(&fd, &map) {
        let mut paths = vec![path.to_string()];
        if let Some(o) = &fd.old_path {
            paths.push(o.clone());
        }
        return unstage_files(repo_path, &paths);
    }
    let Some(body) = build_hunks(&fd.hunks, &map, Direction::Reverse) else { return Ok(()) };
    let text = file_header(path, None, body);
    let before = undo::index_tree(&repo);
    apply_patch(&repo, &text, ApplyLocation::Index)?;
    undo::record_index(&repo, format!("Unstage lines in {path}"), before);
    Ok(())
}

pub fn discard_lines(repo_path: &str, path: &str, sel: &[Selection], s: DiffSettings, expect: Option<&str>) -> Result<()> {
    let repo = open(repo_path)?;
    let (fd, map) = picked(path, "unstaged", sel, s, expect, |s| diff::raw_unstaged(&repo, path, s))?;
    if selects_everything(&fd, &map) {
        return discard_files(repo_path, &[path.to_string()]);
    }
    let Some(body) = build_hunks(&fd.hunks, &map, Direction::Reverse) else { return Ok(()) };
    let text = file_header(path, None, body);
    let saved = undo::save_files(&repo, &[path.to_string()])?;
    apply_patch(&repo, &text, ApplyLocation::WorkDir)?;
    undo::record_files(&repo, format!("Discard lines in {path}"), saved);
    Ok(())
}

/// Resolve a conflicted file by taking one side ("ours" or "theirs") and staging it.
pub fn resolve_conflict(repo_path: &str, path: &str, side: &str) -> Result<()> {
    let repo = open(repo_path)?;
    let mut index = repo.index()?;
    let conflict = index
        .conflicts()?
        .filter_map(|c| c.ok())
        .find(|c| {
            let p = c.our.as_ref().or(c.their.as_ref()).or(c.ancestor.as_ref());
            p.map(|e| String::from_utf8_lossy(&e.path) == path).unwrap_or(false)
        })
        .ok_or_else(|| Error::Msg(format!("{path} isn't conflicted.")))?;
    let entry = if side == "ours" { conflict.our } else { conflict.their };
    let full = super::in_workdir(repo.workdir().ok_or_else(|| Error::Msg("This repository has no working tree.".into()))?, path)?;
    match entry {
        // Checked out from that side, so line endings, the executable bit
        // and symlinks come out as git would write them. Staged first: with
        // a rename among the conflicts, libgit2 can't check out one of them.
        Some(mut e) => {
            const STAGE: u16 = 0x3000;
            e.flags &= !STAGE;
            index.conflict_remove(std::path::Path::new(path))?;
            index.add(&e)?;
            let mut co = super::forced(&repo);
            co.disable_pathspec_match(true).skip_unmerged(true).path(path);
            repo.checkout_index(Some(&mut index), Some(&mut co))?;
        }
        None => {
            // That side deleted the file.
            if full.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
                std::fs::remove_file(&full)?;
            }
            index.remove_path(std::path::Path::new(path))?;
        }
    }
    index.write()?;
    Ok(())
}
