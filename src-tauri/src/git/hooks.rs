//! Running the repository's hooks. libgit2 doesn't, so Arbor runs them where
//! git would: pre-commit, prepare-commit-msg, commit-msg and post-commit for
//! a commit, post-checkout after switching branches, post-merge after a
//! merge or pull, and pre-push (which `git push` runs by itself when Arbor
//! pushes through it; see net.rs).

use super::{Error, Result};
use git2::Repository;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

fn hooks_dir(repo: &Repository) -> PathBuf {
    if let Ok(p) = repo.config().and_then(|c| c.get_path("core.hooksPath")) {
        // Relative to where hooks run: the top of the working tree.
        return if p.is_absolute() { p } else { repo.workdir().unwrap_or(repo.path()).join(p) };
    }
    // Linked worktrees use the main repository's.
    repo.commondir().join("hooks")
}

fn executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata().map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

/// The hook's file, when the repository has one that would run.
pub fn find(repo: &Repository, name: &str) -> Option<PathBuf> {
    Some(hooks_dir(repo).join(name)).filter(|p| executable(p))
}

/// What a hook printed, fit to show: without terminal colours and redrawn
/// progress lines, and only the end of something very long.
pub fn printed(bytes: &[u8]) -> String {
    let raw = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                // Colours and cursor moves: ESC [ … letter.
                Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                // Titles and links: ESC ] … BEL, or ESC \.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            // A line drawn over: keep what replaced it.
            '\r' if chars.peek() != Some(&'\n') => {
                let start = out.rfind('\n').map(|i| i + 1).unwrap_or(0);
                out.truncate(start);
            }
            '\r' => {}
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    let lines: Vec<&str> = out.trim_matches('\n').lines().map(str::trim_end).collect();
    const MOST: usize = 400;
    if lines.len() > MOST {
        return format!("({} lines before this left out)\n{}", lines.len() - MOST, lines[lines.len() - MOST..].join("\n"));
    }
    lines.join("\n")
}

/// Run a hook if there is one. Err when it fails, with what it printed:
/// "HOOK:<name>:<output>", which the UI shows with a way to go ahead anyway.
fn run(repo: &Repository, name: &str, args: &[&str], stdin: Option<&str>) -> Result<()> {
    let Some(hook) = find(repo, name) else { return Ok(()) };
    // Its output goes to a file, not a pipe: a hook can leave something
    // running in the background that holds on to it, and git doesn't wait
    // for that either.
    let mut log = tempfile::tempfile()?;
    let mut cmd = crate::platform::hook_command(&hook).map_err(Error::Msg)?;
    cmd.args(args)
        .current_dir(repo.workdir().unwrap_or(repo.path()))
        .env("GIT_DIR", repo.path())
        // Nobody could answer an editor started from here.
        .env("GIT_EDITOR", ":")
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?);
    if name.contains("commit") {
        cmd.env("GIT_INDEX_FILE", repo.path().join("index"));
    }
    let mut child = cmd.spawn().map_err(|e| Error::Msg(format!("The {name} hook couldn't be started: {e}")))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        // A hook that doesn't read it closes the pipe: not an error.
        let _ = pipe.write_all(text.as_bytes());
    }
    if child.wait()?.success() {
        return Ok(());
    }
    let mut bytes = vec![];
    log.seek(SeekFrom::Start(0))?;
    log.read_to_end(&mut bytes)?;
    Err(Error::Msg(format!("HOOK:{name}:{}", printed(&bytes))))
}

pub fn pre_commit(repo: &Repository) -> Result<()> {
    run(repo, "pre-commit", &[], None)
}

/// Run a hook that can rewrite the message, which it gets in a file.
fn message_hook(repo: &Repository, name: &str, message: &str, more: &[&str]) -> Result<String> {
    if find(repo, name).is_none() {
        return Ok(message.to_string());
    }
    let f = repo.path().join("COMMIT_EDITMSG");
    std::fs::write(&f, message)?;
    let file = f.to_string_lossy();
    let mut args = vec![file.as_ref()];
    args.extend(more);
    run(repo, name, &args, None)?;
    Ok(std::fs::read_to_string(&f)?)
}

/// `source`: where the message came from, as git says it ("message",
/// "merge", "squash" or "commit").
pub fn prepare_commit_msg(repo: &Repository, message: &str, source: &str) -> Result<String> {
    let more: &[&str] = if source == "commit" { &["commit", "HEAD"] } else { &[source] };
    message_hook(repo, "prepare-commit-msg", message, more)
}

/// Runs commit-msg, which may rewrite the message. Returns the final message.
pub fn commit_msg(repo: &Repository, message: &str) -> Result<String> {
    message_hook(repo, "commit-msg", message, &[])
}

pub fn post_commit(repo: &Repository) {
    let _ = run(repo, "post-commit", &[], None);
}

/// After switching: from and to which commit. As with git, its exit status
/// changes nothing (the switch has happened).
pub fn post_checkout(repo: &Repository, before: Option<git2::Oid>) {
    let zero = git2::Oid::ZERO_SHA1.to_string();
    let from = before.map(|o| o.to_string()).unwrap_or_else(|| zero.clone());
    let to = super::head_oid(repo).map(|o| o.to_string()).unwrap_or(zero);
    let _ = run(repo, "post-checkout", &[&from, &to, "1"], None);
}

/// After a merge or pull that went through.
pub fn post_merge(repo: &Repository, squash: bool) {
    let _ = run(repo, "post-merge", &[if squash { "1" } else { "0" }], None);
}

/// Before a push through libgit2 (`git push` runs this hook itself).
/// `updates`: "<local ref> <local id> <remote ref> <remote id>" lines.
pub fn pre_push(repo: &Repository, remote: &str, url: &str, updates: &str) -> Result<()> {
    run(repo, "pre-push", &[remote, url], Some(updates))
}

#[cfg(test)]
mod tests {
    use super::printed;

    #[test]
    fn output_is_made_readable() {
        assert_eq!(printed(b"\x1b[31merror\x1b[0m: bad\r\n"), "error: bad");
        assert_eq!(printed(b"1/3\r2/3\r3/3 done\nnext  \n\n"), "3/3 done\nnext");
        assert_eq!(printed(b"\x1b]8;;http://x\x07link\x1b]8;;\x1b\\ after"), "link after");
        let long: String = (0..500).map(|i| format!("{i}\n")).collect();
        assert!(printed(long.as_bytes()).starts_with("(100 lines before this left out)\n100\n"));
    }
}
