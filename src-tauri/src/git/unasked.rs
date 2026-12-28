//! Git commands Arbor runs by itself: to refresh, to show a file or a
//! commit, to fetch in the background.
//!
//! A repository's own config and hooks name programs that git starts. When
//! you commit, push or merge, that's what you asked for. Looking at a folder
//! someone handed you isn't: opening it mustn't run what it brought along.
//! Your own settings (global and system) are yours, and go on applying.

use git2::{ConfigLevel, Repository};
use std::process::{Command, Stdio};

/// What keeps git from starting the repository's hooks and file watcher.
pub const QUIET: [&str; 4] = ["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false"];

/// A git command in `repo` for work nobody asked for. None when there's no
/// git, or when even reading could start something: in a partial clone git
/// fetches what's missing, through whatever its config names.
pub fn command(repo: &Repository) -> Option<Command> {
    if crate::platform::git_stand_in() || (partial(repo) && names_transport(repo)) {
        return None;
    }
    let mut c = crate::platform::quiet_command("git");
    c.current_dir(repo.workdir().unwrap_or(repo.path())).env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null()).args(QUIET);
    Some(c)
}

/// Whether some setting in the repository's own config is `wanted` (called
/// with its name, in lower case, and value). True too when it can't be read.
fn own_setting(repo: &Repository, wanted: impl Fn(&str, &str) -> bool) -> bool {
    let Ok(cfg) = repo.config() else { return true };
    let Ok(mut entries) = cfg.entries(None) else { return true };
    while let Some(e) = entries.next() {
        let Ok(e) = e else { return true };
        if !matches!(e.level(), ConfigLevel::Local | ConfigLevel::Worktree) {
            continue;
        }
        let key = e.name().unwrap_or("").to_ascii_lowercase();
        // Files that only git would include (libgit2 doesn't know this
        // condition) could hold anything.
        if key.starts_with("includeif.hasconfig:") || wanted(&key, e.value().unwrap_or("")) {
            return true;
        }
    }
    false
}

/// The repository's own config names programs for talking to its remotes.
pub fn names_transport(repo: &Repository) -> bool {
    own_setting(repo, |k, v| {
        let of_remote = k.starts_with("remote.") && [".uploadpack", ".receivepack", ".vcs", ".proxy"].iter().any(|s| k.ends_with(s));
        matches!(k, "core.sshcommand" | "core.askpass" | "core.gitproxy" | "core.alternaterefscommand")
            || of_remote
            || (k.starts_with("credential.") && k.ends_with("helper"))
            || k.starts_with("protocol.")
            || (k.starts_with("url.") && k.contains("ext::"))
            || (k.ends_with(".url") && v.contains("::"))
    })
}

/// The repository's own config names programs that files go through on their
/// way in and out, other than Git LFS as `git lfs install --local` sets it up.
pub fn names_filters(repo: &Repository) -> bool {
    const LFS: &[&str] = &["git-lfs clean -- %f", "git-lfs smudge -- %f", "git-lfs smudge --skip -- %f", "git-lfs filter-process", "git-lfs filter-process --skip"];
    own_setting(repo, |k, v| {
        let filter = k.starts_with("filter.") && [".clean", ".smudge", ".process"].iter().any(|s| k.ends_with(s));
        (filter && !v.trim().is_empty() && !LFS.contains(&v.trim())) || k.starts_with("lfs.extension.") || k.starts_with("lfs.customtransfer.") || k == "lfs.standalonetransferagent"
    })
}

/// Objects can be missing, to be fetched when git needs them.
fn partial(repo: &Repository) -> bool {
    own_setting(repo, |k, v| k == "extensions.partialclone" || (k.starts_with("remote.") && k.ends_with(".promisor") && git2::Config::parse_bool(v).unwrap_or(true)))
}
