//! Diffs for the working copy, the index and commits.

use super::renames::{self, Side};
use super::{oid, open, Result};
use git2::{Delta, Diff, DiffFindOptions, DiffOptions, Patch, Repository};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Diffs whose text is bigger than this are summarized instead of rendered.
/// It only guards against running the UI out of memory: a million lines of
/// typical code is around 40 MB.
const MAX_TEXT_BYTES: usize = 256 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    /// ' ' context, '+' added, '-' removed
    pub origin: char,
    pub content: String,
    /// False when the line has no trailing newline (end of file).
    pub nl: bool,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    /// The line ended in "\r" (CRLF), which `content` leaves out.
    #[serde(skip, default)]
    pub cr: bool,
    /// The exact bytes, for a line that isn't valid UTF-8 (where `content`
    /// has replacement characters), so patches built from it stay exact.
    #[serde(skip, default)]
    pub raw: Option<Vec<u8>>,
}

impl Line {
    /// The line as it is in the file, without its "\n".
    pub fn bytes(&self) -> Vec<u8> {
        let mut b = self.raw.clone().unwrap_or_else(|| self.content.as_bytes().to_vec());
        if self.cr {
            b.push(b'\r');
        }
        b
    }
}

#[derive(Clone, Debug)]
pub struct Hunk {
    pub header: String,
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<Line>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub status: &'static str,
    pub binary: bool,
    pub too_large: bool,
    /// Bigger than the caller's `max_lines`: lines left out until asked for.
    pub held_back: bool,
    pub additions: usize,
    pub deletions: usize,
    pub old_mode: u32,
    pub new_mode: u32,
    /// Changes whenever the lines below do: staging picked lines checks it,
    /// so they're the lines that were on screen (see patch::check_stamp).
    pub stamp: String,
    pub hunks: Vec<Hunk>,
}

/// A short hash of a diff's lines and where they are.
fn stamp(hunks: &[Hunk]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    for k in hunks {
        (k.old_start, k.old_lines, k.new_start, k.new_lines).hash(&mut h);
        for l in &k.lines {
            (l.origin, l.nl, l.cr).hash(&mut h);
            match &l.raw {
                Some(raw) => raw.hash(&mut h),
                None => l.content.hash(&mut h),
            }
        }
    }
    format!("{:016x}", h.finish())
}

/// Hunks go to the UI in a compact, column-wise form, because a diff can run
/// to millions of lines and one JSON object per line is several times larger
/// and slower to parse:
/// - `origins`: one character per line (' ', '+' or '-')
/// - `text`: the line contents joined with '\n'
/// - `noNl`: indexes of lines without a trailing newline
///
/// Line numbers aren't sent; the UI counts them up from `oldStart`/`newStart`.
impl Serialize for Hunk {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut origins = String::with_capacity(self.lines.len());
        let mut text = String::with_capacity(self.lines.iter().map(|l| l.content.len() + 1).sum());
        let mut no_nl = vec![];
        for (i, l) in self.lines.iter().enumerate() {
            origins.push(l.origin);
            if i > 0 {
                text.push('\n');
            }
            text.push_str(&l.content);
            if !l.nl {
                no_nl.push(i);
            }
        }
        let mut st = ser.serialize_struct("Hunk", 8)?;
        st.serialize_field("header", &self.header)?;
        st.serialize_field("oldStart", &self.old_start)?;
        st.serialize_field("oldLines", &self.old_lines)?;
        st.serialize_field("newStart", &self.new_start)?;
        st.serialize_field("newLines", &self.new_lines)?;
        st.serialize_field("origins", &origins)?;
        st.serialize_field("text", &text)?;
        st.serialize_field("noNl", &no_nl)?;
        st.end()
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Default)]
#[serde(rename_all = "camelCase")]
pub struct DiffSettings {
    pub context: Option<u32>,
    pub ignore_whitespace: Option<bool>,
    /// Leave the lines out (`held_back`) when more lines than this changed.
    /// None or 0 always includes them.
    pub max_lines: Option<usize>,
}

fn status_name(d: Delta) -> &'static str {
    match d {
        Delta::Added => "added",
        Delta::Deleted => "deleted",
        Delta::Renamed => "renamed",
        Delta::Copied => "copied",
        Delta::Typechange => "typechange",
        Delta::Untracked => "untracked",
        Delta::Conflicted => "conflicted",
        _ => "modified",
    }
}

