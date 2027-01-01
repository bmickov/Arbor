//! Files that are stored otherwise than they look on disk: a program goes
//! over them (git-crypt encrypts them, nbstripout takes the output out of
//! notebooks), or they're in an encoding of their own. Git does that on the
//! way in and out; libgit2 doesn't, and would commit a secret as it is. So
//! those files are staged by git, and what libgit2 has checked out is
//! written again by git. (Git LFS, which needs more, has lfs.rs.)

use super::{open, Error, Result};
use git2::{AttrCheckFlags, AttrValue, ObjectType, Oid, Repository};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// Some attribute here gives files a filter or an encoding. Looked at on
/// every refresh, so not every folder is searched: see `lfs::used`.
pub fn used(repo: &Repository) -> bool {
    let Some(root) = repo.workdir() else { return false };
    let names = |p: &Path| std::fs::read_to_string(p).is_ok_and(|s| s.contains("filter=") || s.contains("working-tree-encoding="));
    // Your own attributes, for all repositories.
    let yours = repo.config().and_then(|c| c.get_path("core.attributesfile")).ok().or_else(|| {
        let config = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()).map(PathBuf::from);
        Some(config.or_else(|| Some(dirs::home_dir()?.join(".config")))?.join("git/attributes"))
    });
    if names(&root.join(".gitattributes")) || names(&repo.commondir().join("info/attributes")) || yours.is_some_and(|p| names(&p)) {
        return true;
    }
    let Ok(index) = repo.index() else { return false };
    index.iter().any(|e| e.path.ends_with(b"/.gitattributes") && super::in_workdir(root, &String::from_utf8_lossy(&e.path)).is_ok_and(|p| names(&p)))
}

/// Which files git has to handle.
pub struct Filters<'r> {
    repo: &'r Repository,
    /// The filters that are set up (other than Git LFS), and whether they do
    /// anything on the way out.
    known: HashMap<String, bool>,
}

impl<'r> Filters<'r> {
    /// None when the repository has no such files.
    pub fn of(repo: &'r Repository) -> Option<Self> {
        if !used(repo) {
            return None;
        }
        let mut known = HashMap::new();
        let config = repo.config().ok()?;
        let mut entries = config.entries(Some("^filter\\..*\\.(clean|smudge|process)$")).ok()?;
        while let Some(Ok(e)) = entries.next() {
            let (Ok(key), value) = (e.name(), e.value().unwrap_or("").trim()) else { continue };
            let Some((name, what)) = key.strip_prefix("filter.").and_then(|k| k.rsplit_once('.')) else { continue };
            if name != "lfs" && !value.is_empty() {
                *known.entry(name.to_string()).or_insert(false) |= what != "clean" && value != "cat";
            }
        }
        Some(Filters { repo, known })
    }

    /// What's done to this file, in words that follow its name, and whether
    /// it's written otherwise than it's stored. None for an ordinary file.
    fn on(&self, path: &str) -> Option<(String, bool)> {
        let text = |name: &str| match AttrValue::from_string(self.repo.get_attr(Path::new(path), name, AttrCheckFlags::default()).ok()?) {
            AttrValue::String(s) => Some(s.to_string()),
            _ => None,
        };
        // (One that isn't set up does nothing, in git either.)
        if let Some((name, out)) = text("filter").and_then(|f| self.known.get(&f).map(|out| (f, *out))) {
            return Some((format!("goes through the filter “{name}” when it's staged"), out));
        }
        let encoding = text("working-tree-encoding").filter(|e| !["utf-8", "utf8"].contains(&e.to_ascii_lowercase().as_str()))?;
        Some((format!("is in {encoding} here and stored as UTF-8"), true))
    }

    pub fn why(&self, path: &str) -> Option<String> {
        self.on(path).map(|(why, _)| why)
    }

