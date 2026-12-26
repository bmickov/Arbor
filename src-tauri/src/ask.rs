//! Questions ssh and git ask while they talk to a server: the passphrase of a
//! key, whether to trust a server seen for the first time, a password.
//!
//! They'd ask on a terminal, which there isn't. Instead they run the program
//! named in SSH_ASKPASS / GIT_ASKPASS with the question and read the answer
//! from what it prints. Here that program is Arbor itself, started through a
//! link called "arbor-askpass": it passes the question over a private socket
//! to the running Arbor, which shows it in its window (or answers from what
//! was entered earlier) and sends the answer back.
//!
//! Answers are kept in memory until Arbor quits, and only when they worked.
//! Nothing is written to disk. A question from background work (the
//! automatic fetch) is never shown: it's declined, and the fetch fails quietly.

use crate::git::remote::Creds;
use serde::{Deserialize, Serialize};

/// The name of the link to this program that ssh and git run.
const HELPER: &str = "arbor-askpass";
const SOCKET: &str = "ARBOR_ASK_SOCKET";
const TOKEN: &str = "ARBOR_ASK_TOKEN";

/// A question for the person, as the UI gets it.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub id: u64,
    /// The repository (or clone destination) it's about.
    pub repo: String,
    /// "secret" (hidden text), "text", "trust" (a new server: yes or no),
    /// "confirm" (yes or no) or "notice" (nothing to answer: touch the key).
    pub kind: &'static str,
    /// ssh's or git's own words.
    pub prompt: String,
    /// The key file or server it's about, when the prompt names one.
    pub about: Option<String>,
    /// The last answer to this was wrong.
    pub again: bool,
}

#[derive(Serialize, Deserialize)]
struct Asked {
    token: String,
    prompt: String,
    /// SSH_ASKPASS_PROMPT: "", "confirm" or "none".
    hint: String,
    /// The process that asks. One git command can start several ssh (for
    /// submodules, Git LFS…): each asks once, and only again when the answer
    /// it got was wrong.
    asker: u32,
}

#[derive(Serialize, Deserialize)]
struct Answered {
    answer: Option<String>,
}

/// What kind of question a prompt is, and what it's about.
fn classify(prompt: &str, hint: &str) -> (&'static str, Option<String>) {
    let quoted = || prompt.split('\'').nth(1).map(str::to_string);
    let p = prompt.to_lowercase();
    if hint == "none" {
        return ("notice", None);
    }
    if p.contains("continue connecting") {
        // "The authenticity of host 'github.com (140.82.121.4)' can't be established."
        return ("trust", quoted());
    }
    if hint == "confirm" {
        return ("confirm", None);
    }
    if p.contains("passphrase for") {
        // "Enter passphrase for key '/home/me/.ssh/id_ed25519': ", older: "for /home/me/…: "
        let key = quoted().or_else(|| prompt.split("for ").nth(1).map(|s| s.trim_end_matches([':', ' ']).to_string()));
        return ("secret", key);
    }
    if p.trim_start().starts_with("username") {
        return ("text", quoted());
    }
    // "me@example.com's password: "
    ("secret", prompt.split_once("'s password").map(|(who, _)| who.trim().to_string()).or_else(quoted))
}

/// "https://github.com" out of git's "Password for 'https://me@github.com': ".
fn site(prompt: &str) -> Option<String> {
    let url = prompt.split('\'').nth(1)?;
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.rsplit_once('@').map(|(_, h)| h).unwrap_or(rest);
    Some(format!("{scheme}://{host}"))
}

#[cfg(unix)]
pub use unix::{answer, begin, helper, set_ui, Job};

#[cfg(unix)]
mod unix {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    /// One git command at work, and what it has asked.
    struct Work {
        repo: String,
        /// The key it uses, for a prompt that doesn't say which it asks about.
        key: Option<String>,
        quiet: bool,
        creds: Option<Creds>,
        /// Answers given in this command, by prompt: kept if it succeeds.
        given: HashMap<String, String>,
        /// Who asked what.
        asked: HashSet<(u32, String)>,
        /// The person closed a question without answering.
        declined: bool,
    }