pub fn options(s: DiffSettings) -> DiffOptions {
    let mut o = DiffOptions::new();
    o.context_lines(s.context.unwrap_or(3)).indent_heuristic(true);
    if s.ignore_whitespace.unwrap_or(false) {
        o.ignore_whitespace_change(true);
    }
    o
}

fn find_renames(diff: &mut Diff) -> Result<()> {
    let mut f = DiffFindOptions::new();
    f.renames(true).copies(false);
    diff.find_similar(Some(&mut f))?;
    Ok(())
}

/// Convert delta `idx` of `diff` into a FileDiff. With `with_lines` false only
/// the summary (paths, status, counts) is filled in; the same happens, with
/// `held_back` set, when more than `max_lines` lines changed.
pub fn file_diff(diff: &Diff, idx: usize, with_lines: bool, max_lines: Option<usize>) -> Result<FileDiff> {
    let delta = diff.get_delta(idx).expect("delta index in range");
    describe(&delta, Patch::from_diff(diff, idx)?, with_lines, max_lines)
}

fn described(path: String, old_path: Option<String>, status: &'static str, modes: (u32, u32)) -> FileDiff {
    FileDiff {
        old_path: old_path.filter(|o| *o != path),
        path,
        status,
        binary: false,
        too_large: false,
        held_back: false,
        additions: 0,
        deletions: 0,
        old_mode: modes.0,
        new_mode: modes.1,
        stamp: String::new(),
        hunks: vec![],
    }
}

/// A delta's path: the new one, or a deleted file's old one.
fn path_of(d: &git2::DiffDelta) -> String {
    d.new_file().path().or(d.old_file().path()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

fn describe(delta: &git2::DiffDelta, patch: Option<Patch>, with_lines: bool, max_lines: Option<usize>) -> Result<FileDiff> {
    let old_path = delta.old_file().path().map(|p| p.to_string_lossy().to_string());
    let fd = described(path_of(delta), old_path, status_name(delta.status()), (delta.old_file().mode().into(), delta.new_file().mode().into()));
    fill(fd, patch, with_lines, max_lines)
}

/// Add a patch's line counts and (`with_lines`) its lines.
fn fill(mut fd: FileDiff, patch: Option<Patch>, with_lines: bool, max_lines: Option<usize>) -> Result<FileDiff> {
    let Some(patch) = patch else {
        fd.binary = true;
        return Ok(fd);
    };
    if patch.delta().flags().is_binary() {
        fd.binary = true;
        return Ok(fd);
    }
    let (_, adds, dels) = patch.line_stats()?;
    fd.additions = adds;
    fd.deletions = dels;
    if !with_lines {
        return Ok(fd);
    }
    if max_lines.is_some_and(|m| m > 0 && adds + dels > m) {
        fd.held_back = true;
        return Ok(fd);
    }
    if patch.size(true, false, false) > MAX_TEXT_BYTES {
        fd.too_large = true;
        return Ok(fd);
    }
    for h in 0..patch.num_hunks() {
        let (hunk, n) = patch.hunk(h)?;
        let mut lines: Vec<Line> = Vec::with_capacity(n);
        for l in 0..n {
            let line = patch.line_in_hunk(h, l)?;
            let origin = line.origin();
            match origin {
                ' ' | '+' | '-' => {
                    let mut bytes = line.content();
                    let nl = bytes.last() == Some(&b'\n');
                    if nl {
                        bytes = &bytes[..bytes.len() - 1];
                    }
                    let cr = bytes.last() == Some(&b'\r');
                    if cr {
                        bytes = &bytes[..bytes.len() - 1];
                    }
                    let (content, raw) = match std::str::from_utf8(bytes) {
                        Ok(t) => (t.to_string(), None),
                        Err(_) => (String::from_utf8_lossy(bytes).into_owned(), Some(bytes.to_vec())),
                    };
                    lines.push(Line { origin, content, nl, old_no: line.old_lineno(), new_no: line.new_lineno(), cr, raw });
                }
                // "\ No newline at end of file" markers: already captured by `nl`.
                _ => {}
            }
        }
        fd.hunks.push(Hunk {
            header: String::from_utf8_lossy(hunk.header()).trim_end().to_string(),
            old_start: hunk.old_start(),
            old_lines: hunk.old_lines(),
            new_start: hunk.new_start(),
            new_lines: hunk.new_lines(),
            lines,
        });
    }
    fd.stamp = stamp(&fd.hunks);
    Ok(fd)
}

fn pick(diff: &Diff, path: &str, max_lines: Option<usize>) -> Result<Option<FileDiff>> {
    for i in 0..diff.deltas().len() {
        let d = diff.get_delta(i).unwrap();
        let np = d.new_file().path().map(|p| p.to_string_lossy().to_string());
        let op = d.old_file().path().map(|p| p.to_string_lossy().to_string());
        if np.as_deref() == Some(path) || (np.is_none() && op.as_deref() == Some(path)) {
            return Ok(Some(file_diff(diff, i, true, max_lines)?));
        }
    }
    Ok(None)
}

/// Raw index→workdir diff for one path (untracked files included).
pub fn raw_unstaged<'a>(repo: &'a Repository, path: &str, s: DiffSettings) -> Result<Diff<'a>> {
    let mut o = options(s);
    o.include_untracked(true)
        .recurse_untracked_dirs(true)
        .show_untracked_content(true)
        .disable_pathspec_match(true)
        .pathspec(path);
    Ok(repo.diff_index_to_workdir(None, Some(&mut o))?)
}