    /// The files that are on disk as they're stored, though git would have
    /// written them otherwise: libgit2 put them there. And whether there are
    /// any files for git at all.
    fn as_stored(&self, root: &Path) -> Result<(Vec<String>, bool)> {
        let odb = self.repo.odb()?;
        let (mut out, mut any) = (vec![], false);
        for e in self.repo.index()?.iter() {
            let (plain, conflict) = (e.mode & 0o170000 == 0o100000, e.flags & 0x3000 != 0);
            let Ok(path) = std::str::from_utf8(&e.path) else { continue };
            let Some((_, written)) = self.on(path).filter(|_| plain && !conflict) else { continue };
            any = true;
            if !written {
                continue;
            }
            let file = super::in_workdir(root, path)?;
            let size = file.symlink_metadata().ok().filter(|m| m.is_file()).map(|m| m.len());
            if size.is_some() && size == odb.read_header(e.id).ok().map(|(n, _)| n as u64) && Oid::hash_file(ObjectType::Blob, &file).is_ok_and(|id| id == e.id) {
                out.push(path.to_string());
            }
        }
        Ok((out, any))
    }
}

/// Run git on these paths (taken as they are, not for patterns), over its
/// standard input.
pub(super) fn git_on(repo: &Repository, args: &[&str], paths: &[String]) -> Result<()> {
    let failed = |e: std::io::Error| Error::Msg(format!("Couldn't run git: {e}. Some files here go through Git's filters, which needs it."));
    let mut c = crate::platform::quiet_command("git");
    c.current_dir(repo.workdir().unwrap_or(repo.path())).env("GIT_TERMINAL_PROMPT", "0").arg("--literal-pathspecs").args(args);
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(failed)?;
    let mut list = child.stdin.take().expect("stdin is piped");
    let names = paths.join("\0");
    // (From a thread of its own: git may stop reading and say why first.)
    let feed = std::thread::spawn(move || drop(list.write_all(names.as_bytes())));
    let out = child.wait_with_output().map_err(failed)?;
    let _ = feed.join();
    if out.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
    super::err(if why.is_empty() { format!("git {} failed.", args[0]) } else { why })
}

/// Stage these files with `git add`, which sends them through their filters.
/// (Deleted ones too.)
pub fn add(repo: &Repository, paths: &[String]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    git_on(repo, &["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"], paths)
}

/// Stage what changed in tracked files, as `git add -u` does.
pub fn update_all(repo: &Repository, index: &mut git2::Index) -> Result<()> {
    if !used(repo) && !super::lfs::used(repo) && !super::absent::sparse(repo) {
        index.update_all(["*"].iter(), None)?;
        return Ok(index.write()?);
    }
    git_on(repo, &["add", "-u"], &[])?;
    Ok(index.read(true)?)
}

/// After anything that wrote files here: have git write those that libgit2
/// can't, and put real contents in place of Git LFS's pointers.
pub fn written(repo_path: &str) -> Result<()> {
    // Files git leaves as they're stored: once is enough to find that out.
    static SAME: std::sync::Mutex<Option<HashSet<(PathBuf, String, Oid)>>> = std::sync::Mutex::new(None);
    let lfs = super::lfs::checkout(repo_path);
    let repo = open(repo_path)?;
    let (Some(filters), Some(root)) = (Filters::of(&repo), repo.workdir()) else { return lfs };
    let id = |p: &String| repo.index().ok().and_then(|i| i.get_path(Path::new(p), 0)).map(|e| (root.to_path_buf(), p.clone(), e.id));
    let mut same = SAME.lock().unwrap_or_else(|e| e.into_inner());
    let same = same.get_or_insert_with(Default::default);
    let (mut files, any) = filters.as_stored(root)?;
    files.retain(|p| !id(p).is_some_and(|k| same.contains(&k)));
    // git leaves files alone that haven't changed since the index was
    // written. These contents are in there, so nothing is lost.
    let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1);
    files.retain(|p| std::fs::File::options().write(true).open(root.join(p)).is_ok_and(|f| f.set_modified(long_ago).is_ok()));
    if !files.is_empty() {
        git_on(&repo, &["checkout-index", "-f", "-u", "-z", "--stdin"], &files)?;
        same.extend(filters.as_stored(root)?.0.iter().filter_map(id));
    }
    // libgit2 takes the others for changed too, unless the index knows them.
    if any {
        let _ = git_on(&repo, &["update-index", "-q", "--refresh"], &[]);
    }
    lfs
}
