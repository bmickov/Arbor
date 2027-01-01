//! Git operations for Arbor, built on libgit2 (via the `git2` crate).
//!
//! Every public function takes the repository path, opens the repository,
//! does its work and returns plain serializable data. Keeping the backend
//! stateless means the UI never holds a stale handle and every command is
//! safe to run on a worker thread.

pub mod absent;
pub mod bisect;
pub mod blame;
pub mod branches;
pub mod commit;
pub mod conflict;
pub mod diff;
pub mod files;
pub mod filters;
pub mod gitflow;
pub mod hooks;
pub mod identity;
pub mod insight;
pub mod lfs;
pub mod library;
pub mod log;
pub mod merge;
pub mod net;
pub mod patch;
pub mod rebase;
pub mod remote;
pub mod renames;
pub mod repo;
pub mod review;
pub mod sign;
pub mod spread;
pub mod stack;
pub mod stash;
pub mod status;
pub mod tools;
pub mod tree;
pub mod unasked;
pub mod undo;
pub mod worktree;

use git2::{Oid, Repository, Signature};
use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}", git_message(.0))]
    Git(#[from] git2::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Msg(String),
    /// The remote asked for a username and password the app doesn't have.
    #[error("AUTH_REQUIRED:{0}")]
    AuthRequired(String),
}

/// Process-wide libgit2 settings. Call once, before any thread starts.
///
/// libgit2 only caches trees and commits up to 4 KB by default, so a folder
/// with a hundred files (a tree of a few KB) is unpacked again on every visit;
/// walking history re-reads the same big trees thousands of times. Caching
/// them makes history, file history, blame and search several times faster.
///
/// It also works out every object's hash again each time it reads one, which
/// takes longer than reading it. Git doesn't: damage is found by the checksum
/// in the compressed data (which libgit2 checks as well), by `git fsck`, and
/// when objects come in from a remote, which are hashed in any case.
pub fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        git2::opts::strict_hash_verification(false);
        let _ = git2::opts::set_cache_object_limit(git2::ObjectType::Tree, 4 << 20);
        let _ = git2::opts::set_cache_object_limit(git2::ObjectType::Commit, 64 << 10);
    });
}

/// No commit yet: HEAD names a branch that doesn't exist. (libgit2's own
/// `is_empty` only recognises this when the branch is called master.)
pub fn unborn(repo: &Repository) -> bool {
    matches!(repo.head(), Err(e) if e.code() == git2::ErrorCode::UnbornBranch || e.code() == git2::ErrorCode::NotFound)
}

/// A libgit2 error as people should read it: plain words for the common
/// cases, otherwise its message without the "; class=…; code=…" that its
/// Display adds, starting with a capital letter.
pub fn git_message(e: &git2::Error) -> String {
    use git2::ErrorCode as C;
    let m = e.message().trim();
    match e.code() {
        C::UnbornBranch => return "This repository has no commits yet. Make the first commit, then try again.".into(),
        C::Unmerged => return "Some files still have conflicts. Resolve them (or abort the merge) first.".into(),
        C::Locked => {
            return "Another Git program is working in this repository (a .git/…lock file exists). Try again in a moment; if no Git program is running, delete the lock file.".into()
        }
        // "repository path '/srv/x' is not owned by current user"
        C::Owner => {
            let dir = m.split('\'').nth(1).unwrap_or("").trim_end_matches('/');
            return format!("This repository belongs to another user, so git doesn't trust what's in it. If you do, run this in a terminal and try again:\n\ngit config --global --add safe.directory '{dir}'");
        }
        _ => {}
    }
    if m.to_lowercase().contains("unsupported mandatory extension: 'sdir'") {
        return "This repository keeps a sparse index, which Arbor can't read. To have git write an ordinary one, run this in a terminal and try again:\n\ngit sparse-checkout reapply --no-sparse-index".into();
    }
    if m.to_lowercase().contains("unsupported mandatory extension: 'link'") {
        return "This repository's index is split over several files, which Arbor can't read. To have git write it as one, run this in a terminal and try again:\n\ngit update-index --no-split-index".into();
    }
    if e.class() == git2::ErrorClass::Odb && e.code() == C::NotFound {
        return format!("Something this needs is missing from the repository. In a partial clone it may only not have been downloaded yet.\n\n{m}");
    }
    // "revspec 'nope' not found" → "Couldn't find 'nope'."
    if let Some(rest) = m.strip_prefix("revspec '") {
        if let Some(what) = rest.strip_suffix("' not found") {
            return format!("Couldn't find '{what}'. It may have been deleted or renamed; refresh and try again.");
        }
    }
    if m.contains("cannot create a tree from a not fully merged index") {
        return "Some files still have conflicts. Resolve them (or abort the merge) first.".into();
    }
    let mut c = m.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => format!("Git error ({:?})", e.code()),
    }
}