/// Raw HEAD→index diff for one path (and its rename source, when given).
pub fn raw_staged<'a>(repo: &'a Repository, path: &str, old_path: Option<&str>, s: DiffSettings) -> Result<Diff<'a>> {
    let mut o = options(s);
    o.disable_pathspec_match(true).pathspec(path);
    if let Some(op) = old_path {
        o.pathspec(op);
    }
    let head_tree = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
    let mut d = repo.diff_tree_to_index(head_tree.as_ref(), None, Some(&mut o))?;
    if old_path.is_some() {
        find_renames(&mut d)?;
    }
    Ok(d)
}

pub fn unstaged_file(repo_path: &str, path: &str, s: DiffSettings) -> Result<Option<FileDiff>> {
    let repo = open(repo_path)?;
    let d = raw_unstaged(&repo, path, s)?;
    pick(&d, path, s.max_lines)
}

pub fn staged_file(repo_path: &str, path: &str, old_path: Option<&str>, s: DiffSettings) -> Result<Option<FileDiff>> {
    let repo = open(repo_path)?;
    let d = raw_staged(&repo, path, old_path, s)?;
    pick(&d, path, s.max_lines)
}

/// What differs between two trees, with renames found.
pub(crate) struct Changes<'r> {
    repo: &'r Repository,
    settings: DiffSettings,
    trees: (Option<git2::Oid>, git2::Oid),
    diffs: Vec<Diff<'r>>,
    /// Renames that are still a deleted and a new file in `diffs`.
    moved: Vec<(Side, Side)>,
}

impl<'r> Changes<'r> {
    /// `paths` limits it to those files, which is much faster in a big
    /// tree; empty means every file.
    pub fn between(repo: &'r Repository, old: Option<&git2::Tree>, new: &git2::Tree, settings: DiffSettings, paths: &[&str]) -> Result<Self> {
        let some = |paths: &[&str]| {
            let mut o = options(settings);
            o.disable_pathspec_match(true);
            for p in paths {
                o.pathspec(p);
            }
            Ok(repo.diff_tree_to_tree(old, Some(new), Some(&mut o))?)
        };
        let mut all = if paths.is_empty() { diff_trees(repo, old, new, &mut options(settings))? } else { some(paths)? };
        let (gone, added) = renames::sides(&all);
        let moved = if gone.len() * added.len() <= renames::FEW {
            find_renames(&mut all)?;
            vec![]
        } else {
            renames::pairs(gone, added, some)?
        };
        Ok(Changes { repo, settings, trees: (old.map(|t| t.id()), new.id()), diffs: vec![all], moved })
    }