    #[derive(Default)]
    struct Shared {
        work: Mutex<HashMap<String, Work>>,
        /// Answers that worked, by prompt.
        known: Mutex<HashMap<String, String>>,
        /// Sign-ins that worked, by site.
        sites: Mutex<HashMap<String, Creds>>,
        waiting: Mutex<HashMap<u64, Sender<Option<String>>>>,
    }

    type Ui = Box<dyn Fn(Event) + Send + Sync>;
    pub enum Event {
        Ask(Question),
        /// ssh stopped waiting for this one (it gave up, or was stopped).
        Done(u64),
    }

    static UI: OnceLock<Ui> = OnceLock::new();
    static NEXT: AtomicU64 = AtomicU64::new(1);

    fn shared() -> &'static Shared {
        static S: OnceLock<Shared> = OnceLock::new();
        S.get_or_init(Shared::default)
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Where questions are shown.
    pub fn set_ui(ui: impl Fn(Event) + Send + Sync + 'static) {
        let _ = UI.set(Box::new(ui));
    }

    /// The person's answer to a question (None: they closed it).
    pub fn answer(id: u64, answer: Option<String>) {
        if let Some(tx) = lock(&shared().waiting).remove(&id) {
            let _ = tx.send(answer);
        }
    }

    /// A random name, good enough to tell our own commands from anyone else's.
    fn token() -> Option<String> {
        let mut b = [0u8; 16];
        std::fs::File::open("/dev/urandom").ok()?.read_exact(&mut b).ok()?;
        Some(b.iter().map(|x| format!("{x:02x}")).collect())
    }

