//! The `arbor` command: open a repository, or go straight to a file's
//! history, a branch or a view, from a terminal. When Arbor is already
//! running, the request goes to it (and it opens a tab) instead of starting
//! a second one: two would each save their own idea of the open tabs.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// What to show.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    /// The repository, or a folder in it. None: just come to the front.
    pub path: Option<String>,
    /// "changes", "history", "stashes", "review", "reflog" or "compare".
    pub view: Option<String>,
    /// A file in the repository, to show the history of.
    pub file: Option<String>,
    /// Show who wrote each line of `file`.
    pub blame: bool,
    /// A branch, tag or commit: whose history to show, or what to compare.
    pub rev: Option<String>,
    /// What to compare `rev` with (None: the current branch).
    pub base: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Parsed {
    Open(Request),
    Help,
    Version,
}

pub const HELP: &str = "\
Arbor, a Git client

Usage: arbor [<folder>]
       arbor [-C <folder>] <command> [<arguments>]

Without a command, opens the repository in <folder> (\"arbor .\" for the one
you're in), or Arbor as you left it. If Arbor is running, it opens a tab there.

Commands:
  changes                      What you've changed, and the commit message
  history [<branch>|<commit>]  The history, of everything or one branch
  history <file>               Every version of a file
  blame <file>                 Who last changed each line of a file
  compare <branch> [<other>]   What <branch> has that <other> doesn't
                               (<other>: the branch you're on, if left out)
  stashes                      Changes you've put aside
  branches                     Which branches are merged, stale or gone
  reflog                       Where HEAD has been; recover lost commits

Options:
  -C <folder>    Work in this folder instead of the current one
  -h, --help     Show this text
  -V, --version  Show Arbor's version
";

/// Make sense of the arguments (without the program's own name).
pub fn parse(args: &[String], cwd: &Path) -> Result<Parsed, String> {
    let mut dir = cwd.to_path_buf();
    let mut rest: Vec<&str> = vec![];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" | "help" if rest.is_empty() => return Ok(Parsed::Help),
            "-V" | "--version" if rest.is_empty() => return Ok(Parsed::Version),
            "-C" => dir = dir.join(it.next().ok_or("-C needs a folder after it.")?),
            "--" => {
                rest.extend(it.by_ref().map(String::as_str));
            }
            // Options meant for the toolkit or the desktop, not for us.
            o if o.starts_with('-') && o.len() > 1 => {}
            other => rest.push(other),
        }
    }
    let here = || Some(dir.to_string_lossy().into_owned());
    let view = |v: &str| Request { path: here(), view: Some(v.into()), ..Default::default() };
    let Some((first, more)) = rest.split_first() else {
        // Plain "arbor", or "arbor -C folder".
        return Ok(Parsed::Open(Request { path: if dir == cwd { None } else { here() }, ..Default::default() }));
    };
    let most = |n: usize| if more.len() > n { Err(format!("“{first}” takes {}.", if n == 0 { "nothing after it".to_string() } else { format!("at most {n} argument{}", if n == 1 { "" } else { "s" }) })) } else { Ok(()) };
    // A command wins over a folder of the same name, which can be written
    // as "arbor ./history".
    let request = match *first {
        "changes" | "status" | "working-copy" => most(0).map(|_| view("changes"))?,
        "stashes" => most(0).map(|_| view("stashes"))?,
        "branches" | "review" => most(0).map(|_| view("review"))?,
        "reflog" => most(0).map(|_| view("reflog"))?,
        "history" | "log" => {
            most(1)?;
            match more.first() {
                Some(what) if dir.join(what).is_file() => about_file(&dir, what, false)?,
                Some(what) => Request { rev: Some(what.to_string()), ..view("history") },
                None => view("history"),
            }
        }
        "blame" => {
            most(1)?;
            about_file(&dir, more.first().ok_or("Say which file: arbor blame <file>")?, true)?
        }
        "compare" => {
            most(2)?;
            let rev = more.first().ok_or("Say which branch: arbor compare <branch>")?;
            Request { rev: Some(rev.to_string()), base: more.get(1).map(|b| b.to_string()), ..view("compare") }
        }
        folder => {
            let full = dir.join(folder);
            if full.is_dir() {
                most(0)?;
                Request { path: Some(full.to_string_lossy().into_owned()), ..Default::default() }
            } else if full.is_file() {
                most(0)?;
                about_file(&dir, folder, false)?
            } else {
                return Err(format!("There's no folder or command called “{folder}”. See arbor --help."));
            }
        }
    };
    Ok(Parsed::Open(request))
}