    /// A commit's changes against its first parent (or nothing, for a first
    /// commit). A stash also gets its untracked files, from its third parent.
    pub fn of_commit(repo: &'r Repository, c: &git2::Commit, settings: DiffSettings, paths: &[&str]) -> Result<Self> {
        let parent = if c.parent_count() > 0 { Some(c.parent(0)?.tree()?) } else { None };
        let mut all = Self::between(repo, parent.as_ref(), &c.tree()?, settings, paths)?;
        let is_stash = c.parent_count() == 3
            && c.message().map(|m| m.starts_with("WIP on") || m.starts_with("On ")).unwrap_or(false);
        if is_stash {
            let mut o = options(settings);
            if !paths.is_empty() {
                o.disable_pathspec_match(true);
                for p in paths {
                    o.pathspec(p);
                }
            }
            all.diffs.push(repo.diff_tree_to_tree(None, Some(&c.parent(2)?.tree()?), Some(&mut o))?);
        }
        Ok(all)
    }

    /// Every file, without its lines, each path once.
    pub fn files(&self) -> Result<Vec<FileDiff>> {
        let was: HashSet<&str> = self.moved.iter().map(|(g, _)| g.path.as_str()).collect();
        let mut seen: HashSet<String> = self.moved.iter().map(|(_, n)| n.path.clone()).collect();
        let mut list = vec![];
        for d in &self.diffs {
            for i in 0..d.deltas().len() {
                let delta = d.get_delta(i).expect("delta index in range");
                let (path, status) = (path_of(&delta), delta.status());
                if (status == Delta::Deleted && was.contains(path.as_str())) || !seen.insert(path) {
                    continue;
                }
                list.push((d, i));
            }
        }
        let mut out = if list.len() + self.moved.len() > MANY_FILES && self.diffs.len() == 1 {
            self.many(&list)?
        } else {
            let mut out = list.into_iter().map(|(d, i)| file_diff(d, i, false, None)).collect::<Result<Vec<_>>>()?;
            for (g, n) in &self.moved {
                out.push(renamed(self.repo, g, n, self.settings, false, None)?);
            }
            out
        };
        if !self.moved.is_empty() {
            out.sort_by(|a, b| a.path.cmp(&b.path));
        }
        Ok(out)
    }

    /// The same for a lot of files, on several threads: counting the lines
    /// of thousands takes a while.
    fn many(&self, list: &[(&Diff, usize)]) -> Result<Vec<FileDiff>> {
        enum One {
            At(String),
            Renamed(Side, Side),
        }
        let side = |f: git2::DiffFile, path: String| Side { path, id: f.id(), mode: f.mode().into() };
        let old_path = |d: &git2::DiffDelta| d.old_file().path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let one = |(d, i): &(&Diff, usize)| {
            let d = d.get_delta(*i).expect("delta index in range");
            match d.status() {
                Delta::Renamed => One::Renamed(side(d.old_file(), old_path(&d)), side(d.new_file(), path_of(&d))),
                _ => One::At(path_of(&d)),
            }
        };
        let moved = self.moved.iter().map(|(g, n)| One::Renamed(g.clone(), n.clone()));
        let items: Vec<One> = list.iter().map(one).chain(moved).collect();
        let (old, new) = self.trees;
        let s = self.settings;
        let of = |repo: &Repository, items: &[One]| -> Result<Vec<Option<FileDiff>>> {
            let old = old.map(|t| repo.find_tree(t)).transpose()?;
            let mut o = options(s);
            o.disable_pathspec_match(true);
            let mut any = false;
            for i in items {
                if let One::At(p) = i {
                    o.pathspec(p);
                    any = true;
                }
            }
            let mut at = HashMap::new();
            if any {
                let d = repo.diff_tree_to_tree(old.as_ref(), Some(&repo.find_tree(new)?), Some(&mut o))?;
                for i in 0..d.deltas().len() {
                    let f = file_diff(&d, i, false, None)?;
                    at.entry(f.path.clone()).or_insert(f);
                }
            }
            let one = |i: &One| match i {
                One::At(p) => Ok(at.remove(p)),
                One::Renamed(g, n) => renamed(repo, g, n, s, false, None).map(Some),
            };
            items.iter().map(one).collect()
        };
        let path = self.repo.path().to_string_lossy();
        let out = super::spread::spread(&path, &items, 100, |repo, blocks| blocks.map(|(n, items)| Ok((n, of(repo, items)?))).collect())?;
        // (Not found again by its path, where that isn't UTF-8: looked at here.)
        let here = |(i, f): (usize, Option<FileDiff>)| f.map_or_else(|| file_diff(list[i].0, list[i].1, false, None), Ok);
        out.into_iter().flatten().enumerate().map(here).collect()
    }

