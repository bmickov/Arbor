//! Talking to servers with the git program on this computer, as Tower does.
//!
//! libgit2 brings its own SSH and HTTPS, which don't read ~/.ssh/config: host
//! names set up there, a key per host, jump hosts, keys on a security token
//! and servers seen for the first time all fail with it. It doesn't run the
//! pre-push hook either (which is also what uploads Git LFS files), and uses
//! git's older, slower protocol. So where git is installed, fetching, pushing
//! and cloning go through it, with the person's own settings; the questions
//! it and ssh ask are shown in Arbor's window (see ask.rs). Without git, and
//! on Windows, remote.rs goes on using libgit2.

use super::remote::{Creds, Progress};
use super::{err, Error, Result};
use git2::Repository;

/// How a push may replace what's on the server.
#[derive(Clone, Debug, PartialEq)]
pub enum Force {
    No,
    /// Only if the branch is still where we last saw it (None: doesn't exist).
    Lease { branch: String, expect: Option<String> },
    Yes,
}

/// "Receiving objects:  40% (2/5), 1.2 MiB | 3 MiB/s" → "Receiving objects 40%".
#[cfg_attr(windows, allow(dead_code))]
fn phase(line: &str) -> Option<String> {
    let line = line.trim().strip_prefix("remote: ").unwrap_or(line.trim());
    let (name, rest) = line.split_once(": ")?;
    let percent: u32 = rest.trim_start().split_once('%')?.0.parse().ok()?;
    let name = if name == "Writing objects" { "Uploading objects" } else { name };
    Some(format!("{name} {percent}%"))
}

/// A line that only says how far along git is.
#[cfg_attr(windows, allow(dead_code))]
fn chatter(line: &str) -> bool {
    let l = line.trim_start().strip_prefix("remote:").unwrap_or(line).trim_start();
    l.is_empty()
        || ["Enumerating objects", "Counting objects", "Compressing objects", "Receiving objects", "Resolving deltas", "Writing objects", "Updating files", "Unpacking objects", "Delta compression", "Total ", "Cloning into", "From ", "To ", "hint:", "Warning: Permanently added", "POST git-", "Everything up-to-date"]
            .iter()
            .any(|p| l.starts_with(p))
}

/// What a failed command said, without its progress and its labels.
#[cfg_attr(windows, allow(dead_code))]
fn said(text: &str) -> String {
    let mut out: Vec<&str> = vec![];
    for l in text.lines().filter(|l| !chatter(l)) {
        let mut l = l.trim_end();
        for p in ["fatal: ", "error: ", "remote: "] {
            l = l.strip_prefix(p).unwrap_or(l);
        }
        // The same line often comes from ssh, the remote helper and git.
        if !out.contains(&l) {
            out.push(l);
        }
    }
    // git ends with these whatever went wrong: only of use on their own.
    let generic = |l: &str| {
        l.is_empty()
            || ["failed to push some refs", "the remote end hung up unexpectedly", "Could not read from remote repository.", "Please make sure you have the correct access rights", "and the repository exists."]
                .iter()
                .any(|p| l.starts_with(p))
    };
    if out.iter().any(|l| !generic(l)) {
        out.retain(|l| !generic(l));
    }
    out.join("\n").trim().to_string()
}

/// git's reasons for failing, in plain words with what to do about it.
#[cfg_attr(windows, allow(dead_code))]
fn explain(text: &str, what: &str) -> Error {
    let t = text.to_lowercase();
    let details = said(text);
    let has = |list: &[&str]| list.iter().any(|p| t.contains(p));
    let plain = |s: &str| Error::Msg(format!("{s}\n\n{details}"));
    if has(&["could not read username", "could not read password", "authentication failed for", "invalid username or", "http basic: access denied"]) {
        // "could not read Username for 'https://github.com': terminal prompts
        // disabled" only means nobody has been asked yet: say who asks.
        let site = |l| str::strip_prefix(l, "could not read ").and_then(|l| l.split('\'').nth(1)).unwrap_or(l);
        let reason: Vec<&str> = details.lines().filter(|l| !l.starts_with("unable to read askpass response")).map(site).collect();
        return Error::AuthRequired(reason.join("\n"));
    }
    if has(&["remote host identification has changed"]) {
        return plain("The server's key isn't the one this computer knows it by, so nothing was sent. If the server was set up again, remove its old key with ssh-keygen -R <server> and try again; if not, someone may be pretending to be it.");
    }
    if has(&["host key verification failed"]) {
        return plain("The server's key wasn't accepted, so nothing was sent.");
    }
    if has(&["permission denied (", "too many authentication failures", "no supported authentication methods"]) {
        return plain("The server didn't accept your SSH key. Check that the key it knows you by is in ~/.ssh (or named in ~/.ssh/config) and added to your account there.");
    }
    if let Some(p) = super::remote::network_problem(text) {
        return plain(&p);
    }
    if details.is_empty() {
        return Error::Msg(format!("{what} failed, and git didn't say why."));
    }
    Error::Msg(format!("{what} failed.\n\n{details}"))
}