impl Serialize for Error {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Msg(msg.into()))
}

pub fn open(path: &str) -> Result<Repository> {
    Ok(Repository::open(path)?)
}

/// Open a repository to read commits with: its diffs look up attributes
/// (binary files, diff drivers), which makes libgit2 load the whole index
/// (several milliseconds in a big project, on every call) just for any
/// `.gitattributes` in it. Here it gets an empty one instead; the
/// `.gitattributes` files in the working tree still apply, as with git.
/// Only for reading: nothing done with it may write the index.
pub fn open_for_reading(path: &str) -> Result<Repository> {
    let repo = Repository::open(path)?;
    if !repo.is_bare() {
        repo.set_index(&mut git2::Index::new()?)?;
    }
    Ok(repo)
}

/// How many commits `a` has that `b` doesn't, and the other way round.
/// The answer never changes for two commits, and working it out can mean
/// reading a lot of history: 20 ms in git's own repository, for a branch 77
/// commits behind, on every refresh of the status and the repository list.
/// So it's remembered (commit ids name their whole history, so this holds
/// in any repository).
pub fn ahead_behind(repo: &Repository, a: Oid, b: Oid) -> std::result::Result<(usize, usize), git2::Error> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    type Memo = HashMap<(Oid, Oid), (usize, usize)>;
    static MEMO: Mutex<Option<Memo>> = Mutex::new(None);
    if a == b {
        return Ok((0, 0));
    }
    let known = MEMO.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&(a, b)).copied());
    if let Some(v) = known {
        return Ok(v);
    }
    let v = repo.graph_ahead_behind(a, b)?;
    let mut memo = MEMO.lock().unwrap_or_else(|e| e.into_inner());
    let m = memo.get_or_insert_with(HashMap::new);
    if m.len() >= 4096 {
        m.clear();
    }
    m.insert((a, b), v);
    Ok(v)
}

pub fn oid(s: &str) -> Result<Oid> {
    Oid::from_str(s).map_err(|_| Error::Msg(format!("'{s}' is not a valid commit id")))
}

/// The signature used for new commits, from git config (user.name/user.email).
pub fn signature(repo: &Repository) -> Result<Signature<'static>> {
    repo.signature().map_err(|_| {
        Error::Msg(
            "Set your name and email first: git config --global user.name \"Your Name\" \
             and git config --global user.email you@example.com"
                .into(),
        )
    })
}

/// True when the working tree and index match HEAD (untracked files count as changes).
pub fn is_clean(repo: &Repository) -> Result<bool> {
    let mut opts = git2::StatusOptions::new();
    opts.include_untracked(true).include_ignored(false);
    Ok(absent::changed(repo, &mut opts)?.is_empty())
}

/// True when tracked files have no staged or unstaged changes. Untracked files are ignored.
pub fn tracked_clean(repo: &Repository) -> Result<bool> {
    let mut opts = git2::StatusOptions::new();
    opts.include_untracked(false).include_ignored(false);
    Ok(absent::changed(repo, &mut opts)?.is_empty())
}

pub fn require_tracked_clean(repo: &Repository, what: &str) -> Result<()> {
    if !tracked_clean(repo)? {
        return err(format!(
            "Commit or stash your changes before you {what}."
        ));
    }
    Ok(())
}

pub fn head_oid(repo: &Repository) -> Option<Oid> {
    repo.head().ok().and_then(|h| h.target())
}

/// Name of the branch HEAD points at ("main"), or None when detached.
pub fn head_branch(repo: &Repository) -> Option<String> {
    if repo.head_detached().unwrap_or(false) {
        return None;
    }
    match repo.head() {
        Ok(h) => h.shorthand().ok().map(|s| s.to_string()),
        // Unborn branch: read the symbolic target of HEAD.
        Err(_) => repo
            .find_reference("HEAD")
            .ok()
            .and_then(|r| r.symbolic_target().ok().flatten().map(|s| s.trim_start_matches("refs/heads/").to_string())),
    }
}

pub fn short(oid: Oid) -> String {
    oid.to_string()[..7].to_string()
}