    /// What `path` was called before, if it was renamed.
    pub fn old_name(&self, path: &str) -> Option<String> {
        let moved = self.moved.iter().find(|(_, n)| n.path == path).map(|(g, _)| g.path.clone());
        moved.or_else(|| {
            let mut renamed = self.diffs.iter().flat_map(|d| d.deltas()).filter(|d| d.status() == Delta::Renamed);
            renamed.find_map(|d| (path_of(&d) == path).then(|| d.old_file().path().map(|p| p.to_string_lossy().into_owned())).flatten())
        })
    }

    /// One file, with its lines.
    pub fn file(&self, path: &str, max_lines: Option<usize>) -> Result<Option<FileDiff>> {
        if let Some((g, n)) = self.moved.iter().find(|(_, n)| n.path == path) {
            return Ok(Some(renamed(self.repo, g, n, self.settings, true, max_lines)?));
        }
        for d in &self.diffs {
            if let Some(f) = pick(d, path, max_lines)? {
                return Ok(Some(f));
            }
        }
        Ok(None)
    }
}

/// More files than this are compared on several threads.
const MANY_FILES: usize = 300;

fn renamed(repo: &Repository, was: &Side, is: &Side, s: DiffSettings, with_lines: bool, max_lines: Option<usize>) -> Result<FileDiff> {
    let fd = described(is.path.clone(), Some(was.path.clone()), "renamed", (was.mode, is.mode));
    let (a, b) = (repo.find_blob(was.id)?, repo.find_blob(is.id)?);
    let patch = Patch::from_blobs(&a, Some(Path::new(&was.path)), &b, Some(Path::new(&is.path)), Some(&mut options(s)))?;
    fill(fd, Some(patch), with_lines, max_lines)
}

/// Compare two trees, like `diff_tree_to_tree`, but quickly in a big
/// project: libgit2 reads every file entry of both trees (tens of thousands)
/// even where whole folders are the same. The changed files are found first,
/// skipping identical folders, and only those are compared; the result is
/// the same. `o` must not have a pathspec of its own.
pub(crate) fn diff_trees<'a>(repo: &'a Repository, old: Option<&git2::Tree>, new: &git2::Tree, o: &mut DiffOptions) -> Result<Diff<'a>> {
    if let Some(list) = changed_paths(repo, old, new, 2000)?.filter(|l| !l.is_empty()) {
        o.disable_pathspec_match(true);
        for p in &list {
            o.pathspec(p);
        }
    }
    Ok(repo.diff_tree_to_tree(old, Some(new), Some(o))?)
}

/// The files that differ between two trees, without looking inside
/// folders that are the same on both sides. None when there are more than
/// `limit` (or a name isn't UTF-8): then comparing everything is as quick.
pub(crate) fn changed_paths(repo: &Repository, old: Option<&git2::Tree>, new: &git2::Tree, limit: usize) -> Result<Option<Vec<String>>> {
    let mut out = vec![];
    let all = walk_changed(repo, old, Some(new), b"", &mut |path, _, _| {
        let Ok(path) = std::str::from_utf8(path) else { return false };
        out.push(path.to_string());
        out.len() <= limit
    })?;
    Ok(all.then_some(out))
}

/// What `walk_changed` calls for each file.
type EachFile<'a> = dyn FnMut(&[u8], Option<git2::Oid>, Option<git2::Oid>) -> bool + 'a;