/// The history (or blame) of a file: which repository it's in, and its name there.
fn about_file(dir: &Path, file: &str, blame: bool) -> Result<Request, String> {
    let full = dir.join(file);
    let inside = || -> Option<(String, String)> {
        let repo = git2::Repository::discover(full.parent()?).ok()?;
        // Compared by where they really are; the repository goes by the name
        // git has for it (on Windows, a "real" path is one few programs take).
        let (folder, root) = (full.parent()?.canonicalize().ok()?, repo.workdir()?.canonicalize().ok()?);
        let name = folder.join(full.file_name()?).strip_prefix(&root).ok()?.to_string_lossy().replace('\\', "/");
        Some((repo.workdir()?.to_string_lossy().trim_end_matches('/').to_string(), name))
    };
    let (root, name) = inside().ok_or_else(|| format!("{file} isn't in a Git repository."))?;
    Ok(Request { path: Some(root), file: Some(name), blame, ..Default::default() })
}

/// What this start was asked to show, for the UI once it's ready.
static ASKED: std::sync::Mutex<Option<Request>> = std::sync::Mutex::new(None);

pub fn asked() -> Option<Request> {
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|r| *r != Request::default())
}

/// Read the command line and act on it. Returns when Arbor should start its
/// window here; otherwise ends the process.
pub fn start() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_default();
    let request = match parse(&args, &cwd) {
        Ok(Parsed::Open(r)) => r,
        Ok(Parsed::Help) => {
            print!("{HELP}");
            std::process::exit(0);
        }
        Ok(Parsed::Version) => {
            println!("Arbor {}", env!("CARGO_PKG_VERSION"));
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("arbor: {e}");
            std::process::exit(2);
        }
    };
    #[cfg(unix)]
    {
        if instance::hand_over(&request) {
            std::process::exit(0);
        }
        // Asked for something from a terminal: give the prompt back, rather
        // than hold on to it (and quit when it's closed).
        if request != Request::default() && leave_terminal(&args) {
            std::process::exit(0);
        }
    }
    *ASKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(request);
}

/// Start again in the background, away from the terminal this one was
/// started in. False when it wasn't started in one.
#[cfg(unix)]
fn leave_terminal(args: &[String]) -> bool {
    use std::io::IsTerminal;
    use std::process::Stdio;
    const LEFT: &str = "ARBOR_LEFT_TERMINAL";
    if !std::io::stdin().is_terminal() || std::env::var_os(LEFT).is_some() {
        return false;
    }
    let Ok(me) = std::env::current_exe() else { return false };
    // Not quiet_command: this is Arbor again, which needs its own settings
    // (the snap's libraries) kept.
    let mut again = std::process::Command::new(me);
    again.args(args).env(LEFT, "1").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    crate::platform::detach(&mut again).spawn().is_ok()
}

/// One Arbor at a time (per person and settings folder): the first listens
/// on a private socket, and later ones hand it their request.
#[cfg(unix)]
pub mod instance {
    use super::Request;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::Duration;

    static LISTENER: Mutex<Option<UnixListener>> = Mutex::new(None);

    fn socket() -> Option<PathBuf> {
        use std::hash::{Hash, Hasher};
        let config = crate::git::config_dir()?;
        let dir = match dirs::runtime_dir().filter(|d| d.is_dir()) {
            Some(d) => d,
            None => {
                std::fs::create_dir_all(&config).ok()?;
                config.clone()
            }
        };
        let mut h = std::hash::DefaultHasher::new();
        config.hash(&mut h);
        // A build being worked on doesn't open its tabs in the installed one.
        let kind = if cfg!(debug_assertions) { "dev-" } else { "" };
        Some(dir.join(format!("arbor-{kind}{:08x}.sock", h.finish() as u32)))
    }

