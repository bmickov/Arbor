//! The few things that differ between Linux, the BSDs, macOS and Windows:
//! opening files and terminals, and running commands without a console
//! window popping up on Windows, or with the snap's settings for its own
//! libraries left behind.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The snap's name when Arbor runs from its snap (snap/snapcraft.yaml).
pub fn snap_name() -> Option<String> {
    if cfg!(target_os = "linux") && std::env::var_os("SNAP").is_some_and(|s| !s.is_empty()) {
        let name = std::env::var("SNAP_INSTANCE_NAME").or_else(|_| std::env::var("SNAP_NAME")).unwrap_or_else(|_| "arbor".into());
        Some(name)
    } else {
        None
    }
}

/// The environment of the person's session, for programs Arbor starts.
///
/// The classic snap's launcher points GTK, WebKit and Mesa at the snap's own
/// modules and drivers (ARBOR_SNAP_ENV names the variables, ARBOR_HOST_<name>
/// keeps a value it replaced). Programs on the computer must not see those:
/// an editor, a terminal, pinentry or a credential helper would load
/// libraries built for another system and fail.
fn host_env() -> &'static [(String, Option<std::ffi::OsString>)] {
    static ENV: std::sync::OnceLock<Vec<(String, Option<std::ffi::OsString>)>> = std::sync::OnceLock::new();
    ENV.get_or_init(|| host_env_from(std::env::vars_os()))
}

fn host_env_from(vars: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>) -> Vec<(String, Option<std::ffi::OsString>)> {
    let vars: std::collections::HashMap<_, _> = vars.filter_map(|(k, v)| Some((k.into_string().ok()?, v))).collect();
    let Some(names) = vars.get("ARBOR_SNAP_ENV").and_then(|n| n.to_str()) else { return vec![] };
    let mut v: Vec<_> = names.split_whitespace().map(|n| (n.to_string(), vars.get(&format!("ARBOR_HOST_{n}")).cloned())).collect();
    v.push(("ARBOR_SNAP_ENV".into(), None));
    v.extend(vars.keys().filter(|k| k.starts_with("ARBOR_HOST_")).map(|k| (k.clone(), None)));
    v
}

/// Give a program Arbor starts the session's environment (see [`host_env`]).
fn host_command(cmd: &mut Command) -> &mut Command {
    for (k, v) in host_env() {
        match v {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        };
    }
    cmd
}

/// Read the launcher's record now, while the environment is as it set it.
pub fn init() {
    host_env();
}

/// A command that, on Windows, runs without flashing a console window.
pub fn quiet_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    host_command(&mut cmd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Run a command away from the terminal Arbor may have been started from:
/// something that asks on the terminal (ssh, a hook) would wait there for an
/// answer nobody knows it wants. It also gets a process group of its own, so
/// it can be stopped together with whatever it started.
pub fn detach(cmd: &mut Command) -> &mut Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is safe to call between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    cmd
}

/// The PATH of the person's terminal, for hooks. A program started from the
/// desktop doesn't have what the shell's own files add (nvm, pyenv,
/// Homebrew, ~/.cargo/bin…), so a hook that works in a terminal would fail
/// here with "npx: command not found". None when Arbor itself was started
/// from a terminal, or when the shell doesn't answer.
#[cfg(unix)]
fn terminal_path() -> Option<&'static std::ffi::OsStr> {
    static PATH: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        if std::env::var_os("TERM").is_some_and(|t| !t.is_empty() && t != "dumb") {
            return None;
        }
        let shell = std::env::var_os("SHELL").map(PathBuf::from).filter(|s| s.is_file())?;
        ask_shell(&shell, std::time::Duration::from_secs(5))
    })
    .as_deref()
}