#[cfg(not(unix))]
mod imp {
    use super::*;
    pub fn usable(_: &Repository, _: bool) -> bool {
        false
    }
    pub fn installed() -> bool {
        false
    }
    pub fn fetch(_: &str, _: &str, _: &[String], _: bool, _: bool, _: Option<Creds>, _: &Progress) -> Result<()> {
        err("Not available on this system.")
    }
    pub fn push(_: &str, _: &str, _: &[String], _: &Force, _: bool, _: Option<Creds>, _: &Progress) -> Result<()> {
        err("Not available on this system.")
    }
    pub fn clone(_: &str, _: &str, _: bool, _: Option<Creds>, _: &Progress) -> Result<()> {
        err("Not available on this system.")
    }
    pub fn submodules(_: &str, _: &[String], _: Option<Creds>, _: &Progress) -> Result<()> {
        err("Not available on this system.")
    }
    pub fn cancel(_: &str) -> bool {
        false
    }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use crate::ask;
    use std::io::Read;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    /// git is here and works. On a Mac without the developer tools,
    /// /usr/bin/git is a stand-in that opens an installer: don't run it.
    pub fn installed() -> bool {
        static GIT: OnceLock<bool> = OnceLock::new();
        *GIT.get_or_init(|| {
            // For trying out (and testing) what happens without git.
            if std::env::var_os("ARBOR_NO_GIT").is_some() {
                return false;
            }
            let runs = |cmd: &mut Command| cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
            if cfg!(target_os = "macos") && !runs(crate::platform::quiet_command("xcode-select").arg("-p")) {
                let elsewhere = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d != Path::new("/usr/bin") && d.join("git").is_file()));
                if !elsewhere {
                    return false;
                }
            }
            runs(crate::platform::quiet_command("git").arg("--version"))
        })
    }

    /// Whether to go through git in this repository. `quiet`: work nobody
    /// asked for (the automatic fetch). It doesn't use git where the
    /// repository's own config names programs to run: opening a folder
    /// someone handed you must not be enough to run what's in it.
    pub fn usable(repo: &Repository, quiet: bool) -> bool {
        installed() && !(quiet && names_programs(repo))
    }

    /// The repository's own config (not yours) sets up programs git would run.
    fn names_programs(repo: &Repository) -> bool {
        let Ok(cfg) = repo.config() else { return true };
        let Ok(mut entries) = cfg.entries(None) else { return true };
        while let Some(e) = entries.next() {
            let Ok(e) = e else { return true };
            if !matches!(e.level(), git2::ConfigLevel::Local | git2::ConfigLevel::Worktree) {
                continue;
            }
            let k = e.name().unwrap_or("").to_ascii_lowercase();
            let of_remote = k.starts_with("remote.") && [".uploadpack", ".receivepack", ".vcs", ".proxy"].iter().any(|s| k.ends_with(s));
            if matches!(k.as_str(), "core.sshcommand" | "core.askpass" | "core.gitproxy")
                || of_remote
                || (k.starts_with("credential.") && k.ends_with("helper"))
                || k.starts_with("protocol.")
                || (k.starts_with("url.") && k.contains("ext::"))
                || (k.ends_with(".url") && e.value().unwrap_or("").contains("::"))
            {
                return true;
            }
        }
        false
    }

    /// Commands at work: which repository, their process group, and whether
    /// the person stopped them.
    static WORKING: Mutex<Vec<(String, i32, Arc<AtomicBool>)>> = Mutex::new(Vec::new());

    /// Stop what's being transferred for a repository (or clone destination).
    pub fn cancel(repo_path: &str) -> bool {
        let list = WORKING.lock().unwrap_or_else(|e| e.into_inner());
        let mine: Vec<_> = list.iter().filter(|w| w.0 == repo_path).cloned().collect();
        drop(list);
        for (_, group, stopped) in &mine {
            stopped.store(true, Ordering::Relaxed);
            // SAFETY: a signal to the process group we started (see run).
            unsafe { libc::kill(-group, libc::SIGTERM) };
            let group = *group;
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                let going = WORKING.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|w| w.1 == group);
                if going {
                    unsafe { libc::kill(-group, libc::SIGKILL) };
                }
            });
        }
        !mine.is_empty()
    }

    struct Done {
        ok: bool,
        out: String,
        err: String,
    }

    fn git(dir: &Path) -> Command {
        let mut c = crate::platform::quiet_command("git");
        c.current_dir(dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            // Its messages are read below.
            .env("LC_ALL", if cfg!(target_os = "macos") { "en_US.UTF-8" } else { "C.UTF-8" })
            .env("LANGUAGE", "en");
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_PREFIX"] {
            c.env_remove(v);
        }
        c
    }

    /// Run a git command, reporting its progress, until it ends or is stopped.
    fn run(mut cmd: Command, repo_path: &str, progress: &Progress) -> Result<Done> {
        crate::platform::detach(&mut cmd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| Error::Msg(format!("Couldn't start git: {e}")))?;
        let stopped = Arc::new(AtomicBool::new(false));
        let group = child.id() as i32;
        WORKING.lock().unwrap_or_else(|e| e.into_inner()).push((repo_path.into(), group, stopped.clone()));
        let (tx, rx) = channel::<(bool, Vec<u8>)>();
        let pipes: [(bool, Box<dyn Read + Send>); 2] = [(false, Box::new(child.stdout.take().unwrap())), (true, Box::new(child.stderr.take().unwrap()))];
        for (is_err, mut pipe) in pipes {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut b = [0u8; 8192];
                while let Ok(n) = pipe.read(&mut b) {
                    if n == 0 || tx.send((is_err, b[..n].to_vec())).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let (mut out, mut errs, mut line) = (vec![], vec![], vec![]);
        let mut last = String::new();
        let mut ended: Option<Instant> = None;
        let mut status = None;
        loop {
            match rx.recv_timeout(Duration::from_millis(40)) {
                Ok((false, b)) => out.extend(b),
                Ok((true, b)) => {
                    for c in b {
                        if c != b'\r' && c != b'\n' {
                            line.push(c);
                            continue;
                        }
                        let text = String::from_utf8_lossy(&line).into_owned();
                        line.clear();
                        match phase(&text) {
                            Some(p) => {
                                if p != last {
                                    if let Some(report) = progress {
                                        report(p.clone());
                                    }
                                    last = p;
                                }
                            }
                            None if !text.trim().is_empty() => errs.push(text),
                            None => {}
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    if status.is_none() {
                        status = Some(child.wait()?);
                    }
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if status.is_none() {
                status = child.try_wait()?;
            }
            // Once git has ended, take what's left and go: a shared ssh
            // connection that stays open (ControlPersist) keeps the pipe
            // open with it, for minutes.
            if status.is_some() && ended.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(250) {
                break;
            }
        }
        WORKING.lock().unwrap_or_else(|e| e.into_inner()).retain(|w| w.1 != group);
        if !line.is_empty() {
            errs.push(String::from_utf8_lossy(&line).into_owned());
        }
        if stopped.load(Ordering::Relaxed) {
            return err("CANCELLED:Stopped.");
        }
        Ok(Done { ok: status.is_some_and(|s| s.success()), out: String::from_utf8_lossy(&out).into_owned(), err: errs.join("\n") })
    }

    /// Run a command that can ask for a passphrase or sign in to `url`.
    fn run_asking(mut cmd: Command, repo_path: &str, url: &str, quiet: bool, creds: Option<Creds>, progress: &Progress) -> Result<Done> {
        let job = ask::begin(repo_path, quiet, creds);
        job.prepare(&mut cmd, quiet);
        let done = run(cmd, repo_path, progress);
        let declined = job.declined();
        let refused = matches!(&done, Ok(d) if !d.ok && matches!(explain(&d.err, ""), Error::AuthRequired(_)));
        if refused || matches!(&done, Ok(d) if d.ok) {
            job.signed_in(url, !refused);
        }
        job.finish(matches!(&done, Ok(d) if d.ok));
        if declined && matches!(&done, Ok(d) if !d.ok) {
            return err("CANCELLED:Stopped.");
        }
        done
    }

    fn url_of(repo_path: &str, remote: &str, push: bool) -> String {
        let Ok(repo) = super::super::open(repo_path) else { return String::new() };
        let Ok(r) = repo.find_remote(remote) else { return String::new() };
        let own = if push { r.pushurl().ok().flatten().map(str::to_string) } else { None };
        own.or_else(|| r.url().ok().map(str::to_string)).unwrap_or_default()
    }

    /// `specs`: only these refs (and no tags); none: what the remote is set up to fetch.
    pub fn fetch(repo_path: &str, remote: &str, specs: &[String], prune: bool, quiet: bool, creds: Option<Creds>, progress: &Progress) -> Result<()> {
        let mut c = git(Path::new(repo_path));
        if quiet {
            // Nothing extra for work nobody asked for: no hooks, helpers
            // with windows of their own, submodules or tidying up.
            c.args(["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false", "-c", "credential.interactive=false", "-c", "gc.auto=0", "-c", "maintenance.auto=false"]);
        }
        c.args(["fetch", "--progress"]);
        if quiet {
            c.arg("--no-recurse-submodules");
        }
        if prune {
            c.arg("--prune");
        }
        if !specs.is_empty() {
            c.arg("--no-tags");
        }
        c.arg("--").arg(remote).args(specs);
        let done = run_asking(c, repo_path, &url_of(repo_path, remote, false), quiet, creds, progress)?;
        if done.ok {
            return Ok(());
        }
        Err(explain(&done.err, "The fetch"))
    }

    pub fn push(repo_path: &str, remote: &str, specs: &[String], force: &Force, skip_hooks: bool, creds: Option<Creds>, progress: &Progress) -> Result<()> {
        let mut c = git(Path::new(repo_path));
        c.args(["push", "--porcelain", "--progress"]);
        match force {
            Force::No => {}
            Force::Yes => {
                c.arg("--force");
            }
            Force::Lease { branch, expect } => {
                c.arg(format!("--force-with-lease={branch}:{}", expect.as_deref().unwrap_or("")));
            }
        }
        if skip_hooks {
            c.arg("--no-verify");
        }
        c.arg("--").arg(remote).args(specs);
        let done = run_asking(c, repo_path, &url_of(repo_path, remote, true), false, creds, progress)?;
        if done.ok {
            return Ok(());
        }
        // "To <url>" and a line per branch: "!\tsrc:dst\t[rejected] (fetch first)".
        let refused: Vec<(&str, &str)> = done
            .out
            .lines()
            .filter_map(|l| l.strip_prefix("!\t"))
            .map(|l| {
                let (names, why) = l.split_once('\t').unwrap_or((l, ""));
                (names.rsplit(':').next().unwrap_or(names).trim_start_matches("refs/heads/"), why)
            })
            .collect();
        if let Some((branch, why)) = refused.first() {
            let more = said(&done.err);
            if why.contains("stale info") {
                return err(format!("LEASE:{branch}"));
            }
            if why.contains("fetch first") || why.contains("non-fast-forward") {
                return err(format!("REJECTED:The remote has commits you don't have. Pull first, or force push. ({why})"));
            }
            if more.contains("checked out") || more.contains("denyCurrentBranch") {
                return err(format!("{branch} is checked out in the remote repository, which refuses pushes to it. Push to another branch, or make the remote a bare repository.\n\n{more}"));
            }
            let why = why.trim_start_matches("[remote rejected]").trim_start_matches("[rejected]").trim().trim_matches(['(', ')']);
            return err(format!("The server refused {branch}{}.{}", if why.is_empty() { String::new() } else { format!(": {why}") }, if more.is_empty() { String::new() } else { format!("\n\n{more}") }));
        }
        // It ended before talking to the server, without a reason of its own:
        // the pre-push hook said no.
        let repo = super::super::open(repo_path)?;
        let before_sending = !done.out.lines().any(|l| l.starts_with("To "));
        if !skip_hooks && before_sending && !done.err.contains("fatal:") && super::super::hooks::find(&repo, "pre-push").is_some() {
            let printed: Vec<&str> = done.err.lines().filter(|l| !l.starts_with("error: failed to push some refs")).collect();
            let text = [done.out.as_str(), &printed.join("\n")].join("\n");
            return err(format!("HOOK:pre-push:{}", super::super::hooks::printed(text.as_bytes())));
        }
        Err(explain(&done.err, "The push"))
    }

    pub fn clone(url: &str, dest: &str, submodules: bool, creds: Option<Creds>, progress: &Progress) -> Result<()> {
        let parent = Path::new(dest).parent().filter(|p| p.is_dir()).map(Path::to_path_buf).unwrap_or_else(std::env::temp_dir);
        let mut c = git(&parent);
        c.args(["clone", "--progress"]);
        if submodules {
            c.arg("--recurse-submodules");
        }
        c.arg("--").arg(url).arg(dest);
        let done = run_asking(c, dest, url, false, creds, progress)?;
        if done.ok {
            return Ok(());
        }
        Err(explain(&done.err, "Cloning"))
    }

    /// Clone and check out submodules, and the ones inside them.
    pub fn submodules(repo_path: &str, paths: &[String], creds: Option<Creds>, progress: &Progress) -> Result<()> {
        let mut c = git(Path::new(repo_path));
        c.args(["submodule", "update", "--init", "--recursive", "--progress", "--"]).args(paths);
        let done = run_asking(c, repo_path, "", false, creds, progress)?;
        if done.ok {
            return Ok(());
        }
        Err(explain(&done.err, "Updating the submodules"))
    }
}

pub use imp::{cancel, clone, fetch, installed, push, submodules, usable};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines() {
        assert_eq!(phase("Receiving objects:  40% (2/5), 1.20 MiB | 3.00 MiB/s").as_deref(), Some("Receiving objects 40%"));
        assert_eq!(phase("remote: Counting objects: 100% (5/5), done.").as_deref(), Some("Counting objects 100%"));
        assert_eq!(phase("Writing objects:   3% (1/33)").as_deref(), Some("Uploading objects 3%"));
        assert_eq!(phase("fatal: unable to access 'https://x/': 50% off"), None);
        assert_eq!(phase("remote: Enumerating objects: 5, done."), None);
    }

    #[test]
    fn failures_in_plain_words() {
        let msg = |t: &str| explain(t, "The fetch").to_string();
        let denied = msg("git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.");
        assert!(denied.starts_with("The server didn't accept your SSH key."), "{denied}");
        assert!(msg("ssh: Could not resolve hostname nope.invalid: Name or service not known\nfatal: Could not read from remote repository.").starts_with("Couldn't find the server"), "resolve");
        let wrong = "remote: Invalid username or token.\nfatal: Authentication failed for 'https://github.com/x/y.git/'";
        assert_eq!(msg(wrong), "AUTH_REQUIRED:Invalid username or token.\nAuthentication failed for 'https://github.com/x/y.git/'");
        let nobody_asked = "error: unable to read askpass response from '/run/x'\nfatal: could not read Username for 'https://github.com': terminal prompts disabled";
        assert_eq!(msg(nobody_asked), "AUTH_REQUIRED:https://github.com");
        assert!(msg("ERROR: Repository not found.\nfatal: Could not read from remote repository.").contains("no repository at that URL"));
        assert_eq!(msg("Receiving objects: done\nfatal: early EOF\nfatal: early EOF"), "The fetch failed.\n\nearly EOF");
        assert!(denied.ends_with("\n\ngit@github.com: Permission denied (publickey)."), "{denied}");
    }
}