    /// Give the request to an Arbor that's running. True when it took it.
    /// Otherwise this one is the first, and listens from now on.
    pub fn hand_over(r: &Request) -> bool {
        let Some(path) = socket() else { return false };
        if let Ok(mut s) = UnixStream::connect(&path) {
            let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
            let mut line = serde_json::to_string(r).unwrap_or_default();
            line.push('\n');
            let mut reply = String::new();
            // No answer: it's on its way out. Start normally.
            if s.write_all(line.as_bytes()).is_ok() && BufReader::new(s).read_line(&mut reply).is_ok() && reply.trim() == "ok" {
                return true;
            }
        }
        let _ = std::fs::remove_file(&path);
        if let Ok(l) = UnixListener::bind(&path) {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            *LISTENER.lock().unwrap_or_else(|e| e.into_inner()) = Some(l);
        }
        false
    }

    /// Take requests from later starts, once there's a window to show them in.
    pub fn listen(show: impl Fn(Request) + Send + 'static) {
        let Some(l) = LISTENER.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        let _ = std::thread::Builder::new().name("instance".into()).spawn(move || {
            for s in l.incoming().flatten() {
                let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                let Ok(copy) = s.try_clone() else { continue };
                if BufReader::new(copy).read_line(&mut line).is_err() {
                    continue;
                }
                let Ok(r) = serde_json::from_str::<Request>(&line) else { continue };
                let mut s = s;
                let _ = s.write_all(b"ok\n");
                show(r);
            }
        });
    }

    /// Stop taking requests: Arbor is quitting.
    pub fn close() {
        if let Some(p) = socket() {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str], cwd: &Path) -> Result<Parsed, String> {
        parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), cwd)
    }
    fn open(args: &[&str], cwd: &Path) -> Request {
        match p(args, cwd).unwrap() {
            Parsed::Open(r) => r,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn understands_the_command_line() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        git2::Repository::init(&root).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        let here = root.to_string_lossy().into_owned();

        assert_eq!(open(&[], &root), Request::default());
        assert_eq!(open(&["."], &root).path.as_deref().map(Path::new), Some(root.join(".").as_path()));
        assert_eq!(open(&["-C", "src"], &root).path, Some(root.join("src").to_string_lossy().into_owned()));
        assert_eq!(open(&["status"], &root), Request { path: Some(here.clone()), view: Some("changes".into()), ..Default::default() });
        // A file, from the folder it's in: named as the repository knows it.
        let r = open(&["blame", "main.rs"], &root.join("src"));
        assert_eq!((r.file.as_deref(), r.blame), (Some("src/main.rs"), true));
        assert_eq!(Path::new(&r.path.unwrap()).canonicalize().unwrap(), root);
        let r = open(&["history", "src/main.rs"], &root);
        assert_eq!((r.file.as_deref(), r.blame, r.rev), (Some("src/main.rs"), false, None));
        let r = open(&["history", "feature/x"], &root);
        assert_eq!((r.view.as_deref(), r.rev.as_deref()), (Some("history"), Some("feature/x")));
        let r = open(&["compare", "topic", "main"], &root);
        assert_eq!((r.rev.as_deref(), r.base.as_deref()), (Some("topic"), Some("main")));

        assert_eq!(p(&["--help"], &root), Ok(Parsed::Help));
        assert_eq!(p(&["-V"], &root), Ok(Parsed::Version));
        assert!(p(&["nonsense"], &root).unwrap_err().contains("nonsense"));
        assert!(p(&["blame"], &root).is_err());
        assert!(p(&["blame", "nope.rs"], Path::new("/")).is_err());
        assert!(p(&["stashes", "x"], &root).is_err());
        // Options for the toolkit are left alone.
        assert_eq!(open(&["--display=:0"], &root), Request::default());
    }
}