    /// The socket's folder (readable only by this user), with the link that
    /// ssh and git run. Made the first time it's needed.
    fn folder() -> Option<&'static std::path::Path> {
        static DIR: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
        DIR.get_or_init(|| {
            let make = |b: &std::path::Path| tempfile::Builder::new().prefix("arbor-").tempdir_in(b).ok();
            let runtime = dirs::runtime_dir().filter(|d| d.is_dir());
            let dir = runtime.and_then(|d| make(&d)).or_else(|| make(&std::env::temp_dir()))?.keep();
            let ready = (|| {
                std::os::unix::fs::symlink(std::env::current_exe()?, dir.join(HELPER))?;
                let listener = UnixListener::bind(dir.join("ask"))?;
                std::thread::Builder::new().name("ask".into()).spawn(move || {
                    for s in listener.incoming().flatten() {
                        std::thread::spawn(move || {
                            let _ = serve(s);
                        });
                    }
                })
            })();
            if ready.is_err() {
                let _ = std::fs::remove_dir_all(&dir);
                return None;
            }
            Some(dir)
        })
        .as_deref()
    }

    /// Remove the folder when Arbor quits.
    pub fn tidy() {
        if lock(&shared().work).is_empty() {
            if let Some(d) = STARTED.get().and_then(|_| folder()) {
                let _ = std::fs::remove_dir_all(d);
            }
        }
    }
    static STARTED: OnceLock<()> = OnceLock::new();

    /// A git command that may ask something. Ends when dropped.
    pub struct Job {
        token: Option<String>,
    }

    /// Get ready for a git command in `repo`. `quiet`: background work, whose
    /// questions are declined. `creds`: what the person just signed in with.
    pub fn begin(repo: &str, quiet: bool, creds: Option<Creds>) -> Job {
        let _ = STARTED.set(());
        let token = folder().and_then(|_| token());
        if let Some(t) = &token {
            lock(&shared().work).insert(t.clone(), Work { repo: repo.into(), key: None, quiet, creds, given: HashMap::new(), asked: HashSet::new(), declined: false });
        }
        Job { token }
    }

    impl Job {
        /// The key the command uses: ssh-keygen only says "Enter passphrase".
        pub fn with_key(self, path: &str) -> Job {
            if let Some(t) = &self.token {
                if let Some(w) = lock(&shared().work).get_mut(t) {
                    w.key = Some(path.into());
                }
            }
            self
        }

        /// Have the command ask through Arbor.
        pub fn prepare(&self, cmd: &mut std::process::Command, quiet: bool) {
            let (Some(token), Some(dir)) = (&self.token, folder()) else { return };
            let ours = dir.join(HELPER);
            cmd.env(SOCKET, dir.join("ask")).env(TOKEN, token).env("GIT_ASKPASS", &ours);
            // A session with its own (KDE's keeps passphrases in the wallet)
            // goes on using it, but not for work nobody asked for.
            let theirs = std::env::var_os("SSH_ASKPASS").map(std::path::PathBuf::from).filter(|p| p.is_file());
            cmd.env("SSH_ASKPASS", theirs.filter(|_| !quiet).unwrap_or(ours)).env("SSH_ASKPASS_REQUIRE", "force");
            if std::env::var_os("DISPLAY").is_none() {
                // OpenSSH before 8.4 only asks this way when there's a display.
                cmd.env("DISPLAY", ":0");
            }
        }

        /// The person closed a question instead of answering it.
        pub fn declined(&self) -> bool {
            self.token.as_ref().is_some_and(|t| lock(&shared().work).get(t).is_some_and(|w| w.declined))
        }

        /// How it went: answers that worked are remembered, others forgotten.
        pub fn finish(&self, worked: bool) {
            let Some(w) = self.token.as_ref().and_then(|t| lock(&shared().work).remove(t)) else { return };
            let mut known = lock(&shared().known);
            for (prompt, answer) in w.given {
                if worked {
                    known.insert(prompt, answer);
                } else {
                    known.remove(&prompt);
                }
            }
        }

        /// The sign-in for `site` worked, or didn't.
        pub fn signed_in(&self, url: &str, worked: bool) {
            let Some(site) = super::site(&format!("'{url}'")).map(|s| root(&s)) else { return };
            if !worked {
                lock(&shared().sites).remove(&site);
                return;
            }
            let creds = self.token.as_ref().and_then(|t| lock(&shared().work).get(t).and_then(|w| w.creds.clone()));
            if let Some(c) = creds {
                lock(&shared().sites).insert(site, c);
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            if let Some(t) = &self.token {
                lock(&shared().work).remove(t);
            }
        }
    }

    /// "https://host/some/path" → "https://host".
    fn root(url: &str) -> String {
        match url.split_once("://") {
            Some((s, rest)) => format!("{s}://{}", rest.split('/').next().unwrap_or("")),
            None => url.to_string(),
        }
    }

    /// Answer one question from ssh or git.
    fn serve(mut s: UnixStream) -> std::io::Result<()> {
        let mut line = String::new();
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        BufReader::new(s.try_clone()?).read_line(&mut line)?;
        let Ok(q) = serde_json::from_str::<Asked>(&line) else { return Ok(()) };
        let answer = decide(&q, &s);
        let mut out = serde_json::to_string(&Answered { answer }).unwrap_or_default();
        out.push('\n');
        s.write_all(out.as_bytes())
    }

    fn decide(q: &Asked, s: &UnixStream) -> Option<String> {
        let (kind, about) = super::classify(&q.prompt, &q.hint);
        let (repo, again, about, asked) = {
            let mut work = lock(&shared().work);
            let w = work.get_mut(&q.token)?;
            // git's own questions: a site's user name and password. The UI
            // asks for both at once and starts the command again with them.
            if let Some(site) = super::site(&q.prompt) {
                let c = w.creds.clone().or_else(|| lock(&shared().sites).get(&root(&site)).cloned())?;
                return Some(if kind == "text" { c.username } else { c.password });
            }
            let about = about.or_else(|| w.key.clone());
            // Answers are kept by question, and what it's about.
            let asked = format!("{}\n{}", q.prompt, about.as_deref().unwrap_or(""));
            let again = !w.asked.insert((q.asker, asked.clone()));
            if again {
                // What it got wasn't right.
                w.given.remove(&asked);
                lock(&shared().known).remove(&asked);
            } else {
                let known = w.given.get(&asked).cloned().or_else(|| lock(&shared().known).get(&asked).cloned());
                if let Some(a) = known {
                    w.given.insert(asked, a.clone());
                    return Some(a);
                }
            }
            if w.quiet {
                return None;
            }
            (w.repo.clone(), again, about, asked)
        };
        let ui = UI.get()?;
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = channel();
        lock(&shared().waiting).insert(id, tx);
        ui(Event::Ask(Question { id, repo, kind, prompt: q.prompt.trim().to_string(), about, again }));
        let answer = loop {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(a) => break a,
                Err(RecvTimeoutError::Disconnected) => break None,
                // ssh ended the helper: nobody is waiting for this any more.
                Err(RecvTimeoutError::Timeout) if hung_up(s) => {
                    lock(&shared().waiting).remove(&id);
                    ui(Event::Done(id));
                    return None;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        if let Some(w) = lock(&shared().work).get_mut(&q.token) {
            match &answer {
                Some(a) if kind == "secret" => {
                    w.given.insert(asked, a.clone());
                }
                None => w.declined = true,
                _ => {}
            }
        }
        answer
    }

    /// The other side closed the connection.
    fn hung_up(s: &UnixStream) -> bool {
        let mut b = [0u8; 1];
        if s.set_nonblocking(true).is_err() {
            return true;
        }
        let closed = matches!((&*s).read(&mut b), Ok(0));
        let _ = s.set_nonblocking(false);
        closed
    }

    /// When this program was started as the helper: ask the running Arbor,
    /// print its answer, and return the exit code. None: a normal start.
    pub fn helper() -> Option<i32> {
        let mut args = std::env::args_os();
        let me = std::path::PathBuf::from(args.next()?);
        if me.file_name()? != HELPER {
            return None;
        }
        let mut ask = || -> Option<String> {
            let q = Asked {
                token: std::env::var(TOKEN).ok()?,
                prompt: args.next()?.to_string_lossy().into_owned(),
                hint: std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default(),
                asker: std::os::unix::process::parent_id(),
            };
            let mut s = UnixStream::connect(std::env::var_os(SOCKET)?).ok()?;
            let mut line = serde_json::to_string(&q).ok()?;
            line.push('\n');
            s.write_all(line.as_bytes()).ok()?;
            let mut reply = String::new();
            BufReader::new(s).read_line(&mut reply).ok()?;
            serde_json::from_str::<Answered>(&reply).ok()?.answer
        };
        Some(match ask() {
            Some(a) => {
                println!("{a}");
                0
            }
            None => 1,
        })
    }
}

#[cfg(unix)]
pub use unix::{tidy, Event};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_are_told_apart() {
        let host = "The authenticity of host 'github.com (140.82.121.4)' can't be established.\nED25519 key fingerprint is SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU.\nThis key is not known by any other names.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(classify(host, ""), ("trust", Some("github.com (140.82.121.4)".into())));
        assert_eq!(classify("Enter passphrase for key '/home/me/.ssh/id_ed25519': ", ""), ("secret", Some("/home/me/.ssh/id_ed25519".into())));
        assert_eq!(classify("Enter passphrase for /home/me/.ssh/id_rsa: ", ""), ("secret", Some("/home/me/.ssh/id_rsa".into())));
        assert_eq!(classify("me@example.com's password: ", ""), ("secret", Some("me@example.com".into())));
        assert_eq!(classify("Confirm user presence for key ED25519-SK SHA256:abc", "none").0, "notice");
        assert_eq!(classify("Allow use of key x?", "confirm").0, "confirm");
        assert_eq!(classify("Username for 'https://github.com': ", ""), ("text", Some("https://github.com".into())));
    }

    #[test]
    fn sites_come_from_git_prompts() {
        assert_eq!(site("Password for 'https://me@github.com': ").as_deref(), Some("https://github.com"));
        assert_eq!(site("Username for 'http://localhost:3000/x.git': ").as_deref(), Some("http://localhost:3000/x.git"));
        assert_eq!(site("Enter passphrase for key '/home/me/.ssh/id_rsa': "), None);
    }
}
