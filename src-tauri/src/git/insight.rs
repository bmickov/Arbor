//! Looking ahead and looking inside: predicting whether a merge will
//! conflict (without touching anything), searching file contents at any
//! revision, and the repository's own settings (remotes, .gitignore, config).

use super::branches::resolve;
use super::{err, open, Error, Result};
use git2::{ObjectType, TreeWalkMode, TreeWalkResult};
use serde::Serialize;

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MergePrediction {
    /// "up-to-date", "fast-forward", "clean" or "conflicts".
    pub result: &'static str,
    pub conflicts: Vec<String>,
    /// Files both sides changed (whether or not they conflict).
    pub both_changed: usize,
}

/// What merging `source` into `target` would do, worked out in memory.
pub fn predict_merge(repo_path: &str, source: &str, target: &str) -> Result<MergePrediction> {
    let repo = open(repo_path)?;
    let s = repo.find_commit(resolve(&repo, source)?)?;
    let t = repo.find_commit(resolve(&repo, target)?)?;
    let base = repo.merge_base(s.id(), t.id())?;
    if base == s.id() {
        return Ok(MergePrediction { result: "up-to-date", conflicts: vec![], both_changed: 0 });
    }
    if base == t.id() {
        return Ok(MergePrediction { result: "fast-forward", conflicts: vec![], both_changed: 0 });
    }
    let idx = repo.merge_commits(&t, &s, None)?;
    let conflicts: Vec<String> = idx
        .conflicts()?
        .filter_map(|c| c.ok())
        .filter_map(|c| c.our.or(c.their).or(c.ancestor))
        .map(|e| String::from_utf8_lossy(&e.path).to_string())
        .collect();
    // How many files both sides touched, for "merges cleanly, but…" hints.
    let bt = repo.find_commit(base)?.tree()?;
    let changed = |c: &git2::Commit| -> Result<std::collections::HashSet<String>> {
        let d = super::diff::diff_trees(&repo, Some(&bt), &c.tree()?, &mut git2::DiffOptions::new())?;
        Ok(d.deltas().filter_map(|d| d.new_file().path().or(d.old_file().path()).map(|p| p.to_string_lossy().to_string())).collect())
    };
    let both_changed = changed(&s)?.intersection(&changed(&t)?).count();
    Ok(MergePrediction { result: if conflicts.is_empty() { "clean" } else { "conflicts" }, conflicts, both_changed })
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Match {
    pub path: String,
    /// 1-based line number.
    pub line: usize,
    pub text: String,
    /// Character ranges of the match in `text`.
    pub ranges: Vec<[usize; 2]>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GrepResult {
    pub matches: Vec<Match>,
    pub files: usize,
    /// Stopped at the limit.
    pub more: bool,
}

/// Lines containing `query` in the files of `rev` (case-insensitive unless
/// `case`; a regular expression when `regex`). Binary and huge files are skipped.
pub fn grep(repo_path: &str, rev: &str, query: &str, case: bool, regex: bool, limit: usize) -> Result<GrepResult> {
    let repo = open(repo_path)?;
    if query.is_empty() || super::unborn(&repo) {
        return Ok(GrepResult { matches: vec![], files: 0, more: false });
    }
    let sought = Sought::new(query, case, regex)?;
    let look = |repo: &git2::Repository, path: &str, id: git2::Oid| -> Result<Vec<Match>> {
        let blob = repo.find_blob(id)?;
        if blob.is_binary() || blob.size() > 4 * 1024 * 1024 {
            return Ok(vec![]);
        }
        let Ok(text) = std::str::from_utf8(blob.content()) else { return Ok(vec![]) };
        // Most files don't have it at all: say so in one pass over the whole
        // file before going line by line.
        Ok(if sought.is_in(text) { matches_in(&sought, path, text, limit) } else { vec![] })
    };

    let mut entries = vec![];
    repo.revparse_single(rev)?.peel_to_tree()?.walk(TreeWalkMode::PreOrder, |dir, entry| {
        if entry.kind() == Some(ObjectType::Blob) {
            entries.push((format!("{dir}{}", String::from_utf8_lossy(entry.name_bytes())), entry.id()));
        }
        TreeWalkResult::Ok
    })?;
    let mut matches: Vec<Match> = vec![];
    let (mut from, mut size) = (0, 200);
    // More files at a time as it goes on: a common word is found in the
    // first few, and the others needn't be read then.
    while from < entries.len() && matches.len() < limit {
        let batch = &entries[from..entries.len().min(from + size)];
        from += batch.len();
        size = 4000;
        let found = super::spread::spread(repo_path, batch, 20, |repo, blocks| {
            Ok(blocks.map(|(n, files)| (n, files.iter().map(|(path, id)| look(repo, path, *id)).collect::<Vec<_>>())).collect())
        })?;
        for m in found.into_iter().flatten() {
            matches.extend(m?);
            if matches.len() >= limit {
                break;
            }
        }
    }
    let more = matches.len() >= limit;
    matches.truncate(limit);
    let files = matches.iter().map(|m| m.path.as_str()).collect::<std::collections::HashSet<_>>().len();
    Ok(GrepResult { matches, files, more })
}

/// What a search looks for.
enum Sought {
    /// Text, as it is.
    Exact(String),
    /// Text in lower case, whatever case it's found in.
    AnyCase(String),
    /// A pattern for a line, and the same for a whole file at once: ^ and $
    /// at each line's ends (CRLF ones too).
    Pattern(regex_lite::Regex, regex_lite::Regex),
}

/// A letter for comparing without regard to case. One for one, so places in a
/// line stay the same.
fn lower(c: char) -> char {
    let mut l = c.to_lowercase();
    l.next().filter(|_| l.next().is_none()).unwrap_or(c)
}

impl Sought {
    fn new(query: &str, case: bool, regex: bool) -> Result<Self> {
        if !regex {
            return Ok(if case { Sought::Exact(query.into()) } else { Sought::AnyCase(query.chars().map(lower).collect()) });
        }
        let build = |lines: bool| {
            let mut b = regex_lite::RegexBuilder::new(query);
            b.case_insensitive(!case).multi_line(lines).crlf(lines);
            b.build().map_err(|e| Error::Msg(format!("That isn't a valid regular expression: {e}")))
        };
        Ok(Sought::Pattern(build(false)?, build(true)?))
    }

    /// Whether it's anywhere in `text`.
    fn is_in(&self, text: &str) -> bool {
        match self {
            Sought::Exact(q) => memchr::memmem::find(text.as_bytes(), q.as_bytes()).is_some(),
            Sought::AnyCase(q) if q.is_ascii() => contains_ignoring_ascii_case(text.as_bytes(), q.as_bytes()),
            Sought::AnyCase(q) => !text.is_ascii() && memchr::memmem::find(text.chars().map(lower).collect::<String>().as_bytes(), q.as_bytes()).is_some(),
            Sought::Pattern(_, whole) => whole.is_match(text),
        }
    }

    /// Where it is in a line, counted in characters.
    fn places(&self, line: &str) -> Vec<[usize; 2]> {
        let chars = |to: usize, l: &str| l[..to].chars().count();
        let all = |l: &str, q: &str| l.match_indices(q).map(|(i, m)| [chars(i, l), chars(i + m.len(), l)]).collect();
        match self {
            Sought::Pattern(re, _) => re.find_iter(line).filter(|m| m.end() > m.start()).map(|m| [chars(m.start(), line), chars(m.end(), line)]).collect(),
            _ if !self.is_in(line) => vec![],
            Sought::Exact(q) => all(line, q),
            Sought::AnyCase(q) if q.is_ascii() => all(&line.to_ascii_lowercase(), q),
            Sought::AnyCase(q) => all(&line.chars().map(lower).collect::<String>(), q),
        }
    }
}

/// The lines of a file that have it, `limit` at most.
fn matches_in(sought: &Sought, path: &str, text: &str, limit: usize) -> Vec<Match> {
    let mut out = vec![];
    for (i, line) in text.lines().enumerate() {
        let found = sought.places(line);
        if found.is_empty() {
            continue;
        }
        // Very long lines (minified files) are trimmed around the first match.
        let (shown, ranges) = if line.chars().count() > 400 {
            let start = found[0][0].saturating_sub(60);
            let s: String = line.chars().skip(start).take(300).collect();
            // (One further along: after the "…".)
            let r = found.iter().filter(|r| r[0] >= start && r[1] <= start + 300).map(|r| [r[0] - start + 1, r[1] - start + 1]).collect();
            (format!("…{s}…"), r)
        } else {
            (line.to_string(), found)
        };
        out.push(Match { path: path.to_string(), line: i + 1, text: shown, ranges });
        if out.len() >= limit {
            break;
        }
    }
    out
}

/// `needle` (lower case) in `hay`, either case, without copying `hay`.
fn contains_ignoring_ascii_case(hay: &[u8], needle: &[u8]) -> bool {
    let Some(&first) = needle.first() else { return true };
    memchr::memchr2_iter(first, first.to_ascii_uppercase(), hay).any(|i| hay.get(i..i + needle.len()).is_some_and(|h| h.eq_ignore_ascii_case(needle)))
}

// ---- Repository settings ----

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RemoteInfo {
    pub name: String,
    pub url: String,
    /// Set when pushes go somewhere else (remote.<name>.pushurl).
    pub push_url: Option<String>,
}

pub fn remotes(repo_path: &str) -> Result<Vec<RemoteInfo>> {
    let repo = open(repo_path)?;
    let mut out = vec![];
    for name in repo.remotes()?.iter().flatten().flatten() {
        let r = repo.find_remote(name)?;
        out.push(RemoteInfo {
            name: name.to_string(),
            url: r.url().ok().unwrap_or("").to_string(),
            push_url: r.pushurl().ok().flatten().map(str::to_string),
        });
    }
    Ok(out)
}

/// Rename a remote and/or change its URLs.
pub fn edit_remote(repo_path: &str, name: &str, new_name: &str, url: &str, push_url: Option<&str>) -> Result<()> {
    let repo = open(repo_path)?;
    let new_name = new_name.trim();
    if new_name.is_empty() || url.trim().is_empty() {
        return err("A remote needs a name and a URL.");
    }
    let mut name = name.to_string();
    if new_name != name {
        let problems = repo.remote_rename(&name, new_name)?;
        if let Some(p) = problems.iter().flatten().flatten().next() {
            return err(format!("Renamed, but this refspec needs fixing by hand: {p}"));
        }
        name = new_name.to_string();
    }
    repo.remote_set_url(&name, url.trim())?;
    match push_url.map(str::trim).filter(|u| !u.is_empty()) {
        Some(u) => repo.remote_set_pushurl(&name, Some(u))?,
        None => repo.remote_set_pushurl(&name, None)?,
    }
    Ok(())
}

/// A .gitignore's text ("" when there's none). One in another encoding isn't
/// for a text box: saving it would lose what couldn't be read. Nor is one
/// that's a link: git doesn't follow it, and it can lead out of the repository.
pub fn ignore_text(file: &std::path::Path) -> Result<String> {
    if file.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
        return err(".gitignore is a link here, which git doesn't follow. Replace it with a file to change it.");
    }
    match std::fs::read(file) {
        Ok(b) => String::from_utf8(b).map_err(|_| Error::Msg(".gitignore isn't in UTF-8. Convert it in a text editor to change it here.".into())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => err(format!("Couldn't read .gitignore: {e}")),
    }
}

pub fn read_ignore(repo_path: &str) -> Result<String> {
    let repo = open(repo_path)?;
    let root = repo.workdir().ok_or_else(|| Error::Msg("This repository has no working tree.".into()))?;
    ignore_text(&root.join(".gitignore"))
}

pub fn write_ignore(repo_path: &str, text: &str) -> Result<()> {
    let repo = open(repo_path)?;
    let root = repo.workdir().ok_or_else(|| Error::Msg("This repository has no working tree.".into()))?;
    let mut t = text.to_string();
    if !t.is_empty() && !t.ends_with('\n') {
        t.push('\n');
    }
    // A text box gives back plain line ends: a file with Windows ones keeps them.
    let f = root.join(".gitignore");
    if ignore_text(&f)?.contains("\r\n") {
        t = t.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    std::fs::write(f, t)?;
    Ok(())
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ConfigEntry {
    pub key: String,
    pub value: String,
    /// "local" (this repository), "global" or "system".
    pub level: String,
}

/// Every setting that applies to this repository, with where it comes from.
pub fn config(repo_path: &str) -> Result<Vec<ConfigEntry>> {
    let repo = open(repo_path)?;
    let cfg = repo.config()?;
    let mut out = vec![];
    let mut entries = cfg.entries(None)?;
    while let Some(e) = entries.next() {
        let e = e?;
        let level = match e.level() {
            git2::ConfigLevel::Local | git2::ConfigLevel::Worktree => "local",
            git2::ConfigLevel::Global | git2::ConfigLevel::XDG => "global",
            git2::ConfigLevel::System | git2::ConfigLevel::ProgramData => "system",
            _ => "other",
        };
        out.push(ConfigEntry {
            key: e.name().unwrap_or("").to_string(),
            value: e.value().unwrap_or("").to_string(),
            level: level.into(),
        });
    }
    Ok(out)
}

/// Set (or with `value` None, remove) a setting in this repository's config.
/// Settings that are on or off and nothing else. With anything else in one
/// of these, git refuses to work in the repository at all.
const SWITCHES: &[&str] = &[
    "commit.gpgsign", "core.bare", "core.filemode", "core.ignorecase", "core.precomposeunicode", "core.preloadindex", "core.protecthfs", "core.protectntfs",
    "core.sparsecheckout", "core.symlinks", "core.trustctime", "fetch.prune", "fetch.prunetags", "push.autosetupremote", "push.followtags",
    "rebase.autosquash", "rebase.autostash", "rerere.enabled", "submodule.recurse", "tag.gpgsign",
];

pub fn set_config(repo_path: &str, key: &str, value: Option<&str>) -> Result<()> {
    let repo = open(repo_path)?;
    let key = key.trim();
    if !key.contains('.') {
        return err("Config keys look like section.name, for example pull.rebase.");
    }
    if value.is_some_and(|v| git2::Config::parse_bool(v).is_err()) && SWITCHES.contains(&key.to_lowercase().as_str()) {
        return err(format!("{key} can only be true or false."));
    }
    let mut cfg = repo.config()?.open_level(git2::ConfigLevel::Local)?;
    match value {
        Some(v) => cfg.set_str(key, v)?,
        None => cfg.remove(key)?,
    }
    Ok(())
}