/// Start a login shell the way a terminal does and have it print its PATH.
#[cfg(unix)]
fn ask_shell(shell: &Path, patience: std::time::Duration) -> Option<std::ffi::OsString> {
    use std::io::{Read, Seek, SeekFrom};
    use std::os::unix::ffi::OsStringExt;
    const MARK: &str = "--arbor-path--";
    let mut out = tempfile::tempfile().ok()?;
    let mut cmd = quiet_command(shell);
    cmd.args(["-l", "-i", "-c", &format!("echo {MARK}; printenv PATH; echo {MARK}")])
        .env("TERM", "dumb")
        .stdin(std::process::Stdio::null())
        .stdout(out.try_clone().ok()?)
        .stderr(std::process::Stdio::null());
    let mut child = detach(&mut cmd).spawn().ok()?;
    let started = std::time::Instant::now();
    while child.try_wait().ok()?.is_none() {
        if started.elapsed() > patience {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let mut bytes = vec![];
    out.seek(SeekFrom::Start(0)).ok()?;
    out.read_to_end(&mut bytes).ok()?;
    // Whatever the shell's files print comes before the first mark.
    let mark = MARK.as_bytes();
    let from = bytes.windows(mark.len()).position(|w| w == mark)? + mark.len();
    let len = bytes[from..].windows(mark.len()).position(|w| w == mark)?;
    let path: Vec<u8> = bytes[from..from + len].iter().copied().filter(|b| *b != b'\n' && *b != b'\r').collect();
    (!path.is_empty()).then(|| std::ffi::OsString::from_vec(path))
}

/// The PATH of the person's terminal, or our own where that's as good.
fn persons_path() -> Option<std::ffi::OsString> {
    #[cfg(unix)]
    if let Some(p) = terminal_path() {
        return Some(p.to_os_string());
    }
    std::env::var_os("PATH")
}

/// A program of the person's, by name (or path): where their terminal would
/// find it, or in the usual places for programs of one's own.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let file = |p: PathBuf| -> Option<PathBuf> {
        if cfg!(windows) && p.extension().is_none() {
            return ["exe", "cmd", "bat"].iter().map(|e| p.with_extension(e)).find(|p| p.is_file());
        }
        p.is_file().then_some(p)
    };
    if name.contains(['/', '\\']) {
        let home = dirs::home_dir().filter(|_| name.starts_with("~/"));
        return file(home.map_or_else(|| PathBuf::from(name), |h| h.join(&name[2..])));
    }
    let mut dirs: Vec<PathBuf> = persons_path().map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(h) = dirs::home_dir() {
        dirs.extend([".local/bin", "bin", ".claude/local", ".opencode/bin", ".bun/bin", ".npm-global/bin", ".cargo/bin"].map(|d| h.join(d)));
    }
    if cfg!(target_os = "macos") {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    dirs.into_iter().filter(|d| d.is_absolute()).find_map(|d| file(d.join(name)))
}

/// A command for a program of the person's, with what their terminal would
/// give it: many are scripts that look for others on the PATH (node, say).
pub fn person_command(program: &Path) -> Command {
    let mut c = quiet_command(program);
    let mut dirs: Vec<PathBuf> = persons_path().map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    // Where it was found, for what's installed beside it.
    if let Some(d) = program.parent().filter(|d| !dirs.iter().any(|x| x == d)) {
        dirs.push(d.to_path_buf());
    }
    if let Ok(p) = std::env::join_paths(dirs) {
        c.env("PATH", p);
    }
    detach(&mut c);
    c
}

/// Paths from libgit2 use forward slashes everywhere; Windows apps prefer
/// backslashes.
pub fn native_path(path: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(path.replace('/', "\\"))
    } else {
        PathBuf::from(path)
    }
}

/// The scheme of a link ("https" in "https://…", "mailto" in "mailto:…"):
/// anything that starts like a URI, the name before ":" longer than a drive
/// letter. None for a file path.
fn link_scheme(s: &str) -> Option<String> {
    let (scheme, _) = s.split_once(':')?;
    (scheme.len() > 1 && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))).then(|| scheme.to_ascii_lowercase())
}

/// Open a file or folder with the desktop's default application, or a link
/// in the browser. Links are passed on as they are: turning their slashes
/// into Windows path separators would break them.
///
/// Files come from repositories, which anyone can fill: a program or script
/// isn't "opened" (which would run it on Windows and some desktops), its
/// folder is, so running it stays a deliberate step. Only web and mail links
/// are opened, not other kinds that hand a link to some installed app.
pub fn open_path(path: &str) -> Result<(), String> {
    if let Some(scheme) = link_scheme(path) {
        if !matches!(scheme.as_str(), "http" | "https" | "mailto") {
            return Err(format!("Arbor only opens web and mail links, not {scheme}: links."));
        }
        return open_detached(Path::new(path)).map_err(|e| format!("Couldn't open {path}: {e}"));
    }
    let p = native_path(path);
    let target = match p.parent() {
        Some(dir) if runs_when_opened(&p) => dir.to_path_buf(),
        _ => p,
    };
    open_detached(&target).map_err(|e| format!("Couldn't open {path}: {e}"))
}