/// Go through the files that differ between two trees: their path, and what
/// they were and are (None: not there). Folders that are the same aren't
/// looked into. Stops, with false, when `each` gives false.
pub(crate) fn walk_changed(
    repo: &Repository,
    old: Option<&git2::Tree>,
    new: Option<&git2::Tree>,
    prefix: &[u8],
    each: &mut EachFile,
) -> Result<bool> {
    const TREE: i32 = 0o040000;
    use std::cmp::Ordering::{self, *};
    // Both are in git's order: by name, a folder's as if it ended in "/".
    let order = |a: &git2::TreeEntry, b: &git2::TreeEntry| -> Ordering {
        let (x, y) = (a.name_bytes(), b.name_bytes());
        let n = x.len().min(y.len());
        let next = |name: &[u8], e: &git2::TreeEntry| name.get(n).copied().unwrap_or(if e.filemode() == TREE { b'/' } else { 0 });
        x[..n].cmp(&y[..n]).then_with(|| next(x, a).cmp(&next(y, b)))
    };
    let mut olds = old.into_iter().flat_map(|t| t.iter()).peekable();
    let mut news = new.into_iter().flat_map(|t| t.iter()).peekable();
    loop {
        let (o, n) = match (olds.peek(), news.peek()) {
            (None, None) => return Ok(true),
            (Some(_), None) => (olds.next(), None),
            (None, Some(_)) => (None, news.next()),
            (Some(a), Some(b)) => match order(a, b) {
                Less => (olds.next(), None),
                Greater => (None, news.next()),
                Equal => (olds.next(), news.next()),
            },
        };
        if let (Some(a), Some(b)) = (&o, &n) {
            if a.id() == b.id() && a.filemode() == b.filemode() {
                continue;
            }
        }
        let Some(e) = o.as_ref().or(n.as_ref()) else { continue };
        let mut path = prefix.to_vec();
        if !path.is_empty() {
            path.push(b'/');
        }
        path.extend_from_slice(e.name_bytes());
        let on = if e.filemode() == TREE {
            let tree = |e: &Option<git2::TreeEntry>| e.as_ref().map(|e| repo.find_tree(e.id())).transpose();
            walk_changed(repo, tree(&o)?.as_ref(), tree(&n)?.as_ref(), &path, each)?
        } else {
            each(&path, o.map(|e| e.id()), n.map(|e| e.id()))
        };
        if !on {
            return Ok(false);
        }
    }
}

/// Summaries (no lines) of every file changed by a commit.
pub fn commit_files(repo_path: &str, id: &str) -> Result<Vec<FileDiff>> {
    let repo = super::open_for_reading(repo_path)?;
    let c = repo.find_commit(oid(id)?)?;
    let changes = Changes::of_commit(&repo, &c, DiffSettings::default(), &[])?;
    changes.files()
}

/// One file's changes in a commit. `listed`: `path` and `old_path` come
/// from the commit's file list, so (renames included) only those two files
/// need comparing, not the whole tree. Otherwise (a path from elsewhere,
/// which may have been renamed in this commit) the whole commit is.
pub fn commit_file(repo_path: &str, id: &str, path: &str, s: DiffSettings) -> Result<Option<FileDiff>> {
    commit_file_listed(repo_path, id, path, None, false, s)
}

pub fn commit_file_listed(repo_path: &str, id: &str, path: &str, old_path: Option<&str>, listed: bool, s: DiffSettings) -> Result<Option<FileDiff>> {
    super::absent::with_downloads(repo_path, &super::absent::commit(id), || one_file(repo_path, id, path, old_path, listed, s))
}

fn one_file(repo_path: &str, id: &str, path: &str, old_path: Option<&str>, listed: bool, s: DiffSettings) -> Result<Option<FileDiff>> {
    let repo = super::open_for_reading(repo_path)?;
    let mut paths = vec![];
    if listed {
        paths.push(path);
        paths.extend(old_path);
    }
    let c = repo.find_commit(oid(id)?)?;
    let changes = Changes::of_commit(&repo, &c, s, &paths)?;
    changes.file(path, s.max_lines)
}

/// Content of a file at a revision (or the working tree when `rev` is None),
/// used for image previews and the full-file view.
pub fn file_at(repo_path: &str, rev: Option<&str>, path: &str) -> Result<Option<Vec<u8>>> {
    super::absent::with_downloads(repo_path, &["cat-file", "blob", &format!("{}:{path}", rev.unwrap_or(""))], || contents(repo_path, rev, path))
}

