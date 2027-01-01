//! Repositories with some files absent on purpose: a sparse checkout leaves
//! folders out of the working tree, and a partial clone downloads files when
//! they're needed. libgit2 knows neither: it takes the first for deleted, and
//! can't find the second. So here those files aren't changes, and git does
//! what writes the working tree: it knows what to leave out and where to get
//! the rest.

use super::{Error, Result};
use git2::{Oid, Repository, Status};
use std::collections::HashSet;

/// In an index entry's extended flags: not in the working tree, on purpose;
/// and added with `git add -N`, without its contents.
const SKIP_WORKTREE: u16 = 1 << 14;
const INTENT_TO_ADD: u16 = 1 << 13;

/// This is a sparse checkout.
pub fn sparse(repo: &Repository) -> bool {
    repo.config().and_then(|c| c.get_bool("core.sparsecheckout")).unwrap_or(false)
}

/// Whether git has to write the working tree here.
fn by_git(repo: &Repository) -> bool {
    sparse(repo) || super::unasked::partial(repo)
}

/// The tracked files a sparse checkout leaves out (none in other repositories).
pub struct LeftOut(HashSet<Vec<u8>>);

impl LeftOut {
    pub fn of(repo: &Repository) -> Self {
        let index = repo.index().ok().filter(|_| sparse(repo));
        LeftOut(index.iter().flat_map(|i| i.iter()).filter(|e| e.flags_extended & SKIP_WORKTREE != 0).map(|e| e.path).collect())
    }

    /// An entry's status, without "deleted" where that's only left out.
    pub fn status(&self, e: &git2::StatusEntry) -> Status {
        let s = e.status();
        if s.contains(Status::WT_DELETED) && self.0.contains(e.path_bytes()) { s - Status::WT_DELETED } else { s }
    }
}

/// The paths of what really changed, among the files `opts` asks for.
pub fn changed(repo: &Repository, opts: &mut git2::StatusOptions) -> Result<Vec<Vec<u8>>> {
    let left = LeftOut::of(repo);
    let found = repo.statuses(Some(opts))?;
    let paths = found.iter().filter(|e| !left.status(e).is_empty()).map(|e| e.path_bytes().to_vec()).collect();
    Ok(paths)
}

/// A file that `git add -N` only announced: it's not in the next commit.
pub fn announced(e: &git2::IndexEntry) -> bool {
    e.flags_extended & INTENT_TO_ADD != 0
}

/// What the index has for a path, as the next commit would.
pub fn staged(index: &git2::Index, path: &str) -> Option<git2::IndexEntry> {
    index.get_path(std::path::Path::new(path), 0).filter(|e| !announced(e))
}

/// The tree the next commit gets.
pub fn tree_of(repo: &Repository, index: &mut git2::Index) -> Result<Oid> {
    if !index.iter().any(|e| announced(&e)) {
        return Ok(index.write_tree()?);
    }
    let mut without = git2::Index::new()?;
    for e in index.iter().filter(|e| !announced(e)) {
        without.add(&e)?;
    }
    Ok(without.write_tree_to(repo)?)
}

fn git(repo: &Repository, args: &[&str]) -> Result<()> {
    super::filters::git_on(repo, args, &[])?;
    Ok(repo.index()?.read(true)?)
}

/// Write `commit`'s files as `checkout_safe` does, where git has to do it.
/// None where it doesn't.
pub fn checkout(repo: &Repository, commit: &git2::Commit) -> Option<Result<()>> {
    by_git(repo).then(|| {
        let to = commit.tree()?;
        let head = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
        // Changes that are in the way, said as elsewhere.
        let differ: HashSet<Vec<u8>> = {
            let mut all = HashSet::new();
            super::diff::walk_changed(repo, head.as_ref(), Some(&to), b"", &mut |p, _, _| all.insert(p.to_vec()) || true)?;
            all
        };
        let mut o = git2::StatusOptions::new();
        o.include_untracked(true).recurse_untracked_dirs(true).include_ignored(false);
        let blocked: Vec<String> = changed(repo, &mut o)?.iter().filter(|p| differ.contains(*p)).map(|p| String::from_utf8_lossy(p).into_owned()).collect();
        if !blocked.is_empty() {
            return Err(super::in_the_way(repo, blocked));
        }
        let (old, new) = (head.map(|h| h.id().to_string()), to.id().to_string());
        git(repo, &["read-tree", "-m", "-u"].into_iter().chain(old.as_deref()).chain([new.as_str()]).collect::<Vec<_>>())
    })
}

/// Make the index and the working tree those of `target`, whatever they are
/// now. False where libgit2 can do it.
pub fn reset(repo: &Repository, target: Oid) -> Result<bool> {
    if !by_git(repo) {
        return Ok(false);
    }
    git(repo, &["read-tree", "--reset", "-u", &target.to_string()])?;
    Ok(true)
}

/// Merge `source` into what's checked out, as far as making the commit, like
/// libgit2's merge. False where that can do it.
pub fn merge(repo: &Repository, source: &str) -> Result<bool> {
    if !by_git(repo) {
        return Ok(false);
    }
    match git(repo, &["merge", "--no-commit", "--no-ff", "--no-stat", "-q", source]) {
        // It stopped on conflicts: those are in the index.
        Err(_) if repo.state() == git2::RepositoryState::Merge => repo.index()?.read(true)?,
        other => other?,
    }
    Ok(true)
}

/// For `with_downloads`: what a commit changes.
pub fn commit(id: &str) -> [&str; 9] {
    ["show", "--format=", "--stat", "-M", "-m", "--first-parent", "--no-textconv", "--no-ext-diff", id]
}

/// Do something that reads files. Where a partial clone doesn't have them
/// yet, `git` with these arguments reads the same ones, which downloads them.
pub fn with_downloads<T>(repo_path: &str, args: &[&str], read: impl Fn() -> Result<T>) -> Result<T> {
    let first = read();
    let missing = matches!(&first, Err(Error::Git(e)) if e.code() == git2::ErrorCode::NotFound && e.class() == git2::ErrorClass::Odb);
    if !missing {
        return first;
    }
    let repo = super::open(repo_path)?;
    if !super::unasked::partial(&repo) {
        return first;
    }
    let git = super::unasked::command(&repo).map(|mut c| c.args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).output());
    match git {
        Some(Ok(o)) if o.status.success() => read(),
        Some(Ok(o)) => super::err(format!("This is a partial clone, and the files this needs couldn't be downloaded:\n{}", String::from_utf8_lossy(&o.stderr).trim())),
        _ => super::err("This is a partial clone, and the files this needs haven't been downloaded. Fetch them in a terminal with git, then try again."),
    }
}