/// Hand a file, folder or link to the desktop. From the snap that's the
/// computer's xdg-open, started with the session's environment (see
/// [`host_env`]).
fn open_detached(target: &Path) -> std::io::Result<()> {
    if snap_name().is_none() {
        return open::that_detached(target);
    }
    let mut child = quiet_command("xdg-open")
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Opening this would run it rather than show it.
fn runs_when_opened(p: &Path) -> bool {
    const RUNNABLE: &[&str] = &[
        // Windows
        "exe", "com", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "msi", "msp", "msc", "scr", "pif",
        "lnk", "url", "hta", "cpl", "reg", "inf", "scf", "chm", "application", "appref-ms", "jar", "library-ms", "settingcontent-ms",
        // macOS
        "app", "command", "tool", "terminal", "workflow", "scpt", "applescript", "pkg", "mpkg", "webloc", "inetloc", "fileloc",
        // Linux and the BSDs
        "desktop", "appimage", "run", "sh", "bash", "zsh", "ksh", "csh", "fish", "py", "pl", "rb",
    ];
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if RUNNABLE.contains(&ext.as_str()) {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(m) = std::fs::metadata(p) {
            return m.is_file() && m.permissions().mode() & 0o111 != 0;
        }
    }
    false
}

/// Open a terminal window in `dir`.
pub fn open_terminal(dir: &str) -> Result<(), String> {
    let dir = native_path(dir);
    for mut cmd in terminal_candidates(&dir) {
        if cmd.spawn().is_ok() {
            return Ok(());
        }
    }
    Err("No terminal app was found.".into())
}

#[cfg(target_os = "macos")]
fn terminal_candidates(dir: &Path) -> Vec<Command> {
    // `open -a Terminal <dir>` opens a new Terminal window in that folder.
    let mut v = vec![];
    for app in ["iTerm", "Terminal"] {
        let mut c = Command::new("open");
        c.args(["-a", app]).arg(dir);
        v.push(c);
    }
    v
}

#[cfg(windows)]
fn terminal_candidates(dir: &Path) -> Vec<Command> {
    // Windows Terminal if installed, otherwise PowerShell or cmd in a new console.
    let mut wt = Command::new("wt.exe");
    wt.arg("-d").arg(dir);
    let mut ps = Command::new("cmd");
    ps.args(["/C", "start", "", "powershell", "-NoExit"]).current_dir(dir);
    let mut cmd = Command::new("cmd");
    cmd.args(["/C", "start", "", "cmd"]).current_dir(dir);
    vec![wt, ps, cmd]
}

#[cfg(not(any(target_os = "macos", windows)))]
fn terminal_candidates(dir: &Path) -> Vec<Command> {
    // Linux and the BSDs: try the common terminal emulators in turn.
    let candidates: [(&str, &[&str]); 11] = [
        ("x-terminal-emulator", &[]),
        ("gnome-terminal", &["--working-directory"]),
        ("konsole", &["--workdir"]),
        ("kgx", &["--working-directory"]),
        ("xfce4-terminal", &["--working-directory"]),
        ("mate-terminal", &["--working-directory"]),
        ("alacritty", &["--working-directory"]),
        ("kitty", &["--directory"]),
        ("wezterm", &["start", "--cwd"]),
        ("foot", &["--working-directory"]),
        ("xterm", &[]),
    ];
    candidates
        .iter()
        .map(|(bin, flags)| {
            let mut c = quiet_command(bin);
            c.current_dir(dir);
            if !flags.is_empty() {
                c.args(*flags).arg(dir);
            }
            c
        })
        .collect()
}

/// How to run a Git hook script. Unix runs the file itself; Windows has no
/// shebang support, so hooks go through the `sh` that ships with Git for
/// Windows, like `git commit` does there.
pub fn hook_command(hook: &Path) -> Result<Command, String> {
    #[cfg(windows)]
    {
        let ext = hook.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if matches!(ext.as_str(), "exe" | "bat" | "cmd") {
            return Ok(quiet_command(hook));
        }
        let sh = windows_sh().ok_or_else(|| {
            "This repository has Git hooks, which need Git for Windows (git-scm.com) to run. Install it, or remove the hook.".to_string()
        })?;
        let mut c = quiet_command(sh);
        c.arg(hook);
        Ok(c)
    }
    #[cfg(not(windows))]
    {
        let mut c = quiet_command(hook);
        if let Some(path) = terminal_path() {
            c.env("PATH", path);
        }
        detach(&mut c);
        Ok(c)
    }
}

/// `sh.exe` from Git for Windows: next to `git.exe` on the PATH
/// (`<Git>\cmd\git.exe` → `<Git>\bin\sh.exe`), or in the default install folders.
#[cfg(windows)]
fn windows_sh() -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = vec![];
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            if dir.join("sh.exe").is_file() {
                return Some(dir.join("sh.exe"));
            }
            if dir.join("git.exe").is_file() {
                if let Some(root) = dir.parent() {
                    roots.push(root.to_path_buf());
                }
            }
        }
    }
    for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(p) = std::env::var_os(var) {
            let base = PathBuf::from(p);
            roots.push(base.join("Git"));
            roots.push(base.join("Programs").join("Git"));
        }
    }
    roots.into_iter().map(|r| r.join("bin").join("sh.exe")).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_get_the_session_environment_back() {
        let os = |s: &str| std::ffi::OsString::from(s);
        let env = [
            ("ARBOR_SNAP_ENV", " GIO_MODULE_DIR XDG_DATA_DIRS GTK_MODULES"),
            ("GIO_MODULE_DIR", "/snap/arbor/current/gio"),
            ("XDG_DATA_DIRS", "/snap/arbor/current/usr/share:/usr/share"),
            ("ARBOR_HOST_XDG_DATA_DIRS", "/usr/share"),
            ("ARBOR_HOST_GTK_MODULES", "gail:atk-bridge"),
            ("HOME", "/home/me"),
        ];
        let mut got = host_env_from(env.iter().map(|(k, v)| (os(k), os(v))));
        got.sort();
        let mut want = vec![
            ("ARBOR_HOST_GTK_MODULES".to_string(), None),
            ("ARBOR_HOST_XDG_DATA_DIRS".to_string(), None),
            ("ARBOR_SNAP_ENV".to_string(), None),
            ("GIO_MODULE_DIR".to_string(), None),
            ("GTK_MODULES".to_string(), Some(os("gail:atk-bridge"))),
            ("XDG_DATA_DIRS".to_string(), Some(os("/usr/share"))),
        ];
        want.sort();
        assert_eq!(got, want);
        // Not from the classic snap: nothing changes.
        assert!(host_env_from([(os("HOME"), os("/home/me"))].into_iter()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn the_shell_says_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let shell = dir.path().join("shell");
        let script = |s: &str| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&shell, format!("#!/bin/sh\n{s}\n")).unwrap();
            std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let ask = || ask_shell(&shell, std::time::Duration::from_millis(1500));
        // A shell that greets first and adds to PATH ($4 is the command, after -l -i -c).
        script("echo Welcome; PATH=/opt/node/bin:/usr/bin:/bin; export PATH; eval \"$4\"");
        assert_eq!(ask().unwrap(), "/opt/node/bin:/usr/bin:/bin");
        script("exit 1");
        assert_eq!(ask(), None);
        script("sleep 30");
        assert_eq!(ask(), None);
    }

    #[test]
    fn native_paths() {
        let p = native_path("C:/Users/me/code/repo");
        if cfg!(windows) {
            assert_eq!(p, PathBuf::from(r"C:\Users\me\code\repo"));
        } else {
            assert_eq!(p, PathBuf::from("C:/Users/me/code/repo"));
        }
    }

    #[test]
    fn links_are_not_paths() {
        assert_eq!(link_scheme("https://github.com/o/r/pull/new/x").as_deref(), Some("https"));
        assert_eq!(link_scheme("mailto:someone@example.com").as_deref(), Some("mailto"));
        assert_eq!(link_scheme("C:/Users/me/repo"), None);
        assert_eq!(link_scheme("/home/me/repo"), None);
        assert_eq!(link_scheme("C://odd"), None);
        assert_eq!(link_scheme("/home/me/a:b.txt"), None);
    }

    #[test]
    fn programs_are_not_run_by_opening() {
        assert!(runs_when_opened(Path::new("setup.EXE")));
        assert!(runs_when_opened(Path::new("dir/run.bat")));
        assert!(runs_when_opened(Path::new("x/Arbor.desktop")));
        assert!(!runs_when_opened(Path::new("README.md")));
        assert!(!runs_when_opened(Path::new("/nonexistent/folder")));
        assert!(open_path("file:///etc/passwd").is_err());
        assert!(open_path("ms-msdt:/id x").is_err());
        assert!(open_path("javascript:alert(1)").is_err());
    }

    #[test]
    fn terminals_are_offered() {
        assert!(!terminal_candidates(Path::new(".")).is_empty());
    }
}