fn contents(repo_path: &str, rev: Option<&str>, path: &str) -> Result<Option<Vec<u8>>> {
    let repo = open(repo_path)?;
    match rev {
        None => {
            let Some(root) = repo.workdir() else { return Ok(None) };
            let full = super::in_workdir(root, path)?;
            // Only a file's contents: not what a link leads to, or a device.
            Ok(full.symlink_metadata().is_ok_and(|m| m.is_file()).then(|| std::fs::read(full).ok()).flatten())
        }
        Some(r) => {
            let obj = repo.revparse_single(r)?;
            let tree = obj.peel_to_tree()?;
            match tree.get_path(std::path::Path::new(path)) {
                Ok(e) => Ok(Some(repo.find_blob(e.id())?.content().to_vec())),
                Err(_) => Ok(None),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &std::path::Path, args: &[&str]) {
        let ok = Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
    }

    fn write(dir: &std::path::Path, name: &str, text: &str) {
        let p = dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// (status, old path, new path) of each change, as libgit2 finds them comparing everything.
    fn whole(repo: &Repository, id: &str) -> Vec<(String, String, String)> {
        let c = repo.find_commit(oid(id).unwrap()).unwrap();
        let pt = c.parent(0).ok().map(|p| p.tree().unwrap());
        let mut d = repo.diff_tree_to_tree(pt.as_ref(), Some(&c.tree().unwrap()), Some(&mut options(DiffSettings::default()))).unwrap();
        find_renames(&mut d).unwrap();
        list(&d)
    }

    fn list(d: &Diff) -> Vec<(String, String, String)> {
        d.deltas()
            .map(|x| {
                let p = |f: git2::DiffFile| f.path().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                (status_name(x.status()).to_string(), p(x.old_file()), p(x.new_file()))
            })
            .collect()
    }

    #[test]
    fn comparing_only_changed_files_finds_the_same_changes() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        git(d, &["init", "-q"]);
        let long: String = (1..60).map(|i| format!("line {i}\n")).collect();
        write(d, "a.txt", &long);
        write(d, "dir/x.txt", "x\n");
        write(d, "dir/sub/y.txt", "y\n");
        write(d, "dir/sub/deep/z.txt", "z\n");
        for i in 0..40 {
            write(d, &format!("keep/k{i}/f.txt"), &format!("{i}\n"));
        }
        write(d, "run.sh", "echo hi\n");
        write(d, "t", "a file that becomes a folder\n");
        write(d, "same name.txt", "spaces and [brackets]*\n");
        git(d, &["add", "-A"]);
        git(d, &["commit", "-qm", "base"]);

        std::fs::remove_file(d.join("a.txt")).unwrap();
        write(d, "moved/a.txt", &long.replace("line 30\n", "line thirty\n"));
        write(d, "dir/x.txt", "x changed\n");
        git(d, &["rm", "-rq", "dir/sub"]);
        git(d, &["update-index", "--chmod=+x", "run.sh"]);
        git(d, &["rm", "-q", "t"]);
        write(d, "t/inside.txt", "now a folder\n");
        write(d, "new/n1.txt", "n1\n");
        write(d, "new/deeper/n2.txt", "n2\n");
        write(d, "same name.txt", "changed\n");
        git(d, &["add", "-A"]);
        git(d, &["commit", "-qm", "changes"]);

        let repo = Repository::open(d).unwrap();
        let head = repo.head().unwrap().target().unwrap().to_string();
        let mut want = whole(&repo, &head);
        let of = |id: &str| Changes::of_commit(&repo, &repo.find_commit(oid(id).unwrap()).unwrap(), DiffSettings::default(), &[]).unwrap();
        let mut got = list(&of(&head).diffs[0]);
        want.sort();
        got.sort();
        assert_eq!(got, want);
        assert!(got.iter().any(|(s, o, n)| s == "renamed" && o == "a.txt" && n == "moved/a.txt"));
        assert!(!got.iter().any(|(_, _, n)| n.starts_with("keep/")));

        // The first commit (no parent) too.
        let first = repo.find_commit(oid(&head).unwrap()).unwrap().parent_id(0).unwrap().to_string();
        let mut want = whole(&repo, &first);
        let mut got = list(&of(&first).diffs[0]);
        want.sort();
        got.sort();
        assert_eq!(got, want);
        assert_eq!(got.len(), 47);

        // Past the limit, it gives up (and everything is compared instead).
        let c = repo.find_commit(oid(&first).unwrap()).unwrap();
        assert!(changed_paths(&repo, None, &c.tree().unwrap(), 10).unwrap().is_none());
    }

    /// With many files renames are found another way (see renames.rs): the
    /// result is git's, and a file's entry is what libgit2 makes of it.
    #[test]
    fn many_moved_files_are_paired_as_git_does() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        git(d, &["init", "-q"]);
        let text = |i: usize| (0..30).map(|l| format!("file {i} line {l} {}\n", i * l)).collect::<String>();
        for i in 0..700 {
            write(d, &format!("old/m{}/f{i}.txt", i % 20), &text(i));
        }
        for i in 0..4 {
            write(d, &format!("old/m{i}/same.txt"), "all alike\n");
        }
        write(d, "old/pic.bin", "\0\u{1}\u{2}binary\0");
        write(d, "old/gone.txt", "only ever here\n");
        write(d, "stays.txt", "stays\n");
        git(d, &["add", "-A"]);
        git(d, &["commit", "-qm", "base"]);
        git(d, &["mv", "old", "new"]);
        for i in 0..350 {
            write(d, &format!("new/m{}/f{i}.txt", i % 20), &text(i).replace("line 7 ", "line seven "));
        }
        // Another name and other contents, too.
        git(d, &["mv", "new/m1/f1.txt", "new/m1/first.txt"]);
        git(d, &["rm", "-qf", "new/gone.txt"]);
        write(d, "stays.txt", "stays, changed\n");
        write(d, "new/fresh.txt", "nothing like it\n");
        git(d, &["add", "-A"]);
        git(d, &["update-index", "--chmod=+x", "new/m0/f600.txt"]);

        let of_git = |args: &[&str]| {
            let out = std::process::Command::new("git").args(args).current_dir(d).output().unwrap();
            let text = String::from_utf8(out.stdout).unwrap();
            let mut l: Vec<(String, String)> = text
                .lines()
                .map(|l| {
                    let f: Vec<&str> = l.split('\t').collect();
                    (f[f.len() - 1].to_string(), if f.len() == 3 { f[1].to_string() } else { String::new() })
                })
                .collect();
            l.sort();
            l
        };
        // Staged.
        let want = of_git(&["diff", "--cached", "--name-status", "-M"]);
        assert_eq!(want.iter().filter(|(_, old)| !old.is_empty()).count(), 705);
        let path = d.to_str().unwrap();
        let st = super::super::status::status(path).unwrap();
        let got: Vec<_> = st.staged.iter().map(|f| (f.path.clone(), f.old_path.clone().unwrap_or_default())).collect();
        assert_eq!(got, want);

        // And committed.
        git(d, &["commit", "-qm", "moved"]);
        let repo = Repository::open(d).unwrap();
        let c = repo.head().unwrap().peel_to_commit().unwrap();
        let all = Changes::of_commit(&repo, &c, DiffSettings::default(), &[]).unwrap();
        assert!(!all.moved.is_empty());
        let files = all.files().unwrap();
        let got: Vec<_> = files.iter().map(|f| (f.path.clone(), f.old_path.clone().unwrap_or_default())).collect();
        assert_eq!(got, want);
        assert!(files.len() > MANY_FILES);
        // Each as when compared by itself: the same, edited, binary, with
        // another mode, changed in place, new and deleted.
        for p in ["new/m0/f600.txt", "new/m19/f699.txt", "new/m1/first.txt", "new/m2/f2.txt", "new/m3/same.txt", "new/pic.bin", "stays.txt", "new/fresh.txt", "old/gone.txt"] {
            let f = files.iter().find(|f| f.path == p).unwrap();
            let mut paths = vec![p];
            paths.extend(f.old_path.as_deref());
            let alone = Changes::of_commit(&repo, &c, DiffSettings::default(), &paths).unwrap();
            assert!(alone.moved.is_empty());
            let json = |f: &FileDiff| serde_json::to_string(f).unwrap();
            assert_eq!(json(f), json(alone.files().unwrap().iter().find(|f| f.path == p).unwrap()), "{p}");
            assert_eq!(json(&all.file(p, None).unwrap().unwrap()), json(&alone.file(p, None).unwrap().unwrap()), "{p}");
        }
        assert_eq!(all.old_name("new/m1/first.txt").as_deref(), Some("old/m1/f1.txt"));
        assert_eq!(all.old_name("new/fresh.txt"), None);
    }
}
