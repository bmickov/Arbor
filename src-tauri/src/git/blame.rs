//! Blame: which commit last changed each line of a file.

use super::{open, short, Result};
use git2::BlameOptions;
use serde::Serialize;
use std::path::Path;

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BlameHunk {
    /// 1-based first line.
    pub start: usize,
    pub count: usize,
    /// Where its first line was in the commit that wrote it.
    pub orig: usize,
    pub oid: String,
    pub short: String,
    pub author: String,
    pub email: String,
    pub time: i64,
    pub summary: String,
    /// The commit before that one, and the file's name there: blaming it
    /// there shows who wrote what this change replaced. None where the file
    /// started.
    pub before: Option<Before>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Before {
    pub oid: String,
    pub path: String,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Blame {
    /// The commit it's blamed at.
    pub oid: String,
    pub short: String,
    pub summary: String,
    pub time: i64,
    pub lines: Vec<String>,
    pub hunks: Vec<BlameHunk>,
    pub binary: bool,
}

/// Blame `path` as it was in the commit `rev` (None: HEAD).
pub fn blame(repo_path: &str, path: &str, rev: Option<&str>) -> Result<Blame> {
    let repo = open(repo_path)?;
    let head = match rev {
        Some(r) => repo.find_commit(super::oid(r)?)?,
        None => repo.head()?.peel_to_commit()?,
    };
    let missing = || {
        super::Error::Msg(match rev {
            Some(_) => format!("{path} isn't in {}.", short(head.id())),
            None => format!("{path} isn't in a commit yet, so there's no history to show for its lines."),
        })
    };
    let entry = head.tree()?.get_path(Path::new(path)).map_err(|_| missing())?;
    let blob = repo.find_blob(entry.id())?;
    let result = |lines, hunks, binary| Blame {
        oid: head.id().to_string(),
        short: short(head.id()),
        summary: super::summary(&head),
        time: head.time().seconds(),
        lines,
        hunks,
        binary,
    };
    if blob.is_binary() {
        return Ok(result(vec![], vec![], true));
    }
    let text = String::from_utf8_lossy(blob.content()).to_string();
    let lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    // `git blame` is several times faster than libgit2's on long histories
    // (and honours blame.ignoreRevsFile); libgit2 is the fallback.
    let hunks = match blame_with_git(&repo, head.id(), path) {
        Some(h) => h,
        None => blame_hunks_libgit2(&repo, head.id(), path)?,
    };
    Ok(result(lines, hunks, false))
}

/// Blame through the `git` program: None if it isn't there or fails.
fn blame_with_git(repo: &git2::Repository, head: git2::Oid, path: &str) -> Option<Vec<BlameHunk>> {
    let dir = repo.workdir().unwrap_or(repo.path());
    let out = crate::platform::quiet_command("git")
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        // The plain file, as libgit2 would blame it: no textconv programs, and
        // nothing the repository's config would start (core.fsmonitor).
        .args(["-c", "core.fsmonitor=false", "blame", "--porcelain", "--no-textconv", "-M", &head.to_string(), "--", path])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_porcelain(&String::from_utf8_lossy(&out.stdout))
}

/// `git blame --porcelain` → hunks, adjacent lines from one commit merged.
pub fn parse_porcelain(text: &str) -> Option<Vec<BlameHunk>> {
    #[derive(Default)]
    struct Meta {
        author: String,
        email: String,
        time: i64,
        summary: String,
        before: Option<Before>,
    }
    let mut meta: std::collections::HashMap<String, Meta> = Default::default();
    // (commit, final line, line in that commit) for every line, in order.
    let mut lines: Vec<(String, usize, usize)> = vec![];
    let mut current: Option<(String, usize, usize)> = None;
    for l in text.lines() {
        if let Some(_content) = l.strip_prefix('\t') {
            lines.push(current.take()?);
            continue;
        }
        let mut f = l.split(' ');
        let first = f.next().unwrap_or("");
        if first.len() == 40 && first.bytes().all(|b| b.is_ascii_hexdigit()) {
            let orig: usize = f.next()?.parse().ok()?;
            let fin: usize = f.next()?.parse().ok()?;
            meta.entry(first.to_string()).or_default();
            current = Some((first.to_string(), fin, orig));
        } else if let Some((sha, ..)) = &current {
            let m = meta.get_mut(sha)?;
            let rest = l.split_once(' ').map(|(_, v)| v).unwrap_or("");
            match first {
                "author" => m.author = rest.to_string(),
                "author-mail" => m.email = rest.trim_matches(['<', '>']).to_string(),
                "previous" => m.before = rest.split_once(' ').map(|(oid, path)| Before { oid: oid.to_string(), path: unquote(path) }),
                "author-time" => m.time = rest.parse().unwrap_or(0),
                "summary" => m.summary = rest.to_string(),
                _ => {}
            }
        }
    }
    lines.sort_by_key(|(_, n, _)| *n);
    let mut hunks: Vec<BlameHunk> = vec![];
    for (sha, n, orig) in lines {
        if let Some(h) = hunks.last_mut() {
            if h.oid == sha && h.start + h.count == n {
                h.count += 1;
                continue;
            }
        }
        let m = meta.get(&sha)?;
        let id = git2::Oid::from_str(&sha).ok()?;
        hunks.push(BlameHunk {
            start: n,
            count: 1,
            orig,
            oid: sha.clone(),
            short: short(id),
            author: m.author.clone(),
            email: m.email.clone(),
            time: m.time,
            summary: m.summary.clone(),
            before: m.before.clone(),
        });
    }
    Some(hunks)
}

/// A name as git prints it: in quotes, with C escapes, when it has
/// characters outside ASCII ("na\303\257ve.txt").
fn unquote(name: &str) -> String {
    let Some(inner) = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')) else { return name.to_string() };
    let mut out = vec![];
    let mut b = inner.bytes().peekable();
    while let Some(c) = b.next() {
        if c != b'\\' {
            out.push(c);
            continue;
        }
        match b.next() {
            Some(b'n') => out.push(b'\n'),
            Some(b't') => out.push(b'\t'),
            Some(d @ b'0'..=b'7') => {
                let mut v = (d - b'0') as u32;
                for _ in 0..2 {
                    if let Some(d) = b.next_if(|d| (b'0'..=b'7').contains(d)) {
                        v = v * 8 + (d - b'0') as u32;
                    }
                }
                out.push(v as u8);
            }
            Some(c) => out.push(c),
            None => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Blame with libgit2.
pub fn blame_hunks_libgit2(repo: &git2::Repository, head: git2::Oid, path: &str) -> Result<Vec<BlameHunk>> {
    let mut opts = BlameOptions::new();
    opts.newest_commit(head).track_copies_same_file(true);
    let b = repo.blame_file(Path::new(path), Some(&mut opts))?;
    let mut hunks = vec![];
    for h in b.iter() {
        let id = h.final_commit_id();
        let c = repo.find_commit(id).ok();
        let who = c.as_ref().map(|c| c.author().to_owned());
        let was = h.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string());
        let before = c.as_ref().and_then(|c| c.parent(0).ok()).filter(|p| p.tree().is_ok_and(|t| t.get_path(Path::new(&was)).is_ok()));
        hunks.push(BlameHunk {
            start: h.final_start_line(),
            count: h.lines_in_hunk(),
            orig: h.orig_start_line(),
            oid: id.to_string(),
            short: short(id),
            author: who.as_ref().and_then(|w| w.name().ok()).unwrap_or("").to_string(),
            email: who.as_ref().and_then(|w| w.email().ok()).unwrap_or("").to_string(),
            time: who.as_ref().map(|w| w.when().seconds()).unwrap_or(0),
            summary: c.as_ref().map(super::summary).unwrap_or_default(),
            before: before.map(|p| Before { oid: p.id().to_string(), path: was }),
        });
    }
    Ok(hunks)
}

#[cfg(test)]
mod tests {
    use super::unquote;

    #[test]
    fn quoted_names() {
        assert_eq!(unquote("src/a b.txt"), "src/a b.txt");
        assert_eq!(unquote(r#""na\303\257ve \"x\".txt""#), "naïve \"x\".txt");
    }
}