pub fn first_line(msg: &str) -> String {
    msg.lines().next().unwrap_or("").to_string()
}

/// Hard-reset HEAD (and its branch) to `target`, updating index and working
/// tree. What was under way (a merge, a squash) ends with it, as in git.
pub fn hard_reset_to(repo: &Repository, target: Oid) -> Result<()> {
    let obj = repo.find_object(target, None)?;
    if absent::reset(repo, target)? {
        repo.reset(&obj, git2::ResetType::Soft, None)?;
        repo.cleanup_state()?;
    } else {
        repo.reset(&obj, git2::ResetType::Hard, Some(&mut forced(repo)))?;
    }
    let _ = std::fs::remove_file(repo.path().join("SQUASH_MSG"));
    Ok(())
}

/// A checkout that replaces what's there. Where a link has taken the place
/// of a file, libgit2 would write the file's contents through it, into
/// whatever it leads to (outside the repository, too): the link goes first,
/// as with git. Every forced checkout starts from this.
pub fn forced<'a>(repo: &Repository) -> git2::build::CheckoutBuilder<'a> {
    let root = repo.workdir().map(std::path::Path::to_path_buf);
    let mut co = git2::build::CheckoutBuilder::new();
    co.force().notify_on(git2::CheckoutNotificationType::UPDATED).notify(move |_, path, _, target, there| {
        let link = |f: &git2::DiffFile| f.mode() == git2::FileMode::Link;
        if let (Some(root), Some(p), true) = (&root, path, there.is_some_and(|f| link(&f)) && !target.is_some_and(|f| link(&f))) {
            if let Ok(full) = in_workdir(root, &p.to_string_lossy()) {
                let _ = std::fs::remove_file(full);
            }
        }
        true
    });
    co
}

/// A path the way git writes it, with forward slashes. (Elsewhere than on
/// Windows a backslash is a character like any other.)
pub fn slashes(p: &std::path::Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) { s.replace('\\', "/") } else { s.into_owned() }
}

/// Remove the folders that taking away the file `full` left empty.
pub fn remove_empty_folders(root: &std::path::Path, full: &std::path::Path) {
    let mut dir = full.parent();
    while let Some(d) = dir {
        if d == root || !d.starts_with(root) || std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

/// The file at `path` in a tree; None when there's nothing, or a folder.
pub fn file_in<'t>(tree: &'t git2::Tree, path: &std::path::Path) -> Option<git2::TreeEntry<'t>> {
    tree.get_path(path).ok().filter(|e| e.kind() != Some(git2::ObjectType::Tree))
}

/// An index entry for a file in a tree, as `git read-tree` writes it: with no
/// file times, so the next status looks at the file itself.
pub fn index_entry(path: &std::path::Path, e: &git2::TreeEntry) -> git2::IndexEntry {
    git2::IndexEntry {
        ctime: git2::IndexTime::new(0, 0),
        mtime: git2::IndexTime::new(0, 0),
        dev: 0,
        ino: 0,
        mode: e.filemode() as u32,
        uid: 0,
        gid: 0,
        file_size: 0,
        id: e.id(),
        flags: 0,
        flags_extended: 0,
        path: slashes(path).into_bytes(),
    }
}

/// Put `commit`'s files in the working tree and the index, leaving local
/// changes alone. Refuses, changing nothing, when some are in the way, and
/// says which files: "2 conflicts prevent checkout" doesn't help anyone.
pub fn checkout_safe(repo: &Repository, commit: &git2::Commit) -> Result<()> {
    if let Some(done) = absent::checkout(repo, commit) {
        return done;
    }
    let mut blocked: Vec<String> = vec![];
    let result = {
        let mut co = git2::build::CheckoutBuilder::new();
        co.safe().notify_on(git2::CheckoutNotificationType::CONFLICT).notify(|_, path, _, _, _| {
            if let Some(p) = path {
                blocked.push(p.to_string_lossy().into_owned());
            }
            true
        });
        repo.checkout_tree(commit.as_object(), Some(&mut co))
    };
    match result {
        Err(e) if e.code() == git2::ErrorCode::Conflict && !blocked.is_empty() => Err(in_the_way(repo, blocked)),
        other => Ok(other?),
    }
}

/// The error for local files a checkout, merge or pull would overwrite.
pub fn in_the_way(repo: &Repository, mut paths: Vec<String>) -> Error {
    paths.sort();
    paths.dedup();
    let untracked = |p: &String| repo.status_file(std::path::Path::new(p)).is_ok_and(|s| s.is_wt_new());
    let all_new = paths.iter().all(untracked);
    let list = paths.iter().take(8).map(|p| format!("\u{2022} {p}")).collect::<Vec<_>>().join("\n");
    let more = if paths.len() > 8 { format!("\nand {} more", paths.len() - 8) } else { String::new() };
    let (what, how) = match (paths.len(), all_new) {
        (1, true) => ("A file that isn't in Git yet would be overwritten:", "Move or commit it first."),
        (_, true) => ("Files that aren't in Git yet would be overwritten:", "Move or commit them first."),
        (1, false) => ("Your changes to a file would be overwritten:", "Commit or stash them first."),
        (_, false) => ("Your changes to some files would be overwritten:", "Commit or stash them first."),
    };
    Error::Msg(format!("{what}\n{list}{more}\n\n{how}"))
}

/// Refuse when files that aren't in Git yet would be overwritten: those of
/// `to` that are new or different compared with `from`.
pub fn make_way(repo: &Repository, from: Option<&git2::Tree>, to: &git2::Tree) -> Result<()> {
    let (Some(root), index) = (repo.workdir(), repo.index()?) else { return Ok(()) };
    let diff = repo.diff_tree_to_tree(from, Some(to), None)?;
    let mut blocked = vec![];
    for d in diff.deltas().filter(|d| d.status() != git2::Delta::Deleted) {
        let Some(path) = d.new_file().path() else { continue };
        let there = index.get_path(path, 0).is_none() && root.join(path).symlink_metadata().is_ok();
        if there && repo.status_file(path).is_ok_and(|s| s.is_wt_new()) {
            blocked.push(slashes(path));
        }
    }
    if blocked.is_empty() { Ok(()) } else { Err(in_the_way(repo, blocked)) }
}

/// Move HEAD (and its branch) to `new`, updating index and working tree
/// with a safe checkout that refuses to overwrite local changes.
pub fn advance_head(repo: &Repository, new: Oid, reflog: &str) -> Result<()> {
    let commit = repo.find_commit(new)?;
    checkout_safe(repo, &commit)?;
    if repo.head_detached().unwrap_or(false) {
        repo.set_head_detached(new)?;
    } else {
        let head = repo.find_reference("HEAD")?;
        let target = head
            .symbolic_target()?
            .ok_or_else(|| Error::Msg("HEAD isn't on a branch.".into()))?
            .to_string();
        repo.reference(&target, new, true, reflog)?;
    }
    Ok(())
}

/// A commit's first line ("" when it can't be decoded).
pub fn summary(c: &git2::Commit) -> String {
    c.summary().ok().flatten().unwrap_or("").to_string()
}

/// Write a file beside the old one and move it over it, so a crash halfway
/// can't leave half a file.
pub fn write_whole(file: &std::path::Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let dir = file.parent().unwrap_or(std::path::Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.persist(file).map_err(|e| e.error)?;
    Ok(())
}

/// Where Arbor keeps its settings (`~/.config/arbor`). `ARBOR_CONFIG_DIR`
/// overrides it, which the tests use to stay out of the real config.
pub fn config_dir() -> Option<std::path::PathBuf> {
    if let Some(d) = std::env::var_os("ARBOR_CONFIG_DIR") {
        return Some(d.into());
    }
    dirs::config_dir().map(|d| d.join("arbor"))
}

/// A file named the way git names it (relative, forward slashes) as a path
/// inside the working tree `root`. Refuses names that could reach outside it
/// or into the repository's own folder: absolute paths, `.` and `..`, `.git`,
/// and paths through a folder that's a symlink. Paths come from git itself,
/// but also from the undo journal on disk and from the UI, so whatever goes
/// wrong upstream, deleting or writing a file never lands anywhere else.
pub fn in_workdir(root: &std::path::Path, rel: &str) -> Result<std::path::PathBuf> {
    use std::path::Component;
    let bad = || Error::Msg(format!("'{rel}' isn't a file in this repository's working tree."));
    let comps: Vec<Component> = std::path::Path::new(rel).components().collect();
    if comps.is_empty() {
        return Err(bad());
    }
    let mut full = root.to_path_buf();
    for (i, c) in comps.iter().enumerate() {
        let Component::Normal(name) = c else { return Err(bad()) };
        if name.to_string_lossy().eq_ignore_ascii_case(".git") {
            return Err(bad());
        }
        full.push(name);
        if i + 1 < comps.len() && full.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(bad());
        }
    }
    Ok(full)
}
