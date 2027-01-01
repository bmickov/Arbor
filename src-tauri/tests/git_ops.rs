//! End-to-end tests of the git backend against throwaway repositories.
//! The `git` CLI is used to set up fixtures and to check results independently.

use arbor_lib::git::{self, diff::DiffSettings, patch::Selection, rebase::Step};
use std::path::Path;
use std::process::Command;

struct Repo {
    _dir: tempfile::TempDir,
    path: String,
}

/// A file as a fresh clone checked it out, with line endings made "\n".
/// A clone follows the machine's own git settings, and Git for Windows turns
/// on core.autocrlf system-wide, so there it writes "\r\n".
fn checked_out(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
}

/// Keep tests out of the real ~/.config/arbor.
fn isolate_config() {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let d = DIR.get_or_init(|| tempfile::tempdir().unwrap());
    unsafe { std::env::set_var("ARBOR_CONFIG_DIR", d.path()) };
}

impl Repo {
    fn new() -> Repo {
        isolate_config();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_string_lossy().to_string();
        let r = Repo { _dir: dir, path };
        r.git(&["init", "-q", "-b", "main"]);
        r.git(&["config", "user.name", "Test"]);
        r.git(&["config", "user.email", "test@example.com"]);
        r.git(&["config", "commit.gpgsign", "false"]);
        // Git for Windows defaults to converting line endings, which would
        // change the file contents these tests compare.
        r.git(&["config", "core.autocrlf", "false"]);
        r
    }
    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git").args(args).current_dir(&self.path).output().unwrap();
        assert!(out.status.success(), "git {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).to_string()
    }
    fn write(&self, name: &str, content: &str) {
        let p = Path::new(&self.path).join(name);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(p, content).unwrap();
    }
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(Path::new(&self.path).join(name)).unwrap()
    }
    fn commit_all(&self, msg: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", msg]);
    }
    fn staged_content(&self, name: &str) -> String {
        self.git(&["show", &format!(":{name}")])
    }
    fn subjects(&self) -> Vec<String> {
        self.git(&["log", "--format=%s"]).lines().map(|s| s.to_string()).collect()
    }
}

fn lines(n: usize) -> String {
    (1..=n).map(|i| format!("line {i}\n")).collect()
}

fn s() -> DiffSettings {
    DiffSettings::default()
}

/// Indexes of the changed lines in hunk `h` whose content contains `needle`.
fn pick(fd: &git::diff::FileDiff, h: usize, needles: &[&str]) -> Selection {
    let lines = fd.hunks[h]
        .lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.origin != ' ' && needles.iter().any(|n| l.content.contains(n)))
        .map(|(i, _)| i)
        .collect();
    Selection { hunk: h, lines }
}

#[test]
fn stage_single_lines_from_two_hunks() {
    let r = Repo::new();
    r.write("a.txt", &lines(30));
    r.commit_all("init");
    let mut content = lines(30).replace("line 3\n", "line 3 changed\n").replace("line 25\n", "line 25 changed\n");
    content = content.replace("line 10\n", "line 10\nnew after 10\n");
    content.push_str("tail\n");
    r.write("a.txt", &content);

    let fd = git::diff::unstaged_file(&r.path, "a.txt", s()).unwrap().unwrap();
    assert_eq!(fd.hunks.len(), 3, "hunks: {:#?}", fd.hunks.iter().map(|h| &h.header).collect::<Vec<_>>());
    // Stage only "new after 10" (hunk 1) and the "25 changed" replacement (both lines, hunk 2).
    let sel = vec![pick(&fd, 1, &["new after 10"]), pick(&fd, 2, &["line 25"])];
    git::patch::stage_lines(&r.path, "a.txt", &sel, s(), None).unwrap();

    let staged = r.staged_content("a.txt");
    assert!(staged.contains("new after 10"));
    assert!(staged.contains("line 25 changed"));
    assert!(!staged.contains("line 3 changed"), "line 3 must stay unstaged");
    assert!(!staged.contains("tail"), "tail must stay unstaged");
    // Working tree untouched.
    assert_eq!(r.read("a.txt"), content);
}

#[test]
fn stage_only_the_addition_half_of_a_replacement() {
    let r = Repo::new();
    r.write("a.txt", &lines(10));
    r.commit_all("init");
    r.write("a.txt", &lines(10).replace("line 5\n", "five\n"));
    let fd = git::diff::unstaged_file(&r.path, "a.txt", s()).unwrap().unwrap();
    // Select only "+five": the "-line 5" stays as context, so both exist.
    git::patch::stage_lines(&r.path, "a.txt", &[pick(&fd, 0, &["five"])], s(), None).unwrap();
    let staged = r.staged_content("a.txt");
    assert!(staged.contains("line 5\nfive\n"), "staged: {staged}");
}

#[test]
fn unstage_and_discard_lines() {
    let r = Repo::new();
    r.write("a.txt", &lines(20));
    r.commit_all("init");
    let changed = lines(20).replace("line 2\n", "two\n").replace("line 18\n", "eighteen\n");
    r.write("a.txt", &changed);
    r.git(&["add", "a.txt"]);

    let fd = git::diff::staged_file(&r.path, "a.txt", None, s()).unwrap().unwrap();
    assert_eq!(fd.hunks.len(), 2);
    git::patch::unstage_lines(&r.path, "a.txt", None, &[pick(&fd, 1, &["18", "eighteen"])], s(), None).unwrap();
    let staged = r.staged_content("a.txt");
    assert!(staged.contains("two") && staged.contains("line 18") && !staged.contains("eighteen"));

    // Now discard the unstaged "eighteen" change from the working tree.
    let fd = git::diff::unstaged_file(&r.path, "a.txt", s()).unwrap().unwrap();
    assert_eq!(fd.hunks.len(), 1);
    // Discard just the + line, keeping the - line: result restores "line 18".
    git::patch::discard_lines(&r.path, "a.txt", &[pick(&fd, 0, &["eighteen", "line 18"])], s(), None).unwrap();
    assert_eq!(r.read("a.txt"), lines(20).replace("line 2\n", "two\n"));

    // Undo the discard brings "eighteen" back.
    let label = git::undo::undo(&r.path).unwrap();
    assert!(label.starts_with("Discard"), "{label}");
    assert!(r.read("a.txt").contains("eighteen"));
}

#[test]
fn partial_stage_of_untracked_file() {
    let r = Repo::new();
    r.write("base.txt", "x\n");
    r.commit_all("init");
    r.write("new.txt", "keep\nskip\nkeep2\n");
    let fd = git::diff::unstaged_file(&r.path, "new.txt", s()).unwrap().unwrap();
    git::patch::stage_lines(&r.path, "new.txt", &[pick(&fd, 0, &["keep"])], s(), None).unwrap();
    assert_eq!(r.staged_content("new.txt"), "keep\nkeep2\n");
}

#[test]
fn no_newline_at_end_of_file() {
    let r = Repo::new();
    r.write("a.txt", "one\ntwo");
    r.commit_all("init");
    r.write("a.txt", "one\ntwo\nthree");
    let fd = git::diff::unstaged_file(&r.path, "a.txt", s()).unwrap().unwrap();
    let all: Vec<usize> = (0..fd.hunks[0].lines.len()).collect();
    git::patch::stage_lines(&r.path, "a.txt", &[Selection { hunk: 0, lines: all }], s(), None).unwrap();
    assert_eq!(r.staged_content("a.txt"), "one\ntwo\nthree");
}

#[test]
fn commit_and_undo_commit_keeps_changes_staged() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("init");
    r.write("a.txt", "b\n");
    git::patch::stage_files(&r.path, &["a.txt".into()]).unwrap();
    git::commit::commit(&r.path, "second", false, false).unwrap();
    assert_eq!(r.subjects(), vec!["second", "init"]);
    let label = git::undo::undo(&r.path).unwrap();
    assert_eq!(label, "Commit second");
    assert_eq!(r.subjects(), vec!["init"]);
    assert_eq!(r.staged_content("a.txt"), "b\n");
    // The stage before it is undoable too.
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.staged_content("a.txt"), "a\n");
}

#[test]
fn first_commit_can_be_undone() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    git::patch::stage_all(&r.path).unwrap();
    git::commit::commit(&r.path, "root", false, false).unwrap();
    git::undo::undo(&r.path).unwrap();
    let st = git::status::status(&r.path).unwrap();
    assert!(st.head.is_none());
    assert_eq!(st.staged.len(), 1);
}

#[test]
fn amend_and_undo() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("init");
    r.write("b.txt", "b\n");
    r.commit_all("tpyo");
    git::commit::commit(&r.path, "typo fixed", true, false).unwrap();
    assert_eq!(r.subjects(), vec!["typo fixed", "init"]);
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.subjects(), vec!["tpyo", "init"]);
}

#[test]
fn hooks_run_and_can_block() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("init");
    let hook = Path::new(&r.path).join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho 'lint failed' >&2\nexit 1\n").unwrap();
    // Unix needs the hook to be executable; Windows runs it through Git's sh.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    r.write("a.txt", "b\n");
    git::patch::stage_all(&r.path).unwrap();
    let e = git::commit::commit(&r.path, "x", false, false).unwrap_err().to_string();
    assert!(e.contains("lint failed"), "{e}");
    // Skipping hooks works.
    git::commit::commit(&r.path, "x", false, true).unwrap();
}

#[test]
fn interactive_rebase_reorder_squash_reword_drop() {
    let r = Repo::new();
    r.write("base.txt", "base\n");
    r.commit_all("base");
    for n in ["a", "b", "c", "d"] {
        r.write(&format!("{n}.txt"), &format!("{n}\n"));
        r.commit_all(n);
    }
    let ids: Vec<String> = r.git(&["log", "--format=%H", "--reverse"]).lines().map(|s| s.to_string()).collect();
    let (base, a, b, c, d) = (&ids[0], &ids[1], &ids[2], &ids[3], &ids[4]);
    let step = |o: &str, act: &str, m: Option<&str>| Step { oid: o.into(), action: act.into(), message: m.map(|s| s.into()) };
    let steps = vec![
        step(c, "pick", None),
        step(a, "reword", Some("A renamed")),
        step(b, "squash", None),
        step(d, "drop", None),
    ];
    git::rebase::interactive(&r.path, Some(base), &steps, "Rewrite history").unwrap();
    assert_eq!(r.subjects(), vec!["A renamed", "c", "base"]);
    let tip_msg = r.git(&["log", "-1", "--format=%B"]);
    assert!(tip_msg.contains("A renamed") && tip_msg.contains("\nb"), "{tip_msg}");
    assert!(!Path::new(&r.path).join("d.txt").exists(), "dropped commit's file is gone");
    assert!(Path::new(&r.path).join("b.txt").exists());
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.subjects(), vec!["d", "c", "b", "a", "base"]);
    assert!(Path::new(&r.path).join("d.txt").exists());
}

#[test]
fn rebase_pauses_on_conflicts_then_continues_skips_or_aborts() {
    let setup = || {
        let r = Repo::new();
        r.write("f.txt", "1\n");
        r.commit_all("one");
        r.write("f.txt", "2\n");
        r.commit_all("two");
        r.write("f.txt", "3\n");
        r.write("other.txt", "x\n");
        r.commit_all("three");
        let ids: Vec<String> = r.git(&["log", "--format=%H", "--reverse"]).lines().map(|s| s.to_string()).collect();
        r
            .git(&["rev-parse", "HEAD"]);
        (r, ids)
    };
    let swap = |ids: &[String]| vec![
        Step { oid: ids[2].clone(), action: "pick".into(), message: None },
        Step { oid: ids[1].clone(), action: "pick".into(), message: None },
    ];

    // Abort puts everything back.
    let (r, ids) = setup();
    let before = r.git(&["rev-parse", "HEAD"]);
    let out = git::rebase::interactive(&r.path, Some(&ids[0]), &swap(&ids), "Reorder").unwrap();
    assert_eq!(out.result, "conflicts");
    assert_eq!(out.conflicts, vec!["f.txt".to_string()]);
    let st = git::status::status(&r.path).unwrap();
    assert_eq!(st.state, "rebase");
    let info = st.paused_rebase.unwrap();
    assert_eq!((info.step, info.total, info.branch.as_deref()), (1, 2, Some("main")));
    // Nothing else can start meanwhile, and the branch hasn't moved.
    assert!(git::merge::merge(&r.path, "main", false).is_err());
    assert_eq!(r.git(&["rev-parse", "main"]), before);
    let f = git::conflict::conflict_file(&r.path, "f.txt").unwrap();
    assert_eq!(f.operation, "rebase");
    assert!(f.theirs_label.contains("three"), "{}", f.theirs_label);
    git::merge::abort(&r.path).unwrap();
    assert_eq!(r.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(r.git(&["symbolic-ref", "--short", "HEAD"]).trim(), "main");
    assert!(r.git(&["status", "--porcelain"]).trim().is_empty());
    assert_eq!(git::status::status(&r.path).unwrap().state, "clean");

    // Resolve each conflict and continue to the end.
    let (r, ids) = setup();
    git::rebase::interactive(&r.path, Some(&ids[0]), &swap(&ids), "Reorder").unwrap();
    git::conflict::resolve_with_content(&r.path, "f.txt", "3\n").unwrap();
    let out = git::rebase::continue_rebase(&r.path).unwrap();
    assert_eq!(out.result, "conflicts", "the second commit conflicts too");
    assert_eq!(git::status::status(&r.path).unwrap().paused_rebase.unwrap().step, 2);
    git::conflict::resolve_with_content(&r.path, "f.txt", "2 and 3\n").unwrap();
    let out = git::rebase::continue_rebase(&r.path).unwrap();
    assert_eq!(out.result, "rebased");
    assert_eq!(r.subjects(), vec!["two", "three", "one"]);
    assert_eq!(r.read("f.txt"), "2 and 3\n");
    assert_eq!(r.read("other.txt"), "x\n");
    assert_eq!(r.git(&["symbolic-ref", "--short", "HEAD"]).trim(), "main");
    assert!(r.git(&["status", "--porcelain"]).trim().is_empty());
    assert!(!Path::new(&r.path).join(".git/arbor-rebase.json").exists());
    // One undo returns to before the rebase.
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.subjects(), vec!["three", "two", "one"]);

    // Skip leaves the conflicting commit out.
    let (r, ids) = setup();
    git::rebase::interactive(&r.path, Some(&ids[0]), &swap(&ids), "Reorder").unwrap();
    let out = git::rebase::skip_rebase(&r.path).unwrap();
    assert_eq!(out.result, "rebased");
    assert_eq!(r.subjects(), vec!["two", "one"]);

    // A plain rebase onto another branch pauses the same way.
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "topic"]);
    r.write("f.txt", "topic\n");
    r.commit_all("topic change");
    r.git(&["checkout", "-q", "main"]);
    r.write("f.txt", "main\n");
    r.commit_all("main change");
    r.git(&["checkout", "-q", "topic"]);
    let out = git::rebase::rebase(&r.path, "main").unwrap();
    assert_eq!(out.result, "conflicts");
    assert!(git::conflict::conflict_file(&r.path, "f.txt").unwrap().ours_label.starts_with("main"));
    git::conflict::resolve_with_content(&r.path, "f.txt", "main + topic\n").unwrap();
    assert_eq!(git::rebase::continue_rebase(&r.path).unwrap().result, "rebased");
    assert_eq!(r.subjects(), vec!["topic change", "main change", "base"]);
    assert_eq!(r.git(&["symbolic-ref", "--short", "HEAD"]).trim(), "topic");
}

#[test]
fn cherry_pick_and_revert_pause_on_conflicts() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "side"]);
    r.write("f.txt", "side\n");
    r.git(&["add", "-A"]);
    r.git(&["-c", "user.name=Someone Else", "-c", "user.email=else@example.com", "commit", "-q", "-m", "side change"]);
    let side = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    r.git(&["checkout", "-q", "main"]);
    r.write("f.txt", "main\n");
    r.commit_all("main change");
    let before = r.git(&["rev-parse", "HEAD"]).trim().to_string();

    let out = git::commit::cherry_pick(&r.path, &side).unwrap();
    assert_eq!(out.conflicts, vec!["f.txt".to_string()]);
    assert_eq!(out.oid, before);
    assert_eq!(git::status::status(&r.path).unwrap().state, "cherrypick");
    // Abort (and undo) put it back.
    git::merge::abort(&r.path).unwrap();
    assert_eq!(git::status::status(&r.path).unwrap().state, "clean");
    assert!(r.git(&["status", "--porcelain"]).trim().is_empty());

    // Resolve and commit: one parent, the original author, git's message.
    git::commit::cherry_pick(&r.path, &side).unwrap();
    let st = git::status::status(&r.path).unwrap();
    assert!(st.merge_message.as_deref().unwrap_or("").starts_with("side change"));
    git::conflict::resolve_with_content(&r.path, "f.txt", "main and side\n").unwrap();
    git::commit::commit(&r.path, "side change", false, true).unwrap();
    assert_eq!(r.git(&["log", "-1", "--format=%an|%P"]).trim(), format!("Someone Else|{before}"));
    assert_eq!(git::status::status(&r.path).unwrap().state, "clean");

    // Revert of a commit later changes conflict with pauses too.
    r.write("f.txt", "later\n");
    r.commit_all("later");
    let out = git::commit::revert(&r.path, &before).unwrap();
    assert!(!out.conflicts.is_empty());
    assert_eq!(git::status::status(&r.path).unwrap().state, "revert");
    git::merge::abort(&r.path).unwrap();
    assert_eq!(r.subjects()[0], "later");
}

#[test]
fn merge_fast_forward_normal_and_conflict() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "feature"]);
    r.write("g.txt", "g\n");
    r.commit_all("feature work");
    r.git(&["checkout", "-q", "main"]);
    let m = git::merge::merge(&r.path, "feature", false).unwrap();
    assert_eq!(m.result, "fast-forward");
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.subjects(), vec!["base"]);

    r.write("h.txt", "h\n");
    r.commit_all("main work");
    let m = git::merge::merge(&r.path, "feature", false).unwrap();
    assert_eq!(m.result, "merged");
    assert_eq!(r.git(&["rev-list", "--parents", "-1", "HEAD"]).split_whitespace().count(), 3);
    assert_eq!(r.subjects()[0], "Merge branch 'feature'");

    // Conflict, then abort through undo.
    r.git(&["checkout", "-q", "-b", "c1"]);
    r.write("f.txt", "ours\n");
    r.commit_all("ours");
    r.git(&["checkout", "-q", "-b", "c2", "HEAD~1"]);
    r.write("f.txt", "theirs\n");
    r.commit_all("theirs");
    let m = git::merge::merge(&r.path, "c1", false).unwrap();
    assert_eq!(m.result, "conflicts");
    assert_eq!(m.conflicts, vec!["f.txt"]);
    let st = git::status::status(&r.path).unwrap();
    assert_eq!(st.state, "merge");
    assert_eq!(st.conflicted.len(), 1);
    git::patch::resolve_conflict(&r.path, "f.txt", "theirs").unwrap();
    assert_eq!(r.read("f.txt"), "ours\n");
    git::undo::undo(&r.path).unwrap();
    let st = git::status::status(&r.path).unwrap();
    assert_eq!(st.state, "clean");
    assert_eq!(r.read("f.txt"), "theirs\n");
}

#[test]
fn rebase_onto_branch() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "feature"]);
    r.write("g.txt", "g\n");
    r.commit_all("feature 1");
    r.write("g.txt", "g2\n");
    r.commit_all("feature 2");
    r.git(&["checkout", "-q", "main"]);
    r.write("h.txt", "h\n");
    r.commit_all("main 1");
    let out = git::rebase::rebase_branch(&r.path, "feature", "main").unwrap();
    assert_eq!(out.result, "rebased");
    assert_eq!(r.subjects(), vec!["feature 2", "feature 1", "main 1", "base"]);
    assert_eq!(r.git(&["rev-parse", "--abbrev-ref", "HEAD"]).trim(), "feature");
}

#[test]
fn stash_save_pop_drop_and_undo() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.write("f.txt", "wip\n");
    r.write("new.txt", "untracked\n");
    git::stash::save(&r.path, Some("my work"), true, false, false).unwrap();
    assert_eq!(r.read("f.txt"), "base\n");
    assert!(!Path::new(&r.path).join("new.txt").exists());
    let list = git::stash::list(&r.path).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].message, "my work");
    assert!(list[0].has_untracked);
    let files = git::diff::commit_files(&r.path, &list[0].oid).unwrap();
    assert!(files.iter().any(|f| f.path == "new.txt"), "untracked file listed in stash");

    // Undo "stash" brings the changes back.
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.read("f.txt"), "wip\n");
    assert!(git::stash::list(&r.path).unwrap().is_empty());

    git::stash::save(&r.path, Some("again"), true, false, false).unwrap();
    git::stash::drop(&r.path, 0).unwrap();
    assert!(git::stash::list(&r.path).unwrap().is_empty());
    git::undo::undo(&r.path).unwrap();
    let list = git::stash::list(&r.path).unwrap();
    assert_eq!(list.len(), 1, "dropped stash restored");
    assert_eq!(r.git(&["stash", "list"]).lines().count(), 1, "git sees it too");

    git::stash::pop(&r.path, 0, false).unwrap();
    assert_eq!(r.read("f.txt"), "wip\n");
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.read("f.txt"), "base\n");
    assert!(!Path::new(&r.path).join("new.txt").exists());
    assert_eq!(git::stash::list(&r.path).unwrap().len(), 1);
}

#[test]
fn branches_create_delete_rename_undo() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    git::branches::create_branch(&r.path, "topic", None, true).unwrap();
    assert_eq!(r.git(&["rev-parse", "--abbrev-ref", "HEAD"]).trim(), "topic");
    r.write("t.txt", "t\n");
    r.commit_all("topic work");
    git::branches::checkout_branch(&r.path, "main").unwrap();
    let e = git::branches::delete_branch(&r.path, "topic", false).unwrap_err().to_string();
    assert!(e.starts_with("NOT_MERGED:"), "{e}");
    git::branches::delete_branch(&r.path, "topic", true).unwrap();
    git::undo::undo(&r.path).unwrap();
    assert!(r.git(&["branch"]).contains("topic"));
    git::branches::rename_branch(&r.path, "topic", "renamed").unwrap();
    git::undo::undo(&r.path).unwrap();
    assert!(r.git(&["branch"]).contains("topic"));
    let refs = git::branches::refs(&r.path).unwrap();
    assert_eq!(refs.local.len(), 2);
    assert!(git::branches::create_branch(&r.path, "bad name", None, false).is_err());
}

#[test]
fn discard_untracked_and_undo() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.write("junk.txt", "precious\n");
    r.write("f.txt", "edited\n");
    git::patch::discard_files(&r.path, &["junk.txt".into(), "f.txt".into()]).unwrap();
    assert!(!Path::new(&r.path).join("junk.txt").exists());
    assert_eq!(r.read("f.txt"), "base\n");
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.read("junk.txt"), "precious\n");
    assert_eq!(r.read("f.txt"), "edited\n");
}

#[test]
fn cherry_pick_and_revert() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "other"]);
    r.write("o.txt", "o\n");
    r.commit_all("other change");
    let id = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    r.git(&["checkout", "-q", "main"]);
    git::commit::cherry_pick(&r.path, &id).unwrap();
    assert_eq!(r.subjects()[0], "other change");
    assert!(Path::new(&r.path).join("o.txt").exists());
    let head = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    git::commit::revert(&r.path, &head).unwrap();
    assert!(!Path::new(&r.path).join("o.txt").exists());
    assert!(r.subjects()[0].starts_with("Revert"));
}

#[test]
fn graph_lanes_for_a_merge() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "feature"]);
    r.write("g.txt", "g\n");
    r.commit_all("feature");
    r.git(&["checkout", "-q", "main"]);
    r.write("h.txt", "h\n");
    r.commit_all("main");
    r.git(&["merge", "-q", "--no-edit", "feature"]);
    let log = git::log::log(&r.path, "all", 100).unwrap();
    assert_eq!(log.rows.len(), 4);
    let merge = &log.rows[0];
    assert_eq!(merge.parents.len(), 2);
    assert!(merge.refs.iter().any(|l| l.kind == "head" && l.name == "main"));
    // The merge opens a second lane, which closes again at the base commit.
    assert_eq!(merge.graph.segs.iter().filter(|s| s[2] == 2).count(), 2);
    assert!(log.rows.iter().any(|row| row.graph.col == 1));
    let base = log.rows.last().unwrap();
    assert_eq!(base.graph.col, 0);
    // Somewhere above the base, lane 1 bends back into lane 0.
    assert!(log.rows.iter().any(|row| row.graph.segs.iter().any(|s| s[0] == 1 && s[1] == 0)));
}

#[test]
fn a_branch_keeps_its_colour_in_the_graph() {
    let r = Repo::new();
    // Dated commits, so their order in the log is known.
    let at = |t: i64, name: &str| {
        r.write(&format!("{name}.txt"), name);
        r.git(&["add", "-A"]);
        let ok = Command::new("git").args(["commit", "-q", "-m", name]).env("GIT_COMMITTER_DATE", format!("{t} +0000")).current_dir(&r.path).status().unwrap();
        assert!(ok.success());
    };
    at(1_700_000_000, "base");
    r.git(&["checkout", "-q", "-b", "fix"]);
    at(1_700_000_100, "fix one");
    r.git(&["checkout", "-q", "-b", "idea", "main"]);
    at(1_700_000_200, "idea one");
    r.git(&["checkout", "-q", "main"]);
    at(1_700_000_300, "main one");
    let colours = || -> std::collections::HashMap<String, u16> { git::log::log(&r.path, "all", 100).unwrap().rows.into_iter().map(|c| (c.summary, c.graph.color)).collect() };
    let before = colours();
    // The current branch is always the first colour, back to its start.
    assert_eq!((before["main one"], before["base"]), (0, 0));
    assert!(before["fix one"] != 0 && before["idea one"] != 0 && before["fix one"] != before["idea one"]);
    // Something newer on top moves nobody else's.
    r.git(&["checkout", "-q", "-b", "later", "main"]);
    at(1_700_000_400, "later one");
    r.git(&["checkout", "-q", "main"]);
    let after = colours();
    for name in ["fix one", "idea one", "main one", "base"] {
        assert_eq!(before[name], after[name], "{name}");
    }
    assert_ne!(after["later one"], 0);
    // Another branch checked out: that one's line is the current one now.
    r.git(&["checkout", "-q", "fix"]);
    let now = colours();
    assert_eq!((now["fix one"], now["base"]), (0, 0));
    assert_ne!(now["main one"], 0);
    assert_eq!(now["idea one"], before["idea one"]);
}

#[test]
fn which_branches_and_tags_have_a_commit() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("one");
    let rev = |name: &str| r.git(&["rev-parse", name]).trim().to_string();
    let one = rev("HEAD");
    r.git(&["branch", "before"]);
    r.write("a.txt", "b\n");
    r.commit_all("two");
    let two = rev("HEAD");
    r.git(&["tag", "-a", "v1", "-m", "first"]);
    r.git(&["checkout", "-q", "-b", "topic"]);
    r.write("t.txt", "t\n");
    r.commit_all("three");
    r.git(&["tag", "v2"]);
    r.git(&["checkout", "-q", "main"]);
    let names = |id: &str| -> Vec<String> {
        let c = git::log::contained_in(&r.path, id).unwrap();
        assert!(c.complete);
        c.refs.into_iter().map(|l| format!("{} {}", l.kind, l.name)).collect()
    };
    assert_eq!(names(&two), ["head main", "local topic", "tag v1", "tag v2"]);
    assert_eq!(names(&one), ["head main", "local before", "local topic", "tag v1", "tag v2"]);
    assert_eq!(names(&rev("topic")), ["local topic", "tag v2"]);
}

#[test]
fn file_history_follows_rename() {
    let r = Repo::new();
    r.write("old.txt", &lines(30));
    r.commit_all("create");
    r.write("old.txt", &lines(31));
    r.commit_all("edit");
    r.git(&["mv", "old.txt", "new.txt"]);
    r.commit_all("rename");
    let h = git::log::file_history(&r.path, "new.txt", 50).unwrap();
    let subjects: Vec<_> = h.iter().map(|e| e.commit.summary.as_str()).collect();
    assert_eq!(subjects, vec!["rename", "edit", "create"]);
    assert_eq!(h[2].path, "old.txt");
    let b = git::blame::blame(&r.path, "new.txt", None).unwrap();
    assert_eq!(b.lines.len(), 31);
    assert_eq!(b.hunks.iter().map(|h| h.count).sum::<usize>(), 31);
}

#[test]
fn push_and_pull_over_local_remote() {
    let remote = Repo::new();
    remote.git(&["config", "receive.denyCurrentBranch", "ignore"]);
    let bare = tempfile::tempdir().unwrap();
    let bare_path = bare.path().to_string_lossy().to_string();
    Command::new("git").args(["init", "-q", "--bare", "-b", "main", &bare_path]).output().unwrap();

    let a = Repo::new();
    a.write("f.txt", "1\n");
    a.commit_all("one");
    git::branches::add_remote(&a.path, "origin", &bare_path).unwrap();
    let pushed = git::remote::push(&a.path, None, None, false, false, true, false, None, None).unwrap();
    assert_eq!(pushed, "origin/main");
    let st = git::status::status(&a.path).unwrap();
    assert_eq!(st.upstream.as_deref(), Some("origin/main"));

    let dest = tempfile::tempdir().unwrap();
    let b_path = dest.path().join("b").to_string_lossy().to_string();
    git::repo::clone_repo(&bare_path, &b_path, false, None, None).unwrap();
    Command::new("git").args(["config", "user.name", "B"]).current_dir(&b_path).output().unwrap();
    Command::new("git").args(["config", "user.email", "b@example.com"]).current_dir(&b_path).output().unwrap();

    a.write("f.txt", "2\n");
    a.commit_all("two");
    git::remote::push(&a.path, None, None, false, false, false, false, None, None).unwrap();

    let p = git::remote::pull(&b_path, false, None, None).unwrap();
    assert_eq!(p.result, "fast-forward");
    assert_eq!(checked_out(&Path::new(&b_path).join("f.txt")), "2\n");

    // Diverge and get a rejected push.
    std::fs::write(Path::new(&b_path).join("g.txt"), "g\n").unwrap();
    git::patch::stage_all(&b_path).unwrap();
    git::commit::commit(&b_path, "from b", false, false).unwrap();
    a.write("f.txt", "3\n");
    a.commit_all("three");
    git::remote::push(&a.path, None, None, false, false, false, false, None, None).unwrap();
    let e = git::remote::push(&b_path, None, None, false, false, false, false, None, None).unwrap_err().to_string();
    assert!(e.starts_with("REJECTED:"), "{e}");
    let p = git::remote::pull(&b_path, true, None, None).unwrap();
    assert_eq!(p.result, "rebased");
    git::remote::push(&b_path, None, None, false, false, false, false, None, None).unwrap();
}

#[test]
fn library_scan_and_summaries() {
    isolate_config();
    let root = tempfile::tempdir().unwrap();
    let base = root.path();
    for (dir, dirty) in [("a", false), ("nested/b", true), ("nested/deeper/c", false)] {
        let p = base.join(dir);
        std::fs::create_dir_all(&p).unwrap();
        let run = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(&p).output().unwrap().status.success());
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "core.autocrlf", "false"]);
        run(&["config", "user.name", "T"]);
        run(&["config", "user.email", "t@example.com"]);
        std::fs::write(p.join("f.txt"), "x\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "first"]);
        if dirty {
            std::fs::write(p.join("g.txt"), "new\n").unwrap();
            std::fs::write(p.join("f.txt"), "y\n").unwrap();
        }
    }
    // Repos inside build output and hidden folders are skipped.
    std::fs::create_dir_all(base.join("node_modules/pkg/.git")).unwrap();
    let found = git::library::scan(&base.to_string_lossy(), 4).unwrap();
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found.iter().all(|p| !p.contains("node_modules")));
    // A folder that can't be read is an error, not "no repositories".
    let gone = git::library::scan(&base.join("missing").to_string_lossy(), 4).unwrap_err().to_string();
    assert!(gone.contains("doesn't exist"), "{gone}");
    // Repositories that are there but can't be opened are an error too.
    let broken = base.join("only-broken");
    std::fs::create_dir_all(broken.join("x/.git")).unwrap();
    let why = git::library::scan(&broken.to_string_lossy(), 4).unwrap_err().to_string();
    assert!(why.starts_with("Couldn't open the repository in"), "{why}");

    let mut paths = found.clone();
    paths.push(base.join("missing").to_string_lossy().to_string());
    let sums = git::library::summaries(&paths);
    assert_eq!(sums.len(), 4);
    let b = sums.iter().find(|s| s.path.ends_with("nested/b")).unwrap();
    assert!(b.ok);
    assert_eq!(b.changes, 2);
    assert_eq!(b.branch.as_deref(), Some("main"));
    assert_eq!(b.last_summary.as_deref(), Some("first"));
    let missing = sums.iter().find(|s| s.path.ends_with("missing")).unwrap();
    assert!(!missing.ok);
    assert_eq!(missing.error.as_deref(), Some("Folder not found"));
}

#[test]
fn conflicting_stash_pop_keeps_the_stash() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.write("f.txt", "stashed version\n");
    git::stash::save(&r.path, Some("mine"), false, false, true).unwrap();
    r.write("f.txt", "committed version\n");
    r.commit_all("other");
    let e = git::stash::pop(&r.path, 0, true).unwrap_err().to_string();
    assert!(e.contains("kept"), "{e}");
    assert_eq!(git::stash::list(&r.path).unwrap().len(), 1, "stash must survive a conflicted pop");
    // A clean pop still drops it.
    r.git(&["checkout", "-q", "-f", "HEAD"]);
    r.write("g.txt", "x\n");
    r.git(&["add", "g.txt"]);
    r.commit_all("g");
    git::stash::drop(&r.path, 0).unwrap();
    r.write("g.txt", "y\n");
    git::stash::save(&r.path, None, false, false, true).unwrap();
    git::stash::pop(&r.path, 0, true).unwrap();
    assert!(git::stash::list(&r.path).unwrap().is_empty());
    assert_eq!(r.read("g.txt"), "y\n");
}

#[test]
fn huge_diffs_are_returned_in_full() {
    let r = Repo::new();
    r.write("big.txt", &lines(150_000));
    r.commit_all("init");
    // Change every other line: 150k lines out, 75k in, all in one hunk.
    let changed: String = (1..=150_000).map(|i| if i % 2 == 0 { format!("changed {i}\n") } else { format!("line {i}\n") }).collect();
    r.write("big.txt", &changed);

    let fd = git::diff::unstaged_file(&r.path, "big.txt", s()).unwrap().unwrap();
    assert!(!fd.too_large);
    assert_eq!((fd.additions, fd.deletions), (75_000, 75_000));
    let total: usize = fd.hunks.iter().map(|h| h.lines.len()).sum();
    assert_eq!(total, 225_000);

    // The wire format is column-wise and round-trips to the same lines.
    let json = serde_json::to_value(&fd).unwrap();
    let h = &json["hunks"][0];
    let origins = h["origins"].as_str().unwrap();
    let text = h["text"].as_str().unwrap();
    assert_eq!(origins.len(), fd.hunks[0].lines.len());
    let decoded: Vec<&str> = text.split('\n').collect();
    assert_eq!(decoded.len(), origins.len());
    for (i, l) in fd.hunks[0].lines.iter().enumerate().step_by(997) {
        assert_eq!(decoded[i], l.content);
        assert_eq!(origins.as_bytes()[i] as char, l.origin);
    }
    assert!(h.get("lines").is_none(), "per-line objects must not be sent");

    // Staging a line deep inside the huge hunk still works.
    let deep = fd.hunks[0].lines.iter().position(|l| l.content == "changed 149998").unwrap();
    git::patch::stage_lines(&r.path, "big.txt", &[Selection { hunk: 0, lines: vec![deep] }], s(), None).unwrap();
    let staged = r.staged_content("big.txt");
    assert!(staged.contains("line 149998\nchanged 149998\n"), "only the addition half was staged");
}

#[test]
fn missing_newline_survives_the_wire_format() {
    let r = Repo::new();
    r.write("a.txt", "one\ntwo");
    r.commit_all("init");
    r.write("a.txt", "one\ntwo\nthree");
    let fd = git::diff::unstaged_file(&r.path, "a.txt", s()).unwrap().unwrap();
    let json = serde_json::to_value(&fd).unwrap();
    let h = &json["hunks"][0];
    assert_eq!(h["origins"], " -++");
    assert_eq!(h["text"], "one\ntwo\ntwo\nthree");
    assert_eq!(h["noNl"], serde_json::json!([1, 3]));
}

#[test]
fn large_diffs_are_held_back_until_asked_for() {
    let r = Repo::new();
    r.write("a.txt", "x\n");
    r.commit_all("init");
    r.write("a.txt", &lines(500));
    let capped = DiffSettings { max_lines: Some(100), ..Default::default() };

    let fd = git::diff::unstaged_file(&r.path, "a.txt", capped).unwrap().unwrap();
    assert!(fd.held_back && fd.hunks.is_empty());
    assert_eq!((fd.additions, fd.deletions), (500, 1), "counts are still filled in");

    // Asking without a cap (the "Show diff" button) returns the lines.
    let fd = git::diff::unstaged_file(&r.path, "a.txt", s()).unwrap().unwrap();
    assert!(!fd.held_back && fd.hunks[0].lines.len() == 501);

    // A cap above the change size changes nothing; 0 means no cap.
    let fd = git::diff::unstaged_file(&r.path, "a.txt", DiffSettings { max_lines: Some(1000), ..Default::default() }).unwrap().unwrap();
    assert!(!fd.held_back);
    let fd = git::diff::unstaged_file(&r.path, "a.txt", DiffSettings { max_lines: Some(0), ..Default::default() }).unwrap().unwrap();
    assert!(!fd.held_back);

    // Staging lines works regardless of the cap (it never holds back).
    git::patch::stage_lines(&r.path, "a.txt", &[Selection { hunk: 0, lines: vec![1] }], capped, None).unwrap();
    assert_eq!(r.staged_content("a.txt"), "x\nline 1\n");
}

#[test]
fn delete_several_branches_at_once_and_undo() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["branch", "merged-a"]);
    r.git(&["branch", "merged-b"]);
    r.git(&["checkout", "-q", "-b", "wip"]);
    r.write("f.txt", "wip\n");
    r.commit_all("unmerged work");
    r.git(&["checkout", "-q", "main"]);
    let branches = || r.git(&["branch", "--format=%(refname:short)"]).lines().map(String::from).collect::<Vec<_>>();
    let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();

    // An unmerged branch in the set: nothing is deleted, and it's named.
    let e = git::branches::delete_branches(&r.path, &names(&["merged-a", "wip", "merged-b"]), false).unwrap_err().to_string();
    assert_eq!(e, "NOT_MERGED:wip");
    assert_eq!(branches().len(), 4);

    // The checked-out branch is refused outright, even with force.
    assert!(git::branches::delete_branches(&r.path, &names(&["merged-a", "main"]), true).is_err());
    assert_eq!(branches().len(), 4);

    // Forced, all three go in one step.
    assert_eq!(git::branches::delete_branches(&r.path, &names(&["merged-a", "wip", "merged-b"]), true).unwrap(), 3);
    assert_eq!(branches(), vec!["main"]);

    // One undo brings all three back, at the same commits.
    let label = git::undo::undo(&r.path).unwrap();
    assert_eq!(label, "Delete 3 branches");
    assert_eq!(branches(), vec!["main", "merged-a", "merged-b", "wip"]);
    assert_eq!(r.git(&["log", "-1", "--format=%s", "wip"]).trim(), "unmerged work");
}

#[test]
fn delete_several_stashes_at_once_and_undo() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    for m in ["one", "two", "three", "four"] {
        r.write("f.txt", &format!("{m}\n"));
        git::stash::save(&r.path, Some(m), false, false, true).unwrap();
    }
    let messages = || git::stash::list(&r.path).unwrap().into_iter().map(|s| s.message).collect::<Vec<_>>();
    assert_eq!(messages(), vec!["four", "three", "two", "one"]);
    let list = git::stash::list(&r.path).unwrap();
    // Delete "three" and "one" (indexes 1 and 3) by id.
    let ids = vec![list[1].oid.clone(), list[3].oid.clone()];
    assert_eq!(git::stash::drop_many(&r.path, &ids).unwrap(), 2);
    assert_eq!(messages(), vec!["four", "two"]);

    // Deleting a stash that's already gone deletes nothing.
    assert!(git::stash::drop_many(&r.path, &[list[0].oid.clone(), list[1].oid.clone()]).is_err());
    assert_eq!(messages(), vec!["four", "two"]);

    // One undo restores both, keeping their order relative to each other.
    assert_eq!(git::undo::undo(&r.path).unwrap(), "Delete 2 stashes");
    assert_eq!(messages(), vec!["three", "one", "four", "two"]);
    assert_eq!(r.git(&["stash", "list"]).lines().count(), 4, "git sees them too");
}

#[test]
fn unmerged_check_and_single_delete_labels() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["branch", "done"]);
    r.git(&["checkout", "-q", "-b", "wip"]);
    r.write("f.txt", "wip\n");
    r.commit_all("unmerged");
    r.git(&["checkout", "-q", "main"]);
    let names = vec!["done".to_string(), "wip".to_string(), "missing".to_string()];
    assert_eq!(git::branches::unmerged(&r.path, &names).unwrap(), vec!["wip"]);

    git::branches::delete_branches(&r.path, &["done".to_string()], false).unwrap();
    assert_eq!(git::undo::undo(&r.path).unwrap(), "Delete branch done");

    r.write("f.txt", "x\n");
    git::stash::save(&r.path, Some("solo"), false, false, true).unwrap();
    let id = git::stash::list(&r.path).unwrap()[0].oid.clone();
    git::stash::drop_many(&r.path, &[id]).unwrap();
    assert_eq!(git::undo::undo(&r.path).unwrap(), "Delete stash \"solo\"");
    assert_eq!(git::stash::list(&r.path).unwrap().len(), 1);
}

#[test]
fn force_push_with_lease_protects_unfetched_commits() {
    let bare = tempfile::tempdir().unwrap();
    let bare_path = bare.path().to_string_lossy().to_string();
    Command::new("git").args(["init", "-q", "--bare", "-b", "main", &bare_path]).output().unwrap();
    let a = Repo::new();
    a.write("f.txt", "1\n");
    a.commit_all("one");
    git::branches::add_remote(&a.path, "origin", &bare_path).unwrap();
    git::remote::push(&a.path, None, None, false, false, true, false, None, None).unwrap();

    // B clones, then A pushes more work that B hasn't fetched.
    let dest = tempfile::tempdir().unwrap();
    let b_path = dest.path().join("b").to_string_lossy().to_string();
    git::repo::clone_repo(&bare_path, &b_path, false, None, None).unwrap();
    for (k, v) in [("user.name", "B"), ("user.email", "b@example.com"), ("core.autocrlf", "false")] {
        Command::new("git").args(["config", k, v]).current_dir(&b_path).output().unwrap();
    }
    a.write("f.txt", "2\n");
    a.commit_all("two from a");
    git::remote::push(&a.path, None, None, false, false, false, false, None, None).unwrap();

    // B rewrites history and force pushes with lease: refused, A's commit is safe.
    std::fs::write(Path::new(&b_path).join("f.txt"), "b\n").unwrap();
    git::patch::stage_all(&b_path).unwrap();
    git::commit::commit(&b_path, "b's version", true, false).unwrap();
    let e = git::remote::push(&b_path, None, None, true, true, false, false, None, None).unwrap_err().to_string();
    assert!(e.starts_with("LEASE:"), "{e}");
    let tip = |p: &str| Command::new("git").args(["log", "-1", "--format=%s", "main"]).current_dir(p).output().unwrap().stdout;
    assert_eq!(String::from_utf8_lossy(&tip(&bare_path)).trim(), "two from a");

    // After fetching (B has now seen A's commit), the lease holds and the force push goes through.
    git::remote::fetch(&b_path, None, false, None, None).unwrap();
    git::remote::push(&b_path, None, None, true, true, false, false, None, None).unwrap();
    assert_eq!(String::from_utf8_lossy(&tip(&bare_path)).trim(), "b's version");

    // A plain force push (no lease) overwrites regardless.
    a.write("f.txt", "3\n");
    a.commit_all("three from a");
    git::remote::push(&a.path, None, None, true, false, false, false, None, None).unwrap();
    assert_eq!(String::from_utf8_lossy(&tip(&bare_path)).trim(), "three from a");
}

#[test]
fn identity_per_repository_and_commit_template() {
    let r = Repo::new();
    // Repo::new sets a local identity.
    let id = git::identity::identity(&r.path).unwrap();
    assert_eq!((id.name.as_deref(), id.email.as_deref(), id.local), (Some("Test"), Some("test@example.com"), true));

    git::identity::set_identity(&r.path, Some(("Work Me", "me@work.example"))).unwrap();
    r.write("a.txt", "a\n");
    git::patch::stage_all(&r.path).unwrap();
    git::commit::commit(&r.path, "as work", false, false).unwrap();
    assert_eq!(r.git(&["log", "-1", "--format=%an <%ae>"]).trim(), "Work Me <me@work.example>");

    // Going back to the global identity removes the repository's own setting.
    git::identity::set_identity(&r.path, None).unwrap();
    assert!(!git::identity::identity(&r.path).unwrap().local);
    git::identity::set_identity(&r.path, None).unwrap(); // removing twice is fine

    assert!(git::identity::commit_template(&r.path).unwrap().is_none());
    r.write(".gitmessage", "feat: \n\nWhy:\n");
    r.git(&["config", "commit.template", ".gitmessage"]);
    assert_eq!(git::identity::commit_template(&r.path).unwrap().as_deref(), Some("feat: \n\nWhy:\n"));
}

#[test]
fn ignore_untrack_and_restore_files() {
    let r = Repo::new();
    r.write("keep.txt", "v1\n");
    r.write("secret.env", "TOKEN=1\n");
    r.commit_all("first");
    r.write("keep.txt", "v2\n");
    r.commit_all("second");

    // Ignore: appended once, undoable.
    assert!(git::files::ignore(&r.path, "*.log").unwrap());
    assert!(!git::files::ignore(&r.path, "*.log").unwrap());
    assert_eq!(r.read(".gitignore"), "*.log\n");
    git::undo::undo(&r.path).unwrap();
    assert!(!Path::new(&r.path).join(".gitignore").exists());

    // Stop tracking: gone from the index, still on disk; undo puts it back.
    git::files::untrack(&r.path, &["secret.env".to_string()]).unwrap();
    assert!(r.read("secret.env").contains("TOKEN"));
    assert!(r.git(&["ls-files"]).lines().all(|l| l != "secret.env"));
    git::undo::undo(&r.path).unwrap();
    assert!(r.git(&["ls-files"]).lines().any(|l| l == "secret.env"));

    // Restore the version from before the last commit, then undo it.
    git::files::restore_file(&r.path, "HEAD^", "keep.txt").unwrap();
    assert_eq!(r.read("keep.txt"), "v1\n");
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.read("keep.txt"), "v2\n");
    // A file that didn't exist at that commit is removed.
    r.write("new.txt", "n\n");
    r.commit_all("third");
    git::files::restore_file(&r.path, "HEAD^", "new.txt").unwrap();
    assert!(!Path::new(&r.path).join("new.txt").exists());
}

#[test]
fn patches_round_trip() {
    let r = Repo::new();
    r.write("a.txt", "one\ntwo\n");
    r.commit_all("base");
    r.write("a.txt", "one\nTWO\n");
    r.write("b.txt", "new file\n");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "Change two and add b", "-m", "Because reasons."]);
    let head = r.git(&["rev-parse", "HEAD"]).trim().to_string();

    // A commit as an email patch, applied to a copy that's one commit behind.
    let dir = tempfile::tempdir().unwrap();
    let patch = dir.path().join("change.patch").to_string_lossy().to_string();
    git::files::save_commit_patch(&r.path, &head, &patch).unwrap();
    let text = std::fs::read_to_string(&patch).unwrap();
    assert!(text.starts_with("From ") && text.contains("Subject: [PATCH] Change two and add b"), "{text}");
    r.git(&["reset", "-q", "--hard", "HEAD^"]);
    let applied = git::files::apply_patch(&r.path, &patch).unwrap();
    assert_eq!(applied.files, 2);
    assert_eq!(applied.subject.as_deref(), Some("Change two and add b"));
    assert_eq!(applied.body.as_deref(), Some("Because reasons."));
    assert_eq!(r.read("a.txt"), "one\nTWO\n");
    assert_eq!(r.read("b.txt"), "new file\n");

    // Undo puts the files back as they were.
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.read("a.txt"), "one\ntwo\n");
    assert!(!Path::new(&r.path).join("b.txt").exists());

    // Uncommitted changes (including a new file) as a plain patch.
    r.write("a.txt", "one\n2\n");
    r.write("c.txt", "c\n");
    let p2 = dir.path().join("wip.patch").to_string_lossy().to_string();
    assert_eq!(git::files::save_changes_patch(&r.path, false, &p2).unwrap(), 2);
    assert!(git::files::save_changes_patch(&r.path, true, &p2).is_err(), "nothing staged");
    git::files::save_changes_patch(&r.path, false, &p2).unwrap();
    r.git(&["checkout", "-q", "--", "a.txt"]);
    std::fs::remove_file(Path::new(&r.path).join("c.txt")).unwrap();
    let applied = git::files::apply_patch(&r.path, &p2).unwrap();
    assert!(applied.subject.is_none());
    assert_eq!(r.read("a.txt"), "one\n2\n");
    assert_eq!(r.read("c.txt"), "c\n");

    // A patch that doesn't fit changes nothing.
    r.write("a.txt", "completely different\n");
    std::fs::remove_file(Path::new(&r.path).join("c.txt")).unwrap();
    assert!(git::files::apply_patch(&r.path, &p2).is_err());
    assert_eq!(r.read("a.txt"), "completely different\n");
    assert!(!Path::new(&r.path).join("c.txt").exists());
}

#[test]
fn reflog_finds_commits_of_a_deleted_branch() {
    let r = Repo::new();
    r.write("f.txt", "1\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "experiment"]);
    r.write("f.txt", "2\n");
    r.commit_all("precious work");
    let lost = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    r.git(&["checkout", "-q", "main"]);
    r.git(&["branch", "-D", "experiment"]);

    let log = git::review::reflog(&r.path, "HEAD", 100).unwrap();
    let e = log.iter().find(|e| e.oid == lost).expect("the deleted branch's commit is in HEAD's reflog");
    assert!(e.lost, "nothing else points at it");
    assert_eq!(e.summary.as_deref(), Some("precious work"));
    assert!(!log[0].lost, "the current commit is on main");
    // Recovering it is just making a branch there.
    git::branches::create_branch(&r.path, "rescued", Some(&lost), false).unwrap();
    let log = git::review::reflog(&r.path, "HEAD", 100).unwrap();
    assert!(!log.iter().find(|e| e.oid == lost).unwrap().lost);
}

#[test]
fn branches_review_detects_merged_squashed_and_stale() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    // Merged normally.
    r.git(&["checkout", "-q", "-b", "merged"]);
    r.write("a.txt", "a\n");
    r.commit_all("a");
    r.git(&["checkout", "-q", "main"]);
    r.git(&["merge", "-q", "--no-ff", "-m", "merge a", "merged"]);
    // Squash-merged: its commits never reach main, but its changes do.
    r.git(&["checkout", "-q", "-b", "squashed"]);
    r.write("b.txt", "b1\n");
    r.commit_all("b1");
    r.write("b.txt", "b2\n");
    r.commit_all("b2");
    r.git(&["checkout", "-q", "main"]);
    r.git(&["merge", "-q", "--squash", "squashed"]);
    r.git(&["commit", "-q", "-m", "squash b"]);
    // Not merged.
    r.git(&["checkout", "-q", "-b", "wip"]);
    r.write("c.txt", "c\n");
    r.commit_all("c");
    r.git(&["checkout", "-q", "main"]);

    let rev = git::review::branches_review(&r.path, None).unwrap();
    assert_eq!(rev.base, "main");
    let row = |n: &str| rev.rows.iter().find(|x| x.name == n).unwrap();
    assert_eq!(row("merged").merged, "merged");
    assert_eq!(row("squashed").merged, "squashed");
    assert_eq!(row("wip").merged, "unmerged");
    assert_eq!((row("wip").ahead, row("wip").behind), (1, 0));
    assert!(row("main").is_base && row("main").is_head);
}

#[test]
fn squashed_branches_are_recognised_after_more_work_on_the_same_files() {
    let r = Repo::new();
    r.write("f.txt", &lines(20));
    r.write("old.txt", "old\n");
    r.commit_all("base");
    let work = |branch: &str, from: &str, to: &str| {
        r.git(&["checkout", "-q", "-b", branch, "main"]);
        r.write("f.txt", &r.read("f.txt").replace(from, to));
        r.commit_all(branch);
        r.git(&["checkout", "-q", "main"]);
    };
    work("top", "line 2\n", "TWO\n");
    work("other", "line 18\n", "EIGHTEEN\n");
    r.git(&["checkout", "-q", "-b", "cleanup", "main"]);
    r.git(&["rm", "-q", "old.txt"]);
    r.git(&["commit", "-q", "-m", "clean up"]);
    r.git(&["checkout", "-q", "main"]);
    r.git(&["merge", "-q", "--squash", "top"]);
    r.git(&["commit", "-q", "-m", "top, squashed"]);
    // The same file, changed again since, somewhere else and in place.
    r.write("f.txt", &r.read("f.txt").replace("line 10\n", "TEN\n"));
    r.commit_all("ten");
    let state = |n: &str| git::review::branches_review(&r.path, None).unwrap().rows.into_iter().find(|x| x.name == n).unwrap().merged;
    assert_eq!((state("top"), state("other"), state("cleanup")), ("squashed", "unmerged", "unmerged"));
    r.git(&["rm", "-q", "old.txt"]);
    r.git(&["commit", "-q", "-m", "clean up here too"]);
    assert_eq!(state("cleanup"), "squashed");
    // A branch that took main in along the way leaves it from there.
    r.git(&["checkout", "-q", "other"]);
    r.git(&["merge", "-q", "--no-edit", "main"]);
    r.git(&["checkout", "-q", "main"]);
    assert_eq!(state("other"), "unmerged");
    r.git(&["merge", "-q", "--squash", "other"]);
    r.git(&["commit", "-q", "-m", "other, squashed"]);
    assert_eq!(state("other"), "squashed");
    // The very lines changed again since: it was merged all the same. Also
    // when Arbor first looks at it now, or has seen it not merged before.
    r.write("f.txt", &r.read("f.txt").replace("TWO\n", "2\n").replace("EIGHTEEN\n", "18\n"));
    r.commit_all("numbers");
    assert_eq!((state("top"), state("other")), ("squashed", "squashed"));
    work("late", "line 5\n", "FIVE\n");
    work("never", "line 7\n", "SEVEN\n");
    r.git(&["merge", "-q", "--squash", "late"]);
    r.git(&["commit", "-q", "-m", "late, squashed"]);
    r.write("f.txt", &r.read("f.txt").replace("FIVE\n", "5\n").replace("line 7\n", "7\n"));
    r.commit_all("more numbers");
    assert_eq!((state("late"), state("never")), ("squashed", "unmerged"));
    r.write("g.txt", "g\n");
    r.commit_all("something else");
    assert_eq!((state("late"), state("never")), ("squashed", "unmerged"));
    // Work goes on on a branch that was merged.
    r.git(&["checkout", "-q", "late"]);
    r.write("late.txt", "more\n");
    r.commit_all("more on late");
    r.git(&["checkout", "-q", "main"]);
    assert_eq!(state("late"), "unmerged");
}

#[test]
fn quiet_branches_are_the_ones_done_with() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    let work = |branch: &str, file: &str| {
        r.git(&["checkout", "-q", "-b", branch, "main"]);
        r.write(file, branch);
        r.commit_all(branch);
        r.git(&["checkout", "-q", "main"]);
    };
    work("done", "a.txt");
    r.git(&["merge", "-q", "--no-ff", "-m", "merge", "done"]);
    work("squashed", "b.txt");
    r.git(&["merge", "-q", "--squash", "squashed"]);
    r.git(&["commit", "-q", "-m", "squash"]);
    work("develop", "c.txt");
    r.git(&["merge", "-q", "--no-ff", "-m", "merge", "develop"]);
    work("elsewhere", "d.txt");
    r.git(&["merge", "-q", "--no-ff", "-m", "merge", "elsewhere"]);
    let there = tempfile::tempdir().unwrap();
    r.git(&["worktree", "add", "-q", &there.path().join("w").to_string_lossy(), "elsewhere"]);
    work("wip", "e.txt");
    // Just made, for work still to come: the base has all of it, but it's
    // not done with. Also when the base has moved on since.
    r.git(&["branch", "ideas"]);
    r.write("f.txt", "more\n");
    r.commit_all("more");

    let quiet = |p: &str| {
        let mut q: Vec<_> = git::review::quiet_branches(p).unwrap().branches.into_iter().map(|b| (b.name, b.merged)).collect();
        q.sort();
        q
    };
    let some = |l: &[(&str, bool)]| l.iter().map(|(n, m)| (n.to_string(), *m)).collect::<Vec<_>>();
    assert_eq!(quiet(&r.path), some(&[("done", true), ("squashed", true), ("wip", false)]));
    let rev = git::review::branches_review(&r.path, None).unwrap();
    assert_eq!(rev.rows.iter().find(|x| x.name == "ideas").unwrap().merged, "new");
    // Looking leaves nothing behind in the repository.
    let loose = r.git(&["count-objects"]);
    r.git(&["checkout", "-q", "ideas"]);
    r.write("f.txt", "ideas\n");
    r.commit_all("ideas");
    let before = r.git(&["count-objects"]);
    assert_ne!(before, loose);
    r.git(&["checkout", "-q", "main"]);
    assert!(quiet(&r.path).contains(&("ideas".to_string(), false)));
    assert_eq!(r.git(&["count-objects"]), before);

    // Merged on the server and fetched, but not pulled yet.
    let dest = tempfile::tempdir().unwrap();
    let c = dest.path().join("c").to_string_lossy().to_string();
    git::repo::clone_repo(&r.path, &c, false, None, None).unwrap();
    let git_c = |args: &[&str]| assert!(Command::new("git").args(args).current_dir(&c).status().unwrap().success());
    git_c(&["checkout", "-q", "-b", "wip", "origin/wip"]);
    git_c(&["checkout", "-q", "main"]);
    assert_eq!(quiet(&c), some(&[("wip", false)]));
    r.git(&["merge", "-q", "--no-ff", "-m", "merge", "wip"]);
    git::remote::fetch(&c, None, false, None, None).unwrap();
    assert_eq!(quiet(&c), some(&[("wip", true)]));
}

#[test]
fn compare_two_branches() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "feature"]);
    r.write("f.txt", "feature\n");
    r.commit_all("feature 1");
    r.write("g.txt", "g\n");
    r.commit_all("feature 2");
    r.git(&["checkout", "-q", "main"]);
    r.write("h.txt", "h\n");
    r.commit_all("main moved on");

    let c = git::review::compare(&r.path, "main", "feature", false).unwrap();
    assert_eq!(c.ahead.iter().map(|x| x.summary.as_str()).collect::<Vec<_>>(), vec!["feature 2", "feature 1"]);
    assert_eq!(c.behind.iter().map(|x| x.summary.as_str()).collect::<Vec<_>>(), vec!["main moved on"]);
    // Files are what feature brings (since the merge base), not main's own change.
    let mut files: Vec<_> = c.files.iter().map(|f| f.path.as_str()).collect();
    files.sort();
    assert_eq!(files, vec!["f.txt", "g.txt"]);
    let d = git::review::compare_file(&r.path, "main", "feature", "f.txt", Default::default(), false).unwrap().unwrap();
    assert_eq!((d.additions, d.deletions), (1, 1));
    assert!(git::review::compare(&r.path, "main", "main", false).is_err());
    // Directly: main's own change counts too (as removed, going to feature).
    let c = git::review::compare(&r.path, "main", "feature", true).unwrap();
    let mut files: Vec<_> = c.files.iter().map(|f| (f.path.as_str(), f.status)).collect();
    files.sort();
    assert_eq!(files, vec![("f.txt", "modified"), ("g.txt", "added"), ("h.txt", "deleted")]);
}

#[test]
fn browse_and_export_zip() {
    let r = Repo::new();
    r.write("README.md", "hello\n");
    r.write("src/main.rs", "fn main() {}\n");
    r.commit_all("v1");
    r.write("src/main.rs", "fn main() { println!(\"v2\"); }\n");
    r.commit_all("v2");

    let files = git::tree::tree_at(&r.path, "HEAD^").unwrap();
    let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["README.md", "src/main.rs"]);
    assert_eq!(files[0].size, 6);
    let old = git::tree::file_content(&r.path, "HEAD^", "src/main.rs").unwrap();
    assert_eq!(old.text.as_deref(), Some("fn main() {}\n"));

    let dir = tempfile::tempdir().unwrap();
    let zip_path = dir.path().join("v1.zip").to_string_lossy().to_string();
    assert_eq!(git::tree::export_zip(&r.path, "HEAD^", &zip_path, "project-v1").unwrap(), 2);
    let out = Command::new("unzip").args(["-l", &zip_path]).output();
    if let Ok(out) = out {
        let list = String::from_utf8_lossy(&out.stdout);
        assert!(list.contains("project-v1/src/main.rs") && list.contains("project-v1/README.md"), "{list}");
        let content = Command::new("unzip").args(["-p", &zip_path, "project-v1/src/main.rs"]).output().unwrap().stdout;
        assert_eq!(String::from_utf8_lossy(&content), "fn main() {}\n");
    }
}

#[test]
fn conflict_wizard_reads_sides_and_saves_a_resolution() {
    let r = Repo::new();
    r.write("a.txt", "top\nshared\nbottom\n");
    r.write("gone.txt", "will be deleted\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "feature"]);
    r.write("a.txt", "top\ntheirs\nbottom\n");
    r.write("gone.txt", "changed on feature\n");
    r.commit_all("feature");
    r.git(&["checkout", "-q", "main"]);
    r.write("a.txt", "top\nmine\nbottom\n");
    std::fs::remove_file(Path::new(&r.path).join("gone.txt")).unwrap();
    r.commit_all("main");
    let m = git::merge::merge(&r.path, "feature", false).unwrap();
    assert_eq!(m.conflicts.len(), 2);

    let f = git::conflict::conflict_file(&r.path, "a.txt").unwrap();
    assert_eq!((f.ours_label.as_str(), f.theirs_label.as_str(), f.operation.as_str()), ("main", "feature", "merge"));
    assert!(f.has_base && f.has_ours && f.has_theirs && !f.binary);
    assert!(f.text.as_deref().unwrap().contains("<<<<<<< "));
    // The fresh merge carries the base in diff3 style.
    let merged = f.merged.unwrap();
    assert!(merged.contains("<<<<<<< main\nmine\n||||||| base\nshared\n=======\ntheirs\n>>>>>>> feature\n"), "{merged}");

    // A side that deleted the file is reported, with nothing to merge line by line.
    let g = git::conflict::conflict_file(&r.path, "gone.txt").unwrap();
    assert!(!g.has_ours && g.has_theirs && g.merged.is_none());

    // Markers left in are refused; a clean result is written and staged.
    assert!(git::conflict::resolve_with_content(&r.path, "a.txt", &merged).is_err());
    git::conflict::resolve_with_content(&r.path, "a.txt", "top\nmine\ntheirs\nbottom\n").unwrap();
    assert_eq!(r.read("a.txt"), "top\nmine\ntheirs\nbottom\n");
    assert_eq!(r.staged_content("a.txt"), "top\nmine\ntheirs\nbottom\n");
    assert!(git::conflict::conflict_file(&r.path, "a.txt").is_err());
    git::patch::resolve_conflict(&r.path, "gone.txt", "ours").unwrap();
    assert!(r.git(&["diff", "--name-only", "--diff-filter=U"]).trim().is_empty());
}

#[test]
fn conflict_wizard_handles_add_add_conflicts() {
    let r = Repo::new();
    r.write("x", "x\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "feature"]);
    r.write("new.txt", "one\ntheirs\n");
    r.commit_all("feature adds");
    r.git(&["checkout", "-q", "main"]);
    r.write("new.txt", "one\nmine\n");
    r.commit_all("main adds");
    git::merge::merge(&r.path, "feature", false).unwrap();
    let f = git::conflict::conflict_file(&r.path, "new.txt").unwrap();
    assert!(!f.has_base);
    let merged = f.merged.unwrap();
    assert!(merged.contains("<<<<<<< main") && merged.contains(">>>>>>> feature"), "{merged}");
}

fn have(program: &str, arg: &str) -> bool {
    Command::new(program).arg(arg).output().map(|o| o.status.success()).unwrap_or(false)
}

#[test]
fn ssh_signed_commits_and_verification() {
    if !have("ssh-keygen", "-V") && Command::new("ssh-keygen").arg("-?").output().is_err() {
        eprintln!("ssh-keygen isn't installed; skipping");
        return;
    }
    let r = Repo::new();
    let keys = tempfile::tempdir().unwrap();
    let key = keys.path().join("id_ed25519");
    let ok = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "test", "-f"]).arg(&key).status().unwrap();
    assert!(ok.success());
    let key_s = key.to_string_lossy().replace('\\', "/");

    // Use plain ssh-keygen whatever the machine's global git config says.
    r.git(&["config", "gpg.ssh.program", "ssh-keygen"]);
    let own = git2::Config::new().unwrap();
    let verify = |id: &str| git::sign::verify_with(&r.path, id, &own);
    r.write("a", "1\n");
    r.commit_all("unsigned");
    git::sign::set_settings(&r.path, true, "ssh", &key_s, false).unwrap();
    let st = git::sign::settings(&r.path).unwrap();
    assert!(st.enabled && st.format == "ssh" && st.scope == "local");

    r.write("a", "2\n");
    r.git(&["add", "a"]);
    let c = git::commit::commit_signed(&r.path, "signed", false, false, None).unwrap();
    assert!(r.git(&["cat-file", "commit", &c.oid]).contains("-----BEGIN SSH SIGNATURE-----"));
    assert_eq!(r.subjects()[0], "signed");
    // The reflog reads like git's.
    assert!(r.git(&["reflog", "-1", "--format=%gs"]).starts_with("commit: signed"));

    // Without an allowed signers file the signature is valid but the signer unknown.
    let v = verify(&c.oid).unwrap().unwrap();
    assert_eq!((v.format.as_str(), v.status.as_str()), ("ssh", "unverified"), "{v:?}");
    // With one, it's good and names the signer.
    let public = std::fs::read_to_string(keys.path().join("id_ed25519.pub")).unwrap();
    let allowed = keys.path().join("allowed");
    std::fs::write(&allowed, format!("test@example.com {}", public.trim())).unwrap();
    r.git(&["config", "gpg.ssh.allowedSignersFile", &allowed.to_string_lossy()]);
    let v = verify(&c.oid).unwrap().unwrap();
    assert_eq!(v.status, "good", "{v:?}");
    assert_eq!(v.signer.as_deref(), Some("test@example.com"));
    // Kept in the repository, and named from its top.
    std::fs::copy(&allowed, Path::new(&r.path).join(".signers")).unwrap();
    r.git(&["config", "gpg.ssh.allowedSignersFile", ".signers"]);
    assert_eq!(verify(&c.oid).unwrap().unwrap().status, "good");
    std::fs::remove_file(Path::new(&r.path).join(".signers")).unwrap();
    r.git(&["config", "gpg.ssh.allowedSignersFile", &allowed.to_string_lossy()]);
    // git agrees.
    r.git(&["verify-commit", &c.oid]);

    // An unsigned commit has nothing to verify; opting out per commit works.
    let first = r.git(&["rev-parse", "HEAD~1"]);
    assert!(verify(first.trim()).unwrap().is_none());
    r.write("a", "3\n");
    r.git(&["add", "a"]);
    let u = git::commit::commit_signed(&r.path, "not signed", false, false, Some(false)).unwrap();
    assert!(verify(&u.oid).unwrap().is_none());
    // Amending signs too, and keeps the author.
    let a = git::commit::commit_signed(&r.path, "amended", true, false, None).unwrap();
    assert_eq!(verify(&a.oid).unwrap().unwrap().status, "good");
    assert!(r.git(&["reflog", "-1", "--format=%gs"]).starts_with("commit (amend): amended"));
}

#[test]
fn gpg_signed_commits_and_verification() {
    if cfg!(windows) || !have("gpg", "--version") {
        eprintln!("gpg isn't available; skipping");
        return;
    }
    let r = Repo::new();
    let home = tempfile::tempdir().unwrap();
    // A wrapper keeps this test's keyring away from the real one without touching the environment.
    let wrapper = home.path().join("gpg.sh");
    std::fs::write(&wrapper, format!("#!/bin/sh\nexec gpg --homedir '{}' \"$@\"\n", home.path().display())).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let gen = Command::new(&wrapper)
        .args(["--batch", "--passphrase", "", "--quick-gen-key", "Test <test@example.com>", "ed25519", "sign", "never"])
        .output()
        .unwrap();
    assert!(gen.status.success(), "{}", String::from_utf8_lossy(&gen.stderr));
    r.git(&["config", "gpg.program", &wrapper.to_string_lossy()]);
    git::sign::set_settings(&r.path, true, "openpgp", "test@example.com", false).unwrap();
    // Verification only runs the program from your own settings: stand in for them.
    let own_file = home.path().join("own.gitconfig");
    std::fs::write(&own_file, format!("[gpg]\n\tprogram = {}\n", wrapper.display())).unwrap();
    let own = git2::Config::open(&own_file).unwrap();
    let verify = |id: &str| git::sign::verify_with(&r.path, id, &own);

    r.write("a", "1\n");
    r.git(&["add", "a"]);
    let c = git::commit::commit_signed(&r.path, "gpg signed", false, false, None).unwrap();
    assert!(r.git(&["cat-file", "commit", &c.oid]).contains("-----BEGIN PGP SIGNATURE-----"));
    let v = verify(&c.oid).unwrap().unwrap();
    // A freshly generated key is ultimately trusted.
    assert_eq!((v.format.as_str(), v.status.as_str()), ("openpgp", "good"), "{v:?}");
    assert_eq!(v.signer.as_deref(), Some("Test <test@example.com>"));
    r.git(&["verify-commit", &c.oid]);

    // A tampered commit (same signature, different content) is reported as bad.
    let raw = r.git(&["cat-file", "commit", &c.oid]).replace("gpg signed", "gpg signed!");
    let mut child = Command::new("git").args(["hash-object", "-t", "commit", "-w", "--stdin"]).current_dir(&r.path)
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    use std::io::Write;
    child.stdin.take().unwrap().write_all(raw.as_bytes()).unwrap();
    let forged = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    let v = verify(forged.trim()).unwrap().unwrap();
    assert_eq!(v.status, "bad", "{v:?}");

    // Merges and cherry-picks are signed as well.
    r.git(&["checkout", "-q", "-b", "side", "HEAD~0"]);
    r.write("b", "b\n");
    r.git(&["add", "b"]);
    let side = git::commit::commit_signed(&r.path, "side", false, false, Some(false)).unwrap();
    r.git(&["checkout", "-q", "main"]);
    let p = git::commit::cherry_pick(&r.path, &side.oid).unwrap();
    assert_eq!(verify(&p.oid).unwrap().unwrap().status, "good");

    // Without that, the repository's own program isn't run.
    let v = git::sign::verify(&r.path, &c.oid).unwrap().unwrap();
    assert_eq!(v.status, "error", "{v:?}");
    assert!(v.detail.starts_with("Not checked"), "{v:?}");
}

#[test]
fn worktrees_add_list_and_remove() {
    let r = Repo::new();
    r.write("a", "1\n");
    r.commit_all("first");
    r.git(&["branch", "existing"]);
    let parent = tempfile::tempdir().unwrap();
    let wt1 = parent.path().join("feature wt");
    let wt1_s = wt1.to_string_lossy().to_string();

    // A new branch from HEAD in a new folder.
    let made = git::worktree::add(&r.path, &wt1_s, "feature", true, None).unwrap();
    assert!(Path::new(&made).join("a").exists());
    assert_eq!(std::fs::read_to_string(Path::new(&made).join("a")).unwrap(), "1\n");
    // An existing branch, into an empty folder that already exists.
    let wt2 = parent.path().join("existing");
    std::fs::create_dir(&wt2).unwrap();
    git::worktree::add(&r.path, &wt2.to_string_lossy(), "existing", false, None).unwrap();
    // A branch can only be checked out once, and a busy folder is refused.
    assert!(git::worktree::add(&r.path, &parent.path().join("again").to_string_lossy(), "feature", false, None).is_err());
    assert!(git::worktree::add(&r.path, &wt1_s, "other", true, None).is_err());

    let list = git::worktree::list(&r.path).unwrap();
    assert_eq!(list.len(), 3);
    assert!(list[0].is_main && list[0].is_current && list[0].branch.as_deref() == Some("main"));
    let f = list.iter().find(|w| w.branch.as_deref() == Some("feature")).unwrap();
    assert!(!f.is_main && !f.is_current && f.name.is_some() && !f.missing);
    // git sees them too.
    assert!(r.git(&["worktree", "list"]).contains("[feature]"));

    // Listing from inside a linked worktree shows the same set, with it current.
    let inside = git::worktree::list(&made).unwrap();
    assert_eq!(inside.len(), 3);
    assert!(inside.iter().any(|w| w.is_current && w.branch.as_deref() == Some("feature")));
    assert!(inside[0].is_main && !inside[0].is_current);

    // Uncommitted changes block removal unless forced; the branch survives.
    std::fs::write(Path::new(&made).join("a"), "changed\n").unwrap();
    let name = f.name.clone().unwrap();
    let e = git::worktree::remove(&r.path, &name, false).unwrap_err().to_string();
    assert!(e.starts_with("DIRTY:"), "{e}");
    git::worktree::remove(&r.path, &name, true).unwrap();
    assert!(!wt1.exists());
    assert_eq!(git::worktree::list(&r.path).unwrap().len(), 2);
    r.git(&["rev-parse", "--verify", "feature"]);

    // A worktree whose folder was deleted by hand is pruned.
    std::fs::remove_dir_all(&wt2).unwrap();
    assert!(git::worktree::list(&r.path).unwrap().iter().any(|w| w.missing));
    assert_eq!(git::worktree::prune(&r.path).unwrap(), 1);
    assert_eq!(git::worktree::list(&r.path).unwrap().len(), 1);
}

#[test]
fn submodules_list_and_update() {
    let lib = Repo::new();
    lib.write("lib.txt", "v1\n");
    lib.commit_all("lib v1");
    let r = Repo::new();
    r.write("app", "app\n");
    r.commit_all("app");
    r.git(&["-c", "protocol.file.allow=always", "submodule", "add", "-q", &lib.path, "vendor/lib"]);
    r.commit_all("add lib");

    let subs = git::worktree::submodules(&r.path).unwrap();
    assert_eq!(subs.len(), 1);
    assert_eq!((subs[0].path.as_str(), subs[0].state.as_str()), ("vendor/lib", "ok"));
    assert_eq!(subs[0].url.as_deref(), Some(lib.path.as_str()));

    // A fresh clone has it uninitialized; updating clones and checks it out.
    let dest = tempfile::tempdir().unwrap();
    let clone = dest.path().join("c");
    Command::new("git").args(["clone", "-q"]).arg(&r.path).arg(&clone).status().unwrap();
    let c = clone.to_string_lossy().to_string();
    assert_eq!(git::worktree::submodules(&c).unwrap()[0].state, "uninitialized");
    assert_eq!(git::worktree::update_submodules(&c, &[], None, None).unwrap(), 1);
    assert_eq!(checked_out(&clone.join("vendor/lib/lib.txt")), "v1\n");
    assert_eq!(git::worktree::submodules(&c).unwrap()[0].state, "ok");

    // New commits in the submodule's folder show as moved; update puts it back.
    let sub = clone.join("vendor/lib");
    Command::new("git").args(["-c", "user.name=T", "-c", "user.email=t@e", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "local"]).current_dir(&sub).status().unwrap();
    assert_eq!(git::worktree::submodules(&c).unwrap()[0].state, "moved");
    git::worktree::update_submodules(&c, &["vendor/lib".to_string()], None, None).unwrap();
    assert_eq!(git::worktree::submodules(&c).unwrap()[0].state, "ok");
    // Changed files inside block updating it.
    std::fs::write(sub.join("lib.txt"), "edited\n").unwrap();
    assert_eq!(git::worktree::submodules(&c).unwrap()[0].state, "dirty");
    assert!(git::worktree::update_submodules(&c, &["vendor/lib".to_string()], None, None).is_err());
}

#[test]
fn partial_stash_and_history_filters() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.write("src/b.txt", "b\n");
    r.commit_all("first");
    // Only the chosen file is stashed, under the given name.
    r.write("a.txt", "a2\n");
    r.write("src/b.txt", "b2\n");
    r.write("new.txt", "untracked\n");
    r.write("staged.txt", "staged\n");
    r.git(&["add", "staged.txt"]);
    git::stash::save_paths(&r.path, Some("just a"), false, false, false, &["a.txt".to_string()]).unwrap();
    assert_eq!(r.read("a.txt"), "a\n");
    assert_eq!(r.read("src/b.txt"), "b2\n");
    // Other changes stay exactly as they were: untracked, and staged.
    assert_eq!(r.read("new.txt"), "untracked\n");
    assert_eq!(r.staged_content("staged.txt"), "staged\n");
    let list = git::stash::list(&r.path).unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].message.contains("just a"), "{}", list[0].message);
    assert!(r.git(&["log", "-1", "--format=%s", "stash@{0}"]).contains("On main: just a"));
    assert_eq!(r.git(&["stash", "list"]).lines().count(), 1);
    git::stash::pop(&r.path, 0, false).unwrap();
    assert_eq!(r.read("a.txt"), "a2\n");
    // Applying while something else is staged works, and that stays staged.
    assert_eq!(r.staged_content("staged.txt"), "staged\n");
    assert_eq!(r.read("src/b.txt"), "b2\n");
    r.git(&["reset", "-q", "--hard"]);
    r.git(&["clean", "-fdq"]);

    // History to search.
    r.write("src/b.txt", "needle here\n");
    r.commit_all("add the needle");
    r.write("a.txt", "unrelated\n");
    r.git(&["add", "-A"]);
    r.git(&["-c", "user.name=Ana", "-c", "user.email=ana@example.org", "commit", "-q", "-m", "ana's change", "--date=2020-01-02T00:00:00"]);
    r.write("src/b.txt", "gone\n");
    r.commit_all("remove the needle");
    let subjects = |f: git::log::LogFilter| -> Vec<String> {
        git::log::search(&r.path, "head", &f, 100).unwrap().rows.into_iter().map(|c| c.summary).collect()
    };
    use git::log::LogFilter;
    assert_eq!(subjects(LogFilter { author: Some("ANA@".into()), ..Default::default() }), vec!["ana's change"]);
    assert_eq!(subjects(LogFilter { path: Some("src".into()), ..Default::default() }), vec!["remove the needle", "add the needle", "first"]);
    assert_eq!(subjects(LogFilter { contains: Some("needle".into()), ..Default::default() }), vec!["remove the needle", "add the needle"]);
    assert_eq!(subjects(LogFilter { contains: Some("needle".into()), text: Some("remove".into()), ..Default::default() }), vec!["remove the needle"]);
    // Author dates: ana's commit is from 2020.
    let y2021 = 1609459200;
    assert_eq!(subjects(LogFilter { until: Some(y2021), ..Default::default() }), vec!["ana's change"]);
    assert!(!subjects(LogFilter { since: Some(y2021), ..Default::default() }).contains(&"ana's change".to_string()));
}

#[test]
fn gitflow_start_and_finish() {
    let r = Repo::new();
    r.write("a", "1\n");
    r.commit_all("init");
    let c = git::gitflow::suggest(&r.path).unwrap();
    assert_eq!((c.main.as_str(), c.develop.as_str()), ("main", "develop"));
    let c = git::gitflow::FlowConfig { version_tag: "v".into(), ..c };
    git::gitflow::init(&r.path, &c).unwrap();
    assert_eq!(r.git(&["config", "gitflow.branch.develop"]).trim(), "develop");
    r.git(&["rev-parse", "--verify", "develop"]);

    // Feature: from develop, merged back with a merge commit, then deleted.
    assert_eq!(git::gitflow::start(&r.path, "feature", "login").unwrap(), "feature/login");
    r.write("login", "x\n");
    r.commit_all("login screen");
    let f = git::gitflow::finish(&r.path, "feature/login", None, false).unwrap();
    assert_eq!(f.result, "finished");
    assert_eq!(r.git(&["symbolic-ref", "--short", "HEAD"]).trim(), "develop");
    assert!(r.git(&["branch", "--list", "feature/login"]).trim().is_empty());
    assert_eq!(r.git(&["log", "-1", "--format=%P", "develop"]).split_whitespace().count(), 2, "no fast-forward");

    // Release: merged into main and tagged, then main into develop.
    git::gitflow::start(&r.path, "release", "1.0").unwrap();
    assert!(git::gitflow::start(&r.path, "release", "1.1").is_err(), "one release at a time");
    r.write("version", "1.0\n");
    r.commit_all("bump version");
    let f = git::gitflow::finish(&r.path, "release/1.0", Some("First release"), false).unwrap();
    assert_eq!((f.result, f.tag.as_deref()), ("finished", Some("v1.0")));
    assert_eq!(r.git(&["rev-parse", "v1.0^{commit}"]), r.git(&["rev-parse", "main"]));
    assert!(r.git(&["cat-file", "-p", "v1.0"]).contains("First release"));
    r.git(&["merge-base", "--is-ancestor", "main", "develop"]);

    // Hotfix from main, finished into both; a conflict stops it and finishing again carries on.
    git::gitflow::start(&r.path, "hotfix", "1.0.1").unwrap();
    r.write("version", "1.0.1\n");
    r.commit_all("hotfix");
    r.git(&["checkout", "-q", "develop"]);
    r.write("version", "2.0-dev\n");
    r.commit_all("start 2.0");
    let f = git::gitflow::finish(&r.path, "hotfix/1.0.1", None, false).unwrap();
    assert_eq!(f.result, "conflicts");
    assert_eq!(f.merging_into.as_deref(), Some("develop"));
    assert_eq!(f.tag.as_deref(), Some("v1.0.1"));
    git::conflict::resolve_with_content(&r.path, "version", "2.0-dev\n").unwrap();
    git::commit::commit(&r.path, "Merge main into develop", false, true).unwrap();
    let f = git::gitflow::finish(&r.path, "hotfix/1.0.1", None, false).unwrap();
    assert_eq!(f.result, "finished");
    assert!(r.git(&["branch", "--list", "hotfix/1.0.1"]).trim().is_empty());
    assert_eq!(r.git(&["show", "main:version"]), "1.0.1\n");
}

#[test]
fn stacked_branches_restack() {
    let r = Repo::new();
    r.write("a", "1\n");
    r.commit_all("init");
    r.git(&["checkout", "-q", "-b", "part1"]);
    r.write("p1", "1\n");
    r.commit_all("part 1");
    r.git(&["checkout", "-q", "-b", "part2"]);
    r.write("p2", "2\n");
    r.commit_all("part 2");
    git::stack::set_parent(&r.path, "part1", Some("main")).unwrap();
    git::stack::set_parent(&r.path, "part2", Some("part1")).unwrap();
    assert!(git::stack::set_parent(&r.path, "part1", Some("part2")).is_err(), "no loops");
    assert_eq!(git::stack::descendants(&r.path, "main").unwrap(), vec!["part1", "part2"]);

    // part1 gets amended (rewritten) and main moves on.
    r.git(&["checkout", "-q", "main"]);
    r.write("m", "m\n");
    r.commit_all("main moves");
    r.git(&["checkout", "-q", "part1"]);
    r.write("p1", "1 amended\n");
    r.git(&["commit", "-q", "-a", "--amend", "-m", "part 1 (amended)"]);
    let list = git::stack::list(&r.path).unwrap();
    let p1 = list.iter().find(|s| s.branch == "part1").unwrap();
    assert_eq!((p1.behind, p1.own), (1, 1));

    assert_eq!(git::stack::restack(&r.path, "part1").unwrap().result, "rebased");
    assert_eq!(r.git(&["log", "--format=%s", "part1"]).lines().collect::<Vec<_>>(), vec!["part 1 (amended)", "main moves", "init"]);
    // part2's own commit only: the old "part 1" isn't replayed on top of the amended one.
    assert_eq!(git::stack::restack(&r.path, "part2").unwrap().result, "rebased");
    assert_eq!(r.git(&["log", "--format=%s", "part2"]).lines().collect::<Vec<_>>(), vec!["part 2", "part 1 (amended)", "main moves", "init"]);
    assert!(git::stack::list(&r.path).unwrap().iter().all(|s| s.behind == 0));
    assert_eq!(git::stack::restack(&r.path, "part2").unwrap().result, "up-to-date");
    git::stack::set_parent(&r.path, "part2", None).unwrap();
    assert_eq!(git::stack::list(&r.path).unwrap().len(), 1);
}

#[test]
fn bisect_finds_the_first_bad_commit() {
    let r = Repo::new();
    for i in 1..=16 {
        r.write("n", &format!("{i}\n"));
        r.commit_all(&format!("c{i}"));
    }
    let ids: Vec<String> = r.git(&["log", "--format=%H", "--reverse"]).lines().map(str::to_string).collect();
    let id = |n: usize| ids[n - 1].clone();
    let first_bad = 11;
    let good = id(1);
    let mut st = git::bisect::start(&r.path, None, &good).unwrap();
    assert_eq!(st.original, "main");
    let mut tests = 0;
    while st.found.is_none() {
        tests += 1;
        assert!(tests <= 6, "too many steps");
        let v: usize = r.read("n").trim().parse().unwrap();
        st = git::bisect::mark(&r.path, if v >= first_bad { "bad" } else { "good" }, None).unwrap();
    }
    assert_eq!(st.found.as_deref(), Some(id(first_bad).as_str()));
    assert!(tests <= 4, "{tests} tests for 15 commits");
    // git sees the same session.
    assert!(r.git(&["rev-parse", "refs/bisect/bad"]).trim() == id(first_bad));
    git::bisect::reset(&r.path).unwrap();
    assert_eq!(r.git(&["symbolic-ref", "--short", "HEAD"]).trim(), "main");
    assert!(git::bisect::state(&r.path).unwrap().is_none());
    assert!(r.git(&["for-each-ref", "refs/bisect"]).trim().is_empty());
}

#[test]
fn searches_find_what_git_finds() {
    let r = Repo::new();
    r.git(&["config", "core.ignorecase", "false"]);
    for i in 0..3 {
        r.write(&format!("Src/Lib/f{i}.ts"), &format!("import x{i}\nneedle\n"));
    }
    r.commit_all("add three");
    r.write("Src/Lib/f0.ts", "import x0\nneedle needle\n");
    r.write("docs/a.md", "needle in the docs\n");
    r.commit_all("one more");
    r.git(&["mv", "Src/Lib", "Src/Parts"]);
    r.commit_all("only move them");
    r.git(&["checkout", "-qb", "topic"]);
    r.write("Src/Parts/f1.ts", "import x1\n");
    r.commit_all("take one out");
    r.git(&["checkout", "-q", "main"]);
    r.write("docs/b.md", "b\n");
    r.commit_all("docs");
    r.git(&["merge", "-q", "--no-ff", "topic", "-m", "merge it"]);
    let find = |contains: &str, path: &str| -> Vec<String> {
        let some = |t: &str| (!t.is_empty()).then(|| t.to_string());
        let f = git::log::LogFilter { contains: some(contains), path: some(path), ..Default::default() };
        git::log::search(&r.path, "all", &f, 100).unwrap().rows.into_iter().map(|c| c.summary).collect()
    };
    // As `git log -S needle`: not the merge, nor where files only moved.
    assert_eq!(find("needle", ""), ["take one out", "one more", "add three"]);
    assert_eq!(find("needle", "docs"), ["one more"]);
    assert_eq!(find("needle", "*.md"), ["one more"]);
    assert!(find("no such text", "").is_empty());
    // By path: folders, patterns, and the merge where it brings a change.
    assert_eq!(find("", "docs"), ["docs", "one more"]);
    assert_eq!(find("", "Src/Parts"), ["merge it", "take one out", "only move them"]);
    assert_eq!(find("", "Src/*/f1.ts"), ["merge it", "take one out", "only move them", "add three"]);
    assert!(find("", "src/parts").is_empty());
    // Where upper and lower case are the same (Windows, macOS).
    r.git(&["config", "core.ignorecase", "true"]);
    assert_eq!(find("", "src/parts"), ["merge it", "take one out", "only move them"]);
    assert_eq!(find("", "src/*/F1.ts"), ["merge it", "take one out", "only move them", "add three"]);
    // (Not there any more, so not known by its real name.)
    assert_eq!(find("", "src/lib/f1.ts"), ["only move them", "add three"]);
}

#[test]
fn text_is_found_in_files_of_any_language() {
    let r = Repo::new();
    r.write("plain.txt", "Kelvin and Strasse\nkelvin\n");
    r.write("accents.txt", "déjà vu\nKELVIN é\n…kelvin after dots\n");
    r.write("bg.txt", "Здравей, свят\nпак ЗДРАВЕЙ и здравей\n");
    r.commit_all("one");
    let lines = |q: &str, case: bool| -> Vec<String> {
        let g = git::insight::grep(&r.path, "HEAD", q, case, false, 100).unwrap();
        g.matches.iter().map(|m| format!("{}:{}:{:?}", m.path, m.line, m.ranges)).collect()
    };
    assert_eq!(lines("kelvin", false), ["accents.txt:2:[[0, 6]]", "accents.txt:3:[[1, 7]]", "plain.txt:1:[[0, 6]]", "plain.txt:2:[[0, 6]]"]);
    assert_eq!(lines("kelvin", true), ["accents.txt:3:[[1, 7]]", "plain.txt:2:[[0, 6]]"]);
    assert_eq!(lines("strasse", false), ["plain.txt:1:[[11, 18]]"]);
    assert_eq!(lines("DÉJÀ", false), ["accents.txt:1:[[0, 4]]"]);
    assert_eq!(lines("здравей", false), ["bg.txt:1:[[0, 7]]", "bg.txt:2:[[4, 11], [14, 21]]"]);
    assert_eq!(lines("ЗДРАВЕЙ", true), ["bg.txt:2:[[4, 11]]"]);
}

/// Three commits on main over the folders `in` and `out`, and a branch `side`
/// from the first one, which changes `out` too.
fn two_folders() -> Repo {
    let r = Repo::new();
    for i in 1..4 {
        for f in ["in/a.txt", "out/b.txt", "out/deep/c.txt"] {
            r.write(f, &format!("{f}\n{}version {i}\n", "line\n".repeat(20)));
        }
        r.commit_all(&format!("c{i}"));
        if i == 1 {
            r.git(&["branch", "side"]);
        }
    }
    r.git(&["checkout", "-q", "side"]);
    r.write("out/side.txt", "side\n");
    r.write("in/side.txt", "side\n");
    r.commit_all("side");
    r.git(&["checkout", "-q", "main"]);
    r
}

#[test]
fn a_sparse_checkout_stays_sparse_and_complete() {
    let r = two_folders();
    r.git(&["sparse-checkout", "set", "in"]);
    let p = &r.path;
    let there = |f: &str| Path::new(p).join(f).exists();
    assert!(there("in/a.txt") && !there("out"));
    let same = |what: &str| {
        let s = git::status::status(p).unwrap();
        assert!(s.staged.is_empty() && s.unstaged.is_empty() && s.conflicted.is_empty(), "{what}: {:?} {:?}", s.staged, s.unstaged);
        assert!(!there("out"), "{what} wrote what was left out");
        assert_eq!(git::library::summaries(std::slice::from_ref(p))[0].changes, 0);
        assert!(r.git(&["ls-tree", "-r", "--name-only", "HEAD"]).contains("out/b.txt"), "{what}");
    };
    same("opening it");

    // Staging and committing everything leaves the others in place.
    r.write("in/a.txt", "changed\n");
    std::fs::remove_file(Path::new(p).join("in/a.txt")).unwrap();
    r.write("in/new.txt", "new\n");
    git::patch::stage_all(p).unwrap();
    assert_eq!(r.git(&["diff", "--cached", "--name-status"]), "D\tin/a.txt\nA\tin/new.txt\n");
    git::commit::commit(p, "more", false, false).unwrap();
    same("a commit");
    git::undo::undo(p).unwrap();
    git::commit::commit(p, "more", false, false).unwrap();

    // Other branches, which differ in what's left out.
    git::branches::checkout_branch(p, "side").unwrap();
    assert!(there("in/side.txt"));
    same("switching branches");
    git::branches::checkout_branch(p, "main").unwrap();
    r.write("in/side.txt", "mine\n");
    let e = git::branches::checkout_branch(p, "side").unwrap_err().to_string();
    assert!(e.contains("in/side.txt") && !e.contains("out/"), "{e}");
    std::fs::remove_file(Path::new(p).join("in/side.txt")).unwrap();

    let m = git::merge::merge(p, "side", false).unwrap();
    assert_eq!(m.result, "merged");
    same("a merge");
    assert!(r.git(&["ls-tree", "-r", "--name-only", "HEAD"]).contains("out/side.txt"));
    assert!(r.git(&["log", "-1", "--format=%s%n%P"]).starts_with("Merge branch 'side'\n"));
    git::undo::undo(p).unwrap();
    same("taking it back");
    git::rebase::rebase(p, "side").unwrap();
    same("a rebase");

    // Changes put aside and brought back, and a hard reset.
    r.write("in/new.txt", "newer\n");
    git::stash::save(p, None, true, false, false).unwrap();
    same("a stash");
    git::stash::pop(p, 0, false).unwrap();
    assert_eq!(r.read("in/new.txt"), "newer\n");
    assert!(!there("out"));
    let first = r.git(&["rev-parse", "HEAD~1"]);
    git::commit::reset(p, first.trim(), "hard").unwrap();
    same("a reset");
}

#[test]
fn a_partial_clone_downloads_what_is_looked_at() {
    // git doesn't download by itself from a folder unless it's told that's
    // all right, in the environment: another process, not to change it for
    // the other tests.
    if std::env::var_os("GIT_ALLOW_PROTOCOL").is_none() {
        let me = ["--exact", "a_partial_clone_downloads_what_is_looked_at", "--nocapture"];
        let out = Command::new(std::env::current_exe().unwrap()).args(me).env("GIT_ALLOW_PROTOCOL", "file").output().unwrap();
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        return;
    }
    let r = two_folders();
    r.git(&["config", "uploadpack.allowFilter", "true"]);
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("clone");
    let url = if cfg!(windows) { format!("file:///{}", r.path.replace('\\', "/")) } else { format!("file://{}", r.path) };
    r.git(&["clone", "-q", "-c", "core.autocrlf=false", "--no-local", "--filter=blob:none", &url, to.to_str().unwrap()]);
    let p = to.to_str().unwrap();
    let missing = || {
        let out = Command::new("git").args(["rev-list", "--objects", "--all", "--missing=print"]).current_dir(&to).output().unwrap();
        String::from_utf8(out.stdout).unwrap().lines().filter(|l| l.starts_with('?')).count()
    };
    assert!(missing() > 4, "{} files aren't there yet", missing());
    let id = |rev: &str| String::from_utf8(Command::new("git").args(["rev-parse", rev]).current_dir(&to).output().unwrap().stdout).unwrap().trim().to_string();
    let v = git::log::commit_view(p, &id("HEAD~1"), None, Default::default()).unwrap();
    assert_eq!((v.info.files.len(), v.info.files[0].additions), (3, 1));
    assert!(v.diff.is_some());
    let side = git::log::commit_info(p, &id("origin/side")).unwrap();
    assert_eq!(side.files.len(), 2);
    assert_eq!(git::review::compare(p, "main", "origin/side", false).unwrap().files.len(), 2);
    assert!(git::tree::file_content(p, &id("HEAD~2"), "in/a.txt").unwrap().text.unwrap().ends_with("version 1\n"));
    git::branches::checkout_remote(p, "origin/side", None).unwrap();
    assert!(to.join("out/side.txt").exists());
    let s = git::status::status(p).unwrap();
    assert!(s.staged.is_empty() && s.unstaged.is_empty());
}

#[test]
fn a_file_only_announced_is_not_committed() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("one");
    r.write("new.txt", "its contents\n");
    r.git(&["add", "-N", "new.txt"]);
    r.write("a.txt", "b\n");
    let listed = || {
        let s = git::status::status(&r.path).unwrap();
        let of = |l: &[git::status::FileEntry]| l.iter().map(|f| format!("{} {}", f.status, f.path)).collect::<Vec<_>>();
        (of(&s.staged), of(&s.unstaged))
    };
    assert_eq!(listed(), (vec![], vec!["modified a.txt".to_string(), "untracked new.txt".into()]));
    git::patch::stage_files(&r.path, &["a.txt".into()]).unwrap();
    git::commit::commit(&r.path, "two", false, false).unwrap();
    assert_eq!(r.git(&["ls-tree", "--name-only", "HEAD"]), "a.txt\n");
    assert_eq!(listed(), (vec![], vec!["untracked new.txt".to_string()]));
    // Discarding it deletes it, as for any new file, and can be taken back.
    git::patch::discard_files(&r.path, &["new.txt".into()]).unwrap();
    assert!(!Path::new(&r.path).join("new.txt").exists());
    assert_eq!(listed(), (vec![], vec![]));
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.read("new.txt"), "its contents\n");
    // Staging it does put it in.
    r.git(&["add", "-N", "new.txt"]);
    git::patch::stage_files(&r.path, &["new.txt".into()]).unwrap();
    git::commit::commit(&r.path, "three", false, false).unwrap();
    assert_eq!(r.git(&["show", "HEAD:new.txt"]), "its contents\n");
}

#[test]
fn an_index_arbor_cannot_read_says_what_to_do() {
    let r = two_folders();
    r.git(&["update-index", "--split-index"]);
    let e = git::status::status(&r.path).unwrap_err().to_string();
    assert!(e.contains("git update-index --no-split-index"), "{e}");
    r.git(&["update-index", "--no-split-index"]);
    git::status::status(&r.path).unwrap();
    r.git(&["sparse-checkout", "set", "--sparse-index", "in"]);
    let e = git::status::status(&r.path).unwrap_err().to_string();
    assert!(e.contains("git sparse-checkout reapply --no-sparse-index"), "{e}");
    r.git(&["sparse-checkout", "reapply", "--no-sparse-index"]);
    git::status::status(&r.path).unwrap();
}

/// A filter that swaps letters (as good as encrypting), and a file in UTF-16.
fn with_filters() -> Repo {
    let r = Repo::new();
    for what in ["clean", "smudge"] {
        r.git(&["config", &format!("filter.swap.{what}"), "tr a-z n-za-m"]);
    }
    r.write(".gitattributes", "*.secret filter=swap\n*.other filter=not-set-up\n*.utf16 working-tree-encoding=UTF-16LE\n");
    r.write("a.secret", "password one\n");
    r.write("[a].secret", "in brackets\n");
    r.write("b.other", "plain\n");
    r.write("c.utf16", "h\0i\0\n\0");
    r
}

#[test]
fn filtered_files_are_stored_as_git_would() {
    let r = with_filters();
    git::patch::stage_files(&r.path, &["a.secret".into(), "b.other".into(), "c.utf16".into(), ".gitattributes".into()]).unwrap();
    assert_eq!(r.staged_content("a.secret"), "cnffjbeq bar\n");
    assert_eq!(r.staged_content("b.other"), "plain\n", "a filter that isn't set up does nothing");
    assert_eq!(r.staged_content("c.utf16"), "hi\n");
    assert_eq!(r.git(&["ls-files"]).lines().count(), 4, "[a].secret is a name, not a pattern");
    git::patch::stage_all(&r.path).unwrap();
    assert_eq!(r.staged_content("[a].secret"), "va oenpxrgf\n");
    git::commit::commit(&r.path, "one", false, false).unwrap();

    // Lines can't be picked from what isn't stored that way; all of them can.
    r.write("a.secret", "password one\nand two\nand three\n");
    let d = git::diff::unstaged_file(&r.path, "a.secret", Default::default()).unwrap().unwrap();
    let plus: Vec<usize> = d.hunks[0].lines.iter().enumerate().filter(|(_, l)| l.origin == '+').map(|(i, _)| i).collect();
    let some = [git::patch::Selection { hunk: 0, lines: plus[..1].to_vec() }];
    let e = git::patch::stage_lines(&r.path, "a.secret", &some, Default::default(), None).unwrap_err().to_string();
    assert!(e.contains("filter “swap”") && e.contains("as a whole"), "{e}");
    assert_eq!(r.staged_content("a.secret"), "cnffjbeq bar\n");
    let all = [git::patch::Selection { hunk: 0, lines: (0..d.hunks[0].lines.len()).collect() }];
    git::patch::stage_lines(&r.path, "a.secret", &all, Default::default(), None).unwrap();
    assert!(r.staged_content("a.secret").ends_with("naq guerr\n"));
    git::commit::commit(&r.path, "two", false, false).unwrap();

    // Deleting one, and a conflict settled by hand.
    std::fs::remove_file(Path::new(&r.path).join("[a].secret")).unwrap();
    git::patch::stage_files(&r.path, &["[a].secret".into()]).unwrap();
    git::commit::commit(&r.path, "three", false, false).unwrap();
    assert!(!r.git(&["ls-files"]).contains("[a]"));
    r.git(&["checkout", "-qb", "side", "HEAD~1"]);
    r.write("a.secret", "side\n");
    git::patch::stage_all(&r.path).unwrap();
    git::commit::commit(&r.path, "side", false, false).unwrap();
    git::branches::checkout_branch(&r.path, "main").unwrap();
    git::filters::written(&r.path).unwrap();
    r.write("a.secret", "main\n");
    git::patch::stage_all(&r.path).unwrap();
    git::commit::commit(&r.path, "main", false, false).unwrap();
    git::merge::merge(&r.path, "side", false).unwrap();
    git::conflict::resolve_with_content(&r.path, "a.secret", "both\n").unwrap();
    assert_eq!(r.staged_content("a.secret"), "obgu\n");
}

#[test]
fn filtered_files_are_written_as_git_would() {
    let r = with_filters();
    git::patch::stage_all(&r.path).unwrap();
    git::commit::commit(&r.path, "one", false, false).unwrap();
    r.git(&["branch", "old"]);
    r.write("a.secret", "password two\n");
    r.write("c.utf16", "h\0o\0\n\0");
    git::patch::stage_all(&r.path).unwrap();
    git::commit::commit(&r.path, "two", false, false).unwrap();
    let clean = || {
        let s = git::status::status(&r.path).unwrap();
        assert!(s.staged.is_empty() && s.unstaged.is_empty(), "{:?} {:?}", s.staged, s.unstaged);
    };
    git::filters::written(&r.path).unwrap();
    clean();
    for (branch, secret, text) in [("old", "password one\n", "h\0i\0\n\0"), ("main", "password two\n", "h\0o\0\n\0")] {
        git::branches::checkout_branch(&r.path, branch).unwrap();
        git::filters::written(&r.path).unwrap();
        assert_eq!((r.read("a.secret"), r.read("c.utf16")), (secret.into(), text.into()), "{branch}");
        clean();
    }
    // Work in progress stays as it is.
    r.write("a.secret", "being written\n");
    git::filters::written(&r.path).unwrap();
    assert_eq!(r.read("a.secret"), "being written\n");
    git::patch::discard_files(&r.path, &["a.secret".into()]).unwrap();
    git::filters::written(&r.path).unwrap();
    assert_eq!(r.read("a.secret"), "password two\n");
    clean();
    // A new worktree gets them right away.
    let other = tempfile::tempdir().unwrap();
    let at = git::worktree::add(&r.path, &other.path().join("wt").to_string_lossy(), "old", false, None).unwrap();
    assert_eq!(std::fs::read_to_string(Path::new(&at).join("a.secret")).unwrap(), "password one\n");
}

#[test]
fn lfs_files_are_staged_as_pointers_and_checked_out() {
    if !git::lfs::installed() {
        eprintln!("git-lfs isn't installed; skipping");
        return;
    }
    let r = Repo::new();
    r.write("readme", "x\n");
    r.commit_all("init");
    git::lfs::track(&r.path, "*.bin", false).unwrap();
    assert!(r.read(".gitattributes").contains("*.bin filter=lfs"));
    let info = git::lfs::info(&r.path).unwrap();
    assert!(info.used && info.installed);
    assert_eq!(info.patterns, vec!["*.bin"]);

    let big: String = "0123456789abcdef".repeat(4096);
    r.write("assets/big.bin", &big);
    git::patch::stage_files(&r.path, &[".gitattributes".to_string(), "assets/big.bin".to_string()]).unwrap();
    let staged = r.staged_content("assets/big.bin");
    assert!(staged.starts_with("version https://git-lfs.github.com/spec/v1"), "staged a pointer, got {} bytes", staged.len());
    r.git(&["commit", "-q", "-m", "add big"]);

    // A checkout by libgit2 leaves the pointer in the working tree; lfs checkout fixes it.
    r.write("assets/big.bin", &staged);
    git::lfs::checkout(&r.path).unwrap();
    assert_eq!(r.read("assets/big.bin"), big);
    assert_eq!(git::lfs::info(&r.path).unwrap().files, 1);
    // Stale file times make libgit2 compare raw bytes with the pointer; status still says clean.
    let f = std::fs::File::options().write(true).open(Path::new(&r.path).join("assets/big.bin")).unwrap();
    f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
    drop(f);
    let un: Vec<String> = git::status::status(&r.path).unwrap().unstaged.iter().map(|f| f.path.clone()).collect();
    assert!(un.is_empty(), "downloaded LFS file shows as unchanged: {un:?} / git says {:?}", r.git(&["status", "--porcelain"]));

    // Stage all goes through LFS too.
    r.write("other.bin", "binary-ish\n");
    git::patch::stage_all(&r.path).unwrap();
    assert!(r.staged_content("other.bin").starts_with("version https://git-lfs"));
    assert_eq!(r.staged_content("readme"), "x\n");
}

#[test]
fn external_tools_get_the_right_files() {
    if cfg!(windows) {
        return; // The stand-in tools below are Unix commands.
    }
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "side"]);
    r.write("f.txt", "theirs\n");
    r.commit_all("side");
    r.git(&["checkout", "-q", "main"]);
    r.write("f.txt", "mine\n");
    r.commit_all("mine");
    git::merge::merge(&r.path, "side", false).unwrap();
    // A "merge tool" that takes their version.
    let out = git::tools::merge(&r.path, "f.txt", "custom", "cp $REMOTE $MERGED").unwrap();
    assert!(!out.markers_left);
    assert_eq!(r.read("f.txt"), "theirs\n");
    // One that leaves the file alone: markers are reported.
    git::merge::abort(&r.path).unwrap();
    git::merge::merge(&r.path, "side", false).unwrap();
    assert!(git::tools::merge(&r.path, "f.txt", "custom", "true").unwrap().markers_left);
    git::merge::abort(&r.path).unwrap();

    // A "diff tool" that copies the old side somewhere we can look.
    r.write("f.txt", "edited\n");
    let dest = tempfile::tempdir().unwrap();
    let copy = dest.path().join("old.txt");
    let old_side = |path: &str, area: &str| {
        let _ = std::fs::remove_file(&copy);
        let done = dest.path().join("done");
        let _ = std::fs::remove_file(&done);
        git::tools::diff(&r.path, path, area, "custom", &format!("sh -c 'cp \"$0\" \"$1\"; touch \"$2\"' $LOCAL '{}' '{}'", copy.display(), done.display())).unwrap();
        for _ in 0..100 {
            if done.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::fs::read_to_string(&copy).unwrap()
    };
    assert_eq!(old_side("f.txt", "unstaged"), "mine\n");
    // Renamed: what it was under its old name.
    r.write("long.txt", &lines(20));
    r.commit_all("long");
    r.git(&["mv", "long.txt", "new.txt"]);
    assert_eq!(old_side("new.txt", "staged"), lines(20));
    r.commit_all("renamed");
    assert_eq!(old_side("new.txt", r.git(&["rev-parse", "HEAD"]).trim()), lines(20));
    assert!(git::tools::diff(&r.path, "f.txt", "unstaged", "custom", "").is_err());
    assert!(git::tools::list().iter().any(|t| t.id == "meld"));
}

#[test]
fn merge_prediction_grep_and_repo_settings() {
    let r = Repo::new();
    r.write("a.txt", "one\ntwo\n");
    r.write("b.txt", "bee\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "side"]);
    r.write("a.txt", "one\nTWO\n");
    r.write("b.txt", "bee side\n");
    r.commit_all("side");
    r.git(&["checkout", "-q", "main"]);
    // Clean at first (a.txt untouched on main), then conflicting.
    r.write("c.txt", "c\n");
    r.commit_all("main adds c");
    let p = git::insight::predict_merge(&r.path, "side", "main").unwrap();
    assert_eq!((p.result, p.conflicts.len()), ("clean", 0));
    r.write("a.txt", "one\n2\n");
    r.write("b.txt", "bee side\n");
    r.commit_all("main edits a");
    let p = git::insight::predict_merge(&r.path, "side", "main").unwrap();
    assert_eq!(p.result, "conflicts");
    assert_eq!(p.conflicts, vec!["a.txt"]);
    assert_eq!(p.both_changed, 2);
    // Nothing was touched.
    assert!(r.git(&["status", "--porcelain"]).trim().is_empty());
    assert_eq!(git::insight::predict_merge(&r.path, "main", "main").unwrap().result, "up-to-date");

    // Search contents at a revision.
    let g = git::insight::grep(&r.path, "side", "two", false, false, 100).unwrap();
    assert_eq!(g.matches.len(), 1);
    assert_eq!((g.matches[0].path.as_str(), g.matches[0].line, g.matches[0].ranges[0]), ("a.txt", 2, [0, 3]));
    assert!(git::insight::grep(&r.path, "side", "two", true, false, 100).unwrap().matches.is_empty(), "case-sensitive");
    assert_eq!(git::insight::grep(&r.path, "main", r"^\w+$", false, true, 100).unwrap().files, 2, "a.txt and c.txt; \"bee side\" has a space");
    assert!(git::insight::grep(&r.path, "main", "(", false, true, 100).is_err());
    assert_eq!(git::insight::grep(&r.path, "main", "e", false, false, 2).unwrap().matches.len(), 2);

    // Remotes, .gitignore and config.
    r.git(&["remote", "add", "origin", "https://example.com/a.git"]);
    git::insight::edit_remote(&r.path, "origin", "upstream", "https://example.com/b.git", Some("git@example.com:b.git")).unwrap();
    let rs = git::insight::remotes(&r.path).unwrap();
    assert_eq!((rs[0].name.as_str(), rs[0].url.as_str(), rs[0].push_url.as_deref()), ("upstream", "https://example.com/b.git", Some("git@example.com:b.git")));
    git::insight::write_ignore(&r.path, "target/\n*.log").unwrap();
    assert_eq!(git::insight::read_ignore(&r.path).unwrap(), "target/\n*.log\n");
    git::insight::set_config(&r.path, "pull.rebase", Some("true")).unwrap();
    assert!(git::insight::config(&r.path).unwrap().iter().any(|e| e.key == "pull.rebase" && e.value == "true" && e.level == "local"));
    git::insight::set_config(&r.path, "pull.rebase", None).unwrap();
    assert!(git::insight::set_config(&r.path, "nodot", Some("x")).is_err());
    // Git won't work in a repository where one of these is anything else.
    assert!(git::insight::set_config(&r.path, "core.fileMode", Some("truem")).unwrap_err().to_string().contains("true or false"));
    git::insight::set_config(&r.path, "core.fileMode", Some("off")).unwrap();
    git::insight::set_config(&r.path, "core.fileMode", None).unwrap();
    git::insight::set_config(&r.path, "core.autocrlf", Some("input")).unwrap();
    git::insight::set_config(&r.path, "core.autocrlf", None).unwrap();
}

#[test]
fn fold_staged_changes_into_an_earlier_commit() {
    let r = Repo::new();
    r.write("a.txt", "one\n");
    r.commit_all("Add a");
    let target = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    r.write("b.txt", "bee\n");
    r.commit_all("Add b");
    // Staged: a fix to a.txt. Unstaged: a change to b.txt. Untracked: c.txt.
    r.write("a.txt", "one\nfixed\n");
    r.git(&["add", "a.txt"]);
    r.write("b.txt", "bee\nwip\n");
    r.write("c.txt", "new\n");
    let before = r.git(&["rev-parse", "HEAD"]).trim().to_string();

    let out = git::rebase::fold_into(&r.path, &target).unwrap();
    assert_eq!(out.result, "rebased");
    assert_eq!(r.subjects(), vec!["Add b", "Add a"]);
    // The fix is in the first commit now, nothing is staged any more…
    assert_eq!(r.git(&["show", "HEAD~1:a.txt"]), "one\nfixed\n");
    assert_eq!(r.git(&["diff", "--cached", "--name-only"]), "");
    // …and the working tree is untouched.
    assert_eq!(r.read("b.txt"), "bee\nwip\n");
    assert_eq!(r.read("c.txt"), "new\n");
    assert_eq!(r.git(&["status", "--porcelain"]), " M b.txt\n?? c.txt\n");

    // Undo puts the branch back with the fix staged again.
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.git(&["rev-parse", "HEAD"]).trim(), before);
    assert_eq!(r.git(&["diff", "--cached", "--name-only"]), "a.txt\n");
    assert_eq!(r.read("b.txt"), "bee\nwip\n");
}

#[test]
fn fold_refuses_when_later_commits_conflict() {
    let r = Repo::new();
    r.write("a.txt", "one\n");
    r.commit_all("Add a");
    let target = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    r.write("a.txt", "two\n");
    r.commit_all("Change a");
    r.write("a.txt", "three\n");
    r.git(&["add", "a.txt"]);
    let before = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    let e = git::rebase::fold_into(&r.path, &target).unwrap_err().to_string();
    assert!(e.contains("conflict"), "{e}");
    assert_eq!(r.git(&["rev-parse", "HEAD"]).trim(), before);
    assert_eq!(r.git(&["diff", "--cached", "--name-only"]), "a.txt\n");
    // Nothing staged: refused too.
    r.git(&["reset", "-q"]);
    assert!(git::rebase::fold_into(&r.path, &target).is_err());
}

#[test]
fn snapshot_keeps_the_working_copy_as_it_is() {
    let r = Repo::new();
    r.write("a.txt", "one\n");
    r.write("b.txt", "bee\n");
    r.commit_all("Start");
    r.write("a.txt", "one\nstaged\n");
    r.git(&["add", "a.txt"]);
    r.write("a.txt", "one\nstaged\nunstaged\n");
    std::fs::remove_file(Path::new(&r.path).join("b.txt")).unwrap();
    r.write("dir/new.txt", "untracked\n");
    let status = r.git(&["status", "--porcelain"]);
    let index_mtime = std::fs::metadata(Path::new(&r.path).join(".git/index")).unwrap().modified().unwrap();

    let label = git::stash::snapshot(&r.path, Some("before the refactor")).unwrap();
    assert_eq!(label, "Snapshot: before the refactor");
    // Nothing changed on disk or in the index (checked before `git status`,
    // which refreshes the index itself).
    assert_eq!(std::fs::metadata(Path::new(&r.path).join(".git/index")).unwrap().modified().unwrap(), index_mtime);
    assert_eq!(r.git(&["status", "--porcelain"]), status);
    assert_eq!(r.read("a.txt"), "one\nstaged\nunstaged\n");
    // git sees a normal stash with all three kinds of change.
    assert_eq!(r.git(&["stash", "list", "--format=%gs"]), "On main: Snapshot: before the refactor\n");
    assert_eq!(r.git(&["show", "stash@{0}:a.txt"]), "one\nstaged\nunstaged\n");
    assert_eq!(r.git(&["show", "stash@{0}^2:a.txt"]), "one\nstaged\n");
    assert_eq!(r.git(&["show", "stash@{0}^3:dir/new.txt"]), "untracked\n");
    assert!(r.git(&["ls-tree", "--name-only", "stash@{0}"]).lines().all(|l| l != "b.txt"));

    // Restoring it later brings everything back.
    r.git(&["reset", "-q", "--hard"]);
    r.git(&["clean", "-qfd"]);
    r.git(&["stash", "apply", "--index", "-q"]);
    assert_eq!(r.git(&["status", "--porcelain"]), status);

    // A second one stacks on top; with no changes it refuses.
    assert!(git::stash::snapshot(&r.path, None).unwrap().starts_with("Snapshot 20"));
    assert_eq!(r.git(&["stash", "list"]).lines().count(), 2);
    r.git(&["reset", "-q", "--hard"]);
    r.git(&["clean", "-qfd"]);
    assert!(git::stash::snapshot(&r.path, None).is_err());
}

#[test]
fn go_back_to_a_snapshot_keeps_the_current_state_too() {
    let r = Repo::new();
    r.write("a.txt", "one\n");
    r.commit_all("Start");
    r.write("a.txt", "one\nfirst try\n");
    r.git(&["add", "a.txt"]);
    r.write("try.txt", "first\n");
    git::stash::snapshot(&r.path, Some("first try")).unwrap();
    let first = r.git(&["rev-parse", "stash@{0}"]).trim().to_string();
    // Carry on in another direction.
    r.git(&["reset", "-q", "--hard"]);
    r.git(&["clean", "-qfd"]);
    r.write("a.txt", "one\nsecond try\n");
    r.write("other.txt", "second\n");

    let saved = git::stash::restore_snapshot(&r.path, &first).unwrap();
    assert_eq!(saved.as_deref(), Some("Snapshot: before going back to “first try”"));
    // Back at the first try, staged change staged again…
    assert_eq!(r.read("a.txt"), "one\nfirst try\n");
    assert_eq!(r.read("try.txt"), "first\n");
    assert!(!Path::new(&r.path).join("other.txt").exists());
    assert_eq!(r.git(&["diff", "--cached", "--name-only"]), "a.txt\n");
    // …and the second try is kept as the newest snapshot.
    assert_eq!(r.git(&["show", "stash@{0}:a.txt"]), "one\nsecond try\n");
    assert_eq!(r.git(&["show", "stash@{0}^3:other.txt"]), "second\n");
    assert_eq!(r.git(&["stash", "list"]).lines().count(), 2);
}

#[test]
fn push_goes_to_the_push_url() {
    let r = Repo::new();
    let d = tempfile::tempdir().unwrap();
    let fetch = d.path().join("fetch.git");
    let push = d.path().join("push.git");
    for b in [&fetch, &push] {
        assert!(Command::new("git").args(["init", "-q", "--bare"]).arg(b).status().unwrap().success());
    }
    r.write("a.txt", "one\n");
    r.commit_all("Start");
    r.git(&["remote", "add", "origin", fetch.to_str().unwrap()]);
    r.git(&["config", "remote.origin.pushurl", push.to_str().unwrap()]);
    let dest = git::remote::push(&r.path, Some("main"), Some("origin"), false, false, true, false, None, None).unwrap();
    assert_eq!(dest, "origin/main");
    let has = |p: &Path| Command::new("git").arg("--git-dir").arg(p).args(["rev-parse", "--verify", "-q", "refs/heads/main"]).status().unwrap().success();
    assert!(has(&push), "pushed to the push URL");
    assert!(!has(&fetch), "not to the fetch URL");
    // The remote-tracking branch and upstream are set as after any push.
    assert_eq!(r.git(&["rev-parse", "origin/main"]), r.git(&["rev-parse", "main"]));
    assert_eq!(r.git(&["rev-parse", "--abbrev-ref", "main@{upstream}"]).trim(), "origin/main");
    // Deleting a branch on the remote goes there too.
    r.git(&["branch", "gone"]);
    git::remote::push(&r.path, Some("gone"), Some("origin"), false, false, true, false, None, None).unwrap();
    git::remote::delete_remote_branch(&r.path, "origin/gone", None, None).unwrap();
    assert!(r.git(&["branch", "-r"]).lines().all(|l| l.trim() != "origin/gone"));
}

#[test]
fn pushes_to_different_repositories_can_overlap() {
    // Several pushes at once in different repositories all go through (the
    // one-push-at-a-time guard is per repository).
    let handles: Vec<_> = (0..4)
        .map(|i| {
            std::thread::spawn(move || {
                let r = Repo::new();
                let bare = tempfile::tempdir().unwrap();
                Command::new("git").args(["init", "-q", "--bare"]).arg(bare.path()).status().unwrap();
                r.write("f.txt", &format!("{i}\n"));
                r.commit_all("one");
                r.git(&["remote", "add", "origin", bare.path().to_str().unwrap()]);
                git::remote::push(&r.path, Some("main"), Some("origin"), false, false, true, false, None, None).map(|_| ())
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap().unwrap();
    }
}

#[test]
fn a_new_repository_reads_cleanly_and_errors_read_well() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().to_string_lossy().to_string();
    assert!(Command::new("git").args(["init", "-q", "-b", "main", &p]).status().unwrap().success());
    // Views of a repository with no commits are empty, not errors.
    assert!(git::review::branches_review(&p, None).unwrap().rows.is_empty());
    assert!(git::tree::tree_at(&p, "HEAD").unwrap().is_empty());
    assert!(git::insight::grep(&p, "HEAD", "x", false, false, 10).unwrap().matches.is_empty());
    std::fs::write(d.path().join("a.txt"), "a\n").unwrap();
    let e = git::stash::snapshot(&p, None).unwrap_err().to_string();
    assert!(e.contains("first commit"), "{e}");
    // libgit2's own errors lose their "; class=…; code=…" tail.
    assert!(git::stash::save(&p, None, true, false, false).unwrap_err().to_string().contains("first commit"));
    let e = git::branches::between_head_and(&p, "x").unwrap_err().to_string();
    assert!(!e.contains("class=") && !e.contains("code="), "{e}");
    assert!(e.starts_with("This repository has no commits yet"), "{e}");
    let e = git::log::commit_info(&p, "0123456789abcdef0123456789abcdef01234567").unwrap_err().to_string();
    assert!(!e.contains("class="), "{e}");
    assert!(e.chars().next().unwrap().is_uppercase(), "{e}");
}

#[test]
fn clear_messages_for_common_mistakes() {
    let r = Repo::new();
    // An empty first commit is refused, like any commit with nothing staged.
    r.write("a.txt", "a\n");
    let e = git::commit::commit(&r.path, "x", false, false).unwrap_err().to_string();
    assert!(e.starts_with("Nothing is staged"), "{e}");
    r.commit_all("Start");
    let msg = |res: Result<(), arbor_lib::git::Error>| res.unwrap_err().to_string();
    git::branches::create_branch(&r.path, "feature/a", None, false).unwrap();
    assert!(msg(git::branches::create_branch(&r.path, "feature", None, false)).contains("already a branch 'feature/a'"));
    assert!(msg(git::branches::create_branch(&r.path, "feature/a/b", None, false)).contains("'feature/a' is already a branch"));
    assert!(msg(git::branches::rename_branch(&r.path, "feature/a", "main")).contains("already exists"));
    assert_eq!(msg(git::branches::create_tag(&r.path, "v 1", "HEAD", None)), "'v 1' isn't a valid tag name.");
    git::branches::create_tag(&r.path, "v1", "HEAD", None).unwrap();
    assert_eq!(msg(git::branches::create_tag(&r.path, "v1", "HEAD", None)), "A tag named 'v1' already exists.");
    assert_eq!(msg(git::branches::checkout_branch(&r.path, "nope")), "There's no branch called 'nope'.");
    assert!(git::merge::merge(&r.path, "nope", false).unwrap_err().to_string().starts_with("Couldn't find 'nope'"));
    // A remote that's a missing folder says so (libgit2: "unsupported URL protocol").
    git::branches::add_remote(&r.path, "origin", "/nonexistent/arbor-test.git").unwrap();
    let e = git::remote::fetch(&r.path, None, false, None, None).unwrap_err().to_string();
    assert!(e.starts_with("There's no repository at /nonexistent/arbor-test.git"), "{e}");
    // A branch checked out in another worktree can't be deleted or checked out here.
    let wt = format!("{}-wt", r.path);
    git::worktree::add(&r.path, &wt, "side", true, None).unwrap();
    assert!(msg(git::branches::delete_branch(&r.path, "side", true)).contains("checked out in the worktree"));
    git::branches::checkout_branch(&r.path, "feature/a").unwrap();
    assert!(msg(git::branches::checkout_branch(&r.path, "side")).contains("already checked out in the worktree"));
    // …and from the worktree, the main checkout's branch is protected the same way.
    assert!(msg(git::branches::checkout_branch(&wt, "feature/a")).contains("already checked out in the worktree"));
    let _ = std::fs::remove_dir_all(&wt);
}

#[test]
fn history_order_survives_clock_skew_and_same_second_commits() {
    let r = Repo::new();
    let at = |t: &str, msg: &str| {
        r.write("f.txt", &format!("{msg}\n"));
        r.git(&["add", "-A"]);
        let ok = Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@e", "-c", "commit.gpgsign=false", "commit", "-q", "-m", msg])
            .env("GIT_COMMITTER_DATE", t)
            .env("GIT_AUTHOR_DATE", t)
            .current_dir(&r.path)
            .status()
            .unwrap()
            .success();
        assert!(ok);
    };
    at("2020-01-01T10:00:00", "one");
    at("2019-01-01T10:00:00", "two (clock behind)");
    at("2021-01-01T10:00:00", "three");
    at("2021-01-01T10:00:00", "four (same second)");
    at("2021-01-01T10:00:00", "five (same second)");
    let subjects = |limit| git::log::log(&r.path, "head", limit).unwrap().rows.into_iter().map(|c| c.summary).collect::<Vec<_>>();
    let all = vec!["five (same second)", "four (same second)", "three", "two (clock behind)", "one"];
    assert_eq!(subjects(100), all);
    // A page ending inside the same-second run takes the whole run.
    let l = git::log::log(&r.path, "head", 1).unwrap();
    assert_eq!(l.rows.iter().map(|c| c.summary.as_str()).collect::<Vec<_>>(), &all[..3]);
    assert!(l.more);
    // Every child comes before its parent at any page size.
    for limit in 1..=5 {
        let rows = git::log::log(&r.path, "all", limit).unwrap().rows;
        for (i, row) in rows.iter().enumerate() {
            for p in &row.parents {
                if let Some(j) = rows.iter().position(|x| &x.oid == p) {
                    assert!(j > i, "parent before child at limit {limit}");
                }
            }
        }
    }
}

#[test]
fn blame_with_git_matches_libgit2() {
    let r = Repo::new();
    let text = |v: &[&str]| v.iter().map(|l| format!("{l}\n")).collect::<String>();
    r.write("f.txt", &text(&["a", "b", "c", "d", "e", "f", "g", "h"]));
    r.commit_all("one");
    r.write("f.txt", &text(&["a", "B", "c", "d", "e", "f", "g", "h", "i"]));
    r.commit_all("two");
    r.write("f.txt", &text(&["a", "B", "c", "D", "e", "f", "g", "h", "i", "j"]));
    r.commit_all("three");
    let b = git::blame::blame(&r.path, "f.txt", None).unwrap();
    let repo = git2::Repository::open(&r.path).unwrap();
    let head = repo.head().unwrap().target().unwrap();
    let lib = git::blame::blame_hunks_libgit2(&repo, head, "f.txt").unwrap();
    let per_line = |hunks: &[git::blame::BlameHunk]| {
        let mut v = vec![String::new(); 10];
        for h in hunks {
            for i in 0..h.count {
                v[h.start - 1 + i] = h.summary.clone();
            }
        }
        v
    };
    assert_eq!(per_line(&b.hunks), per_line(&lib));
    assert_eq!(per_line(&b.hunks), vec!["one", "two", "one", "three", "one", "one", "one", "one", "two", "three"]);
    assert_eq!(b.lines.len(), 10);
    // Adjacent lines from one commit form one hunk.
    assert_eq!(b.hunks.iter().filter(|h| h.summary == "one").map(|h| h.count).collect::<Vec<_>>(), vec![1, 1, 4]);
}

#[test]
fn partial_stash_keeps_other_untracked_files_out_and_applies_back() {
    let r = Repo::new();
    r.write("x.txt", "x\n");
    r.write("y.txt", "y\n");
    r.commit_all("xy");
    r.write("y.txt", "y changed\n");
    r.write("z.txt", "untracked, not chosen\n");
    r.write("new/w.txt", "untracked, chosen\n");
    git::stash::save_paths(&r.path, Some("pick"), true, false, false, &["y.txt".into(), "new".into()]).unwrap();
    // Only the chosen untracked file is in the stash; the other stays put.
    assert_eq!(r.git(&["ls-tree", "-r", "--name-only", "stash@{0}^3"]).trim(), "new/w.txt");
    assert_eq!(r.git(&["log", "-1", "--format=%gs", "-g", "refs/stash"]).trim(), "On main: pick");
    assert_eq!(r.read("z.txt"), "untracked, not chosen\n");
    assert!(!Path::new(&r.path).join("new/w.txt").exists());
    git::stash::apply(&r.path, 0).unwrap();
    assert_eq!(r.read("y.txt"), "y changed\n");
    assert_eq!(r.read("new/w.txt"), "untracked, chosen\n");

    // Nothing untracked chosen: the stash has no untracked part at all.
    r.git(&["checkout", "-q", "--", "y.txt"]);
    r.write("y.txt", "again\n");
    git::stash::save_paths(&r.path, None, true, false, false, &["y.txt".into()]).unwrap();
    assert_eq!(r.git(&["rev-list", "--parents", "-n1", "stash@{0}"]).split_whitespace().count(), 3);
    git::stash::apply(&r.path, 0).unwrap();
    assert_eq!(r.read("y.txt"), "again\n");
}

#[test]
fn discarding_an_untracked_file_removes_the_folders_it_leaves_empty() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.write("dir/keep.txt", "k\n");
    r.commit_all("base");
    r.write("dir/deep/er/new.txt", "n\n");
    r.write("other/one/new.txt", "n\n");
    git::patch::discard_files(&r.path, &["dir/deep/er/new.txt".into(), "other/one/new.txt".into()]).unwrap();
    assert!(!Path::new(&r.path).join("dir/deep").exists());
    assert!(Path::new(&r.path).join("dir/keep.txt").exists());
    assert!(!Path::new(&r.path).join("other").exists());
    // Undo brings the files back, folders and all.
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.read("dir/deep/er/new.txt"), "n\n");
}

#[test]
fn checkout_during_a_conflicted_rebase_says_so() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "topic"]);
    r.write("f.txt", "topic\n");
    r.commit_all("topic");
    r.git(&["checkout", "-q", "main"]);
    r.write("f.txt", "main\n");
    r.commit_all("main");
    r.git(&["branch", "other"]);
    r.git(&["checkout", "-q", "topic"]);
    let out = Command::new("git").args(["rebase", "main"]).current_dir(&r.path).output().unwrap();
    assert!(!out.status.success());
    let e = git::branches::checkout_branch(&r.path, "other").unwrap_err().to_string();
    assert!(e.starts_with("A rebase is in progress"), "{e}");
}

#[test]
fn checkout_during_a_paused_arbor_rebase_is_refused() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "topic"]);
    r.write("f.txt", "topic\n");
    r.commit_all("topic");
    r.git(&["checkout", "-q", "main"]);
    r.write("f.txt", "main\n");
    r.commit_all("main");
    r.git(&["checkout", "-q", "topic"]);
    let _ = git::rebase::rebase(&r.path, "main");
    assert!(git::rebase::paused(&git2::Repository::open(&r.path).unwrap()).is_some());
    let e = git::branches::checkout_branch(&r.path, "main").unwrap_err().to_string();
    assert!(e.starts_with("A rebase is paused"), "{e}");
    git::rebase::abort_rebase(&r.path).unwrap();
}

#[test]
fn partial_staging_keeps_crlf_and_non_utf8_bytes() {
    let r = Repo::new();
    let p = Path::new(&r.path);
    std::fs::write(p.join("crlf.txt"), b"a\r\nb\r\nc\r\n").unwrap();
    std::fs::write(p.join("latin1.txt"), b"caf\xe9\nx\n").unwrap();
    r.commit_all("base");
    std::fs::write(p.join("crlf.txt"), b"a\r\nB\r\nc\r\nd\r\n").unwrap();
    std::fs::write(p.join("latin1.txt"), b"caf\xe9 cr\xe8me\nx\nna\xefve\n").unwrap();

    let fd = git::diff::unstaged_file(&r.path, "crlf.txt", s()).unwrap().unwrap();
    git::patch::stage_lines(&r.path, "crlf.txt", &[pick(&fd, 0, &["d"])], s(), None).unwrap();
    assert_eq!(r.staged_content("crlf.txt"), "a\r\nb\r\nc\r\nd\r\n");
    let fd = git::diff::unstaged_file(&r.path, "crlf.txt", s()).unwrap().unwrap();
    git::patch::discard_lines(&r.path, "crlf.txt", &[pick(&fd, 0, &["b", "B"])], s(), None).unwrap();
    assert_eq!(std::fs::read(p.join("crlf.txt")).unwrap(), b"a\r\nb\r\nc\r\nd\r\n");

    let fd = git::diff::unstaged_file(&r.path, "latin1.txt", s()).unwrap().unwrap();
    git::patch::stage_lines(&r.path, "latin1.txt", &[pick(&fd, 0, &["na"])], s(), None).unwrap();
    let out = Command::new("git").args(["show", ":latin1.txt"]).current_dir(&r.path).output().unwrap();
    assert_eq!(out.stdout, b"caf\xe9\nx\nna\xefve\n");
}

#[test]
fn partial_staging_of_a_new_executable_keeps_its_mode() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("base");
    r.write("run.sh", "#!/bin/sh\necho one\necho two\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(Path::new(&r.path).join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let fd = git::diff::unstaged_file(&r.path, "run.sh", s()).unwrap().unwrap();
        git::patch::stage_lines(&r.path, "run.sh", &[pick(&fd, 0, &["#!", "one"])], s(), None).unwrap();
        assert!(r.git(&["ls-files", "-s", "run.sh"]).starts_with("100755"));
        assert_eq!(r.staged_content("run.sh"), "#!/bin/sh\necho one\n");
    }
}

// A backslash is a folder separator on Windows, and symlinks need special
// rights there.
#[cfg(unix)]
#[test]
fn discard_restores_odd_names_and_type_changes() {
    let r = Repo::new();
    r.write("back\\slash.txt", "a\n");
    r.write("t.txt", "t\n");
    r.commit_all("base");
    r.write("back\\slash.txt", "b\n");
    #[cfg(unix)]
    {
        let p = Path::new(&r.path);
        std::fs::remove_file(p.join("t.txt")).unwrap();
        std::os::unix::fs::symlink("back\\slash.txt", p.join("t.txt")).unwrap();
    }
    git::patch::discard_files(&r.path, &["back\\slash.txt".into(), "t.txt".into()]).unwrap();
    assert_eq!(r.read("back\\slash.txt"), "a\n");
    assert!(!std::fs::symlink_metadata(Path::new(&r.path).join("t.txt")).unwrap().file_type().is_symlink());
    assert_eq!(r.read("t.txt"), "t\n");
    assert_eq!(r.git(&["status", "--porcelain"]), "");
}

#[test]
fn status_pairs_moved_files_in_small_working_trees() {
    let r = Repo::new();
    r.write("docs/guide.md", &lines(30));
    r.commit_all("base");
    std::fs::rename(Path::new(&r.path).join("docs/guide.md"), Path::new(&r.path).join("docs/manual.md")).unwrap();
    let st = git::status::status(&r.path).unwrap();
    assert_eq!(st.unstaged.len(), 1, "{:?}", st.unstaged);
    assert_eq!(st.unstaged[0].status, "renamed");
    assert_eq!(st.unstaged[0].old_path.as_deref(), Some("docs/guide.md"));
}

#[test]
fn partial_stash_handles_staged_renames_deletions_and_leaves_the_rest_alone() {
    let r = Repo::new();
    r.write("a.txt", &lines(20));
    r.write("b.txt", "b\n");
    r.write("c.txt", "c\n");
    r.write("other.txt", "o\n");
    r.commit_all("base");
    r.git(&["mv", "a.txt", "moved.txt"]);
    r.write("moved.txt", &(lines(20) + "edited after the move\n"));
    std::fs::remove_file(Path::new(&r.path).join("b.txt")).unwrap();
    r.write("c.txt", "c staged\n");
    r.git(&["add", "c.txt"]);
    r.write("c.txt", "c staged\nand more\n");
    r.write("other.txt", "o changed\n");
    r.git(&["add", "other.txt"]);
    let other_mtime = std::fs::metadata(Path::new(&r.path).join("other.txt")).unwrap().modified().unwrap();

    git::stash::save_paths(&r.path, None, true, false, false, &["moved.txt".into(), "b.txt".into(), "c.txt".into()]).unwrap();
    // Only other.txt is left, untouched and still staged.
    assert_eq!(r.git(&["status", "--porcelain"]), "M  other.txt\n");
    assert_eq!(std::fs::metadata(Path::new(&r.path).join("other.txt")).unwrap().modified().unwrap(), other_mtime);
    assert_eq!(r.read("a.txt"), lines(20));
    assert_eq!(r.read("c.txt"), "c\n");

    git::stash::pop(&r.path, 0, false).unwrap();
    let st = r.git(&["status", "--porcelain"]);
    assert!(st.contains("RM a.txt -> moved.txt"), "{st}");
    assert_eq!(r.read("moved.txt"), lines(20) + "edited after the move\n");
    assert!(st.contains(" D b.txt"), "{st}");
    assert!(st.contains("MM c.txt"), "{st}");
    assert!(st.contains("M  other.txt"), "{st}");
    assert_eq!(r.staged_content("c.txt"), "c staged\n");
    assert_eq!(r.read("c.txt"), "c staged\nand more\n");

    // Keeping the index: the staged part stays, on disk too.
    r.git(&["reset", "-q", "--hard"]);
    r.write("c.txt", "c staged\n");
    r.git(&["add", "c.txt"]);
    r.write("c.txt", "c staged\nand more\n");
    git::stash::save_paths(&r.path, None, false, true, false, &["c.txt".into()]).unwrap();
    assert_eq!(r.git(&["status", "--porcelain"]), "M  c.txt\n");
    assert_eq!(r.read("c.txt"), "c staged\n");
}

#[test]
fn push_to_a_non_bare_repository_on_this_computer() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("one");
    let other = Repo::new();
    other.write("x.txt", "x\n");
    other.commit_all("theirs");
    git::branches::add_remote(&r.path, "peer", &other.path).unwrap();
    r.git(&["checkout", "-q", "-b", "feature"]);
    git::branches::create_tag(&r.path, "v1", "HEAD", None).unwrap();
    assert_eq!(git::remote::push(&r.path, Some("feature"), Some("peer"), false, false, true, false, None, None).unwrap(), "peer/feature");
    git::remote::push_tag(&r.path, "v1", "peer", None, None).unwrap();
    assert_eq!(other.git(&["rev-parse", "feature"]), r.git(&["rev-parse", "HEAD"]));
    assert_eq!(other.git(&["rev-parse", "v1"]), r.git(&["rev-parse", "HEAD"]));
    assert_eq!(r.git(&["rev-parse", "peer/feature"]), r.git(&["rev-parse", "HEAD"]));
    // Its checked-out branch refuses pushes, with a message that says why.
    r.git(&["branch", "-f", "main", "HEAD"]);
    let e = git::remote::push(&r.path, Some("main"), Some("peer"), true, false, false, false, None, None).unwrap_err().to_string();
    assert!(e.contains("checked out in the remote"), "{e}");
}

#[test]
fn tag_names_are_checked_like_folders() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("one");
    git::branches::create_tag(&r.path, "v1", "HEAD", None).unwrap();
    let e = git::branches::create_tag(&r.path, "v1/rc", "HEAD", None).unwrap_err().to_string();
    assert!(e.contains("stores tag names like folders"), "{e}");
    git::branches::create_tag(&r.path, "rel/1", "HEAD", None).unwrap();
    let e = git::branches::create_tag(&r.path, "rel", "HEAD", None).unwrap_err().to_string();
    assert!(e.contains("stores tag names like folders"), "{e}");
    assert!(git::branches::delete_tag(&r.path, "nope").unwrap_err().to_string().starts_with("There's no tag"));
}

#[test]
fn file_operations_stay_inside_the_working_tree() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("base");
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("keep.txt"), "precious\n").unwrap();
    let root = Path::new(&r.path);
    for bad in ["../x", "/etc/passwd", ".git/config", "a/../../x", ".GIT/HEAD"] {
        assert!(git::in_workdir(root, bad).is_err(), "{bad}");
    }
    assert_eq!(git::in_workdir(root, "dir/b.txt").unwrap(), root.join("dir").join("b.txt"));
    // Discarding a path that points outside the repository deletes nothing.
    let rel = format!("../{}/keep.txt", outside.path().file_name().unwrap().to_string_lossy());
    let _ = git::patch::discard_files(&r.path, std::slice::from_ref(&rel));
    assert!(outside.path().join("keep.txt").exists());
    #[cfg(unix)]
    {
        // Nor through a symlinked folder inside it.
        std::os::unix::fs::symlink(outside.path(), root.join("out")).unwrap();
        assert!(git::in_workdir(root, "out/keep.txt").is_err());
        assert!(git::patch::discard_files(&r.path, &["out/keep.txt".into()]).is_err());
        assert!(outside.path().join("keep.txt").exists());
        // An undo journal edited to point outside is refused too.
        let journal = root.join(".git/arbor/undo.json");
        git::patch::discard_files(&r.path, &["out".into()]).unwrap_or_default();
        r.write("new.txt", "n\n");
        git::patch::discard_files(&r.path, &["new.txt".into()]).unwrap();
        let text = std::fs::read_to_string(&journal).unwrap().replace("\"new.txt\"", &format!("{:?}", rel));
        std::fs::write(&journal, text).unwrap();
        assert!(git::undo::undo(&r.path).is_err());
        assert_eq!(std::fs::read_to_string(outside.path().join("keep.txt")).unwrap(), "precious\n");
    }
}

#[test]
fn refs_follow_changes_to_branches_tags_and_upstreams() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("base");
    let first = git::branches::refs(&r.path).unwrap();
    assert_eq!(first.local.len(), 1);
    // The same answer again, then each kind of change shows up.
    assert_eq!(git::branches::refs(&r.path).unwrap().local[0].oid, first.local[0].oid);
    r.git(&["tag", "v1"]);
    assert_eq!(git::branches::refs(&r.path).unwrap().tags.len(), 1);
    r.git(&["branch", "side"]);
    assert_eq!(git::branches::refs(&r.path).unwrap().local.len(), 2);
    r.write("a.txt", "b\n");
    r.commit_all("second");
    let main = git::branches::refs(&r.path).unwrap().local.into_iter().find(|b| b.name == "main").unwrap();
    assert_eq!(main.summary, "second");
    r.git(&["config", "branch.side.remote", "."]);
    r.git(&["config", "branch.side.merge", "refs/heads/main"]);
    let side = git::branches::refs(&r.path).unwrap().local.into_iter().find(|b| b.name == "side").unwrap();
    assert_eq!((side.upstream.as_deref(), side.behind), (Some("main"), 1));
}

#[test]
fn commit_view_and_listed_file_diffs_match_the_whole_commit() {
    let r = Repo::new();
    r.write("a.txt", &lines(40));
    r.write("b.txt", "one\n");
    r.write("dir/c.txt", "c\n");
    r.commit_all("base");
    // A rename with an edit, a change, an addition and a deletion.
    r.git(&["mv", "a.txt", "moved.txt"]);
    r.write("moved.txt", &lines(40).replace("line 7\n", "line seven\n"));
    r.write("b.txt", "one\ntwo\n");
    r.write("new.txt", "new\n");
    std::fs::remove_file(Path::new(&r.path).join("dir/c.txt")).unwrap();
    r.commit_all("changes");
    let head = git::status::status(&r.path).unwrap().head.unwrap();

    let info = git::log::commit_info(&r.path, &head).unwrap();
    assert_eq!(info.files.len(), 4);
    let moved = info.files.iter().find(|f| f.path == "moved.txt").unwrap();
    assert_eq!(moved.status, "renamed");
    assert_eq!(moved.old_path.as_deref(), Some("a.txt"));

    // Each listed file, compared alone, is the same as within the whole commit.
    for f in &info.files {
        let whole = git::diff::commit_file(&r.path, &head, &f.path, s()).unwrap().unwrap();
        let alone = git::diff::commit_file_listed(&r.path, &head, &f.path, f.old_path.as_deref(), true, s()).unwrap().unwrap();
        assert_eq!(serde_json::to_value(&whole).unwrap(), serde_json::to_value(&alone).unwrap(), "{}", f.path);
    }

    // The view brings the file asked for, or else the first one.
    let v = git::log::commit_view(&r.path, &head, Some("b.txt"), s()).unwrap();
    assert_eq!(v.diff.as_ref().unwrap().path, "b.txt");
    assert_eq!(v.diff.unwrap().additions, 1);
    let v = git::log::commit_view(&r.path, &head, Some("not-in-this-commit.txt"), s()).unwrap();
    assert_eq!(v.diff.unwrap().path, v.info.files[0].path);
    // Other settings compare the file again, with them.
    let wide = DiffSettings { context: Some(10), ..s() };
    let v = git::log::commit_view(&r.path, &head, Some("moved.txt"), wide).unwrap();
    let d = v.diff.unwrap();
    assert_eq!(d.status, "renamed");
    assert!(d.hunks[0].lines.len() > 15, "ten lines of context each side");

    let m = git::log::commit_message(&r.path, &head).unwrap();
    assert_eq!(m.summary, "changes");
}

#[test]
fn commit_diffs_follow_gitattributes() {
    let r = Repo::new();
    r.write(".gitattributes", "*.dat -diff\n");
    r.write("x.dat", "text\n");
    r.write("y.txt", "text\n");
    r.commit_all("base");
    r.write("x.dat", "more text\n");
    r.write("y.txt", "more text\n");
    r.commit_all("change");
    let head = git::status::status(&r.path).unwrap().head.unwrap();
    let v = git::log::commit_view(&r.path, &head, Some("x.dat"), s()).unwrap();
    assert!(v.diff.unwrap().binary, "-diff marks it binary");
    let y = git::diff::commit_file_listed(&r.path, &head, "y.txt", None, true, s()).unwrap().unwrap();
    assert!(!y.binary);
    assert_eq!(y.additions, 1);
}

#[test]
fn log_depth_says_how_much_history_to_load() {
    let r = Repo::new();
    for i in 0..30 {
        r.write("f.txt", &format!("{i}\n"));
        r.commit_all(&format!("c{i}"));
    }
    r.git(&["checkout", "-qb", "side", "HEAD~20"]);
    r.write("side.txt", "s\n");
    r.commit_all("side");
    r.git(&["checkout", "-q", "main"]);
    let log = git::log::log(&r.path, "all", 1000).unwrap();
    let oldest = log.rows.last().unwrap().oid.clone();
    let depth = git::log::log_depth(&r.path, "all", &oldest, 1000).unwrap().unwrap();
    assert!(depth <= 31);
    // Loading that many includes it.
    assert!(git::log::log(&r.path, "all", depth).unwrap().rows.iter().any(|c| c.oid == oldest));
    let side = git::branches::resolve(&git::open(&r.path).unwrap(), "side").unwrap().to_string();
    assert_eq!(git::log::log_depth(&r.path, "main", &side, 1000).unwrap(), None, "not on main");
    assert_eq!(git::log::log_depth(&r.path, "all", &oldest, 5).unwrap(), None, "deeper than asked");
}

#[test]
fn search_by_path_matches_git_log() {
    let r = Repo::new();
    r.write("src/a/one.txt", "1\n");
    r.write("src/b/two.txt", "2\n");
    r.write("docs/readme.md", "r\n");
    r.commit_all("first");
    r.write("src/a/one.txt", "1.1\n");
    r.commit_all("edit one");
    r.write("docs/readme.md", "r2\n");
    r.commit_all("docs only");
    std::fs::remove_file(Path::new(&r.path).join("src/b/two.txt")).unwrap();
    r.commit_all("remove two");
    r.write("src/b/two.txt", "back\n");
    r.write("src/a/deeper/x.txt", "x\n");
    r.commit_all("two back, x");
    // A file that becomes a folder.
    r.write("thing", "file\n");
    r.commit_all("thing file");
    std::fs::remove_file(Path::new(&r.path).join("thing")).unwrap();
    r.write("thing/inside.txt", "folder\n");
    r.commit_all("thing folder");
    for p in ["src", "src/a", "src/a/one.txt", "src/b/two.txt", "src/a/deeper", "docs", "thing", "nope", "src/a/"] {
        let found = git::log::search(&r.path, "all", &serde_json::from_str(&format!(r#"{{"path":"{p}"}}"#)).unwrap(), 100).unwrap();
        let mut got: Vec<String> = found.rows.iter().map(|c| c.summary.clone()).collect();
        let mut want: Vec<String> = r.git(&["log", "--all", "--format=%s", "--", p.trim_end_matches('/')]).lines().map(str::to_string).collect();
        got.sort();
        want.sort();
        assert_eq!(got, want, "path {p}");
    }
}

#[test]
fn file_history_matches_git_log() {
    let r = Repo::new();
    r.write("a/b/c.txt", "1\n");
    r.write("other.txt", "o\n");
    r.commit_all("add");
    for i in 2..6 {
        r.write("other.txt", &format!("o{i}\n"));
        r.commit_all(&format!("other {i}"));
        r.write("a/b/c.txt", &format!("{i}\n"));
        r.commit_all(&format!("c {i}"));
    }
    std::fs::remove_file(Path::new(&r.path).join("a/b/c.txt")).unwrap();
    r.commit_all("remove c");
    r.write("a/b/c.txt", "again\n");
    r.commit_all("c again");
    let h: Vec<String> = git::log::file_history(&r.path, "a/b/c.txt", 50).unwrap().into_iter().map(|e| e.commit.summary).collect();
    let want: Vec<String> = r.git(&["log", "--format=%s", "--", "a/b/c.txt"]).lines().map(str::to_string).collect();
    // The removal isn't a version of the file; its earlier life is shown too, like git does.
    assert_eq!(h, want.into_iter().filter(|s| s != "remove c").collect::<Vec<_>>());
    let h2: Vec<String> = git::log::file_history(&r.path, "other.txt", 50).unwrap().into_iter().map(|e| e.commit.summary).collect();
    let want2: Vec<String> = r.git(&["log", "--format=%s", "--", "other.txt"]).lines().map(str::to_string).collect();
    assert_eq!(h2, want2);
}

#[test]
fn file_history_includes_the_branch_a_file_came_from() {
    let r = Repo::new();
    r.write("base.txt", "b\n");
    r.commit_all("base");
    r.git(&["checkout", "-qb", "feature"]);
    r.write("feat.txt", "1\n");
    r.commit_all("feat add");
    r.write("feat.txt", "2\n");
    r.commit_all("feat edit");
    r.git(&["checkout", "-q", "main"]);
    r.write("base.txt", "b2\n");
    r.commit_all("main edit");
    r.git(&["merge", "-q", "--no-ff", "--no-edit", "feature"]);
    let h: Vec<String> = git::log::file_history(&r.path, "feat.txt", 50).unwrap().into_iter().map(|e| e.commit.summary).collect();
    assert_eq!(h, vec!["feat edit", "feat add"], "the merge only brought it over");
}

/// A bare "origin", repository `a` pushing to it and a clone `b` (main
/// tracking origin/main).
fn origin_and_clone() -> (Repo, tempfile::TempDir, tempfile::TempDir, String) {
    let bare = tempfile::tempdir().unwrap();
    let bare_path = bare.path().to_string_lossy().to_string();
    Command::new("git").args(["init", "-q", "--bare", "-b", "main", &bare_path]).output().unwrap();
    let a = Repo::new();
    a.write("f.txt", "1\n2\n3\n");
    a.write("g.txt", "g\n");
    a.commit_all("one");
    git::branches::add_remote(&a.path, "origin", &bare_path).unwrap();
    git::remote::push(&a.path, None, None, false, false, true, false, None, None).unwrap();
    let dest = tempfile::tempdir().unwrap();
    let b = dest.path().join("b").to_string_lossy().to_string();
    git::repo::clone_repo(&bare_path, &b, false, None, None).unwrap();
    for (k, v) in [("user.name", "B"), ("user.email", "b@example.com")] {
        Command::new("git").args(["config", k, v]).current_dir(&b).output().unwrap();
    }
    (a, bare, dest, b)
}

fn git_in(dir: &str, args: &[&str]) -> String {
    let o = Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).to_string()
}

#[test]
fn pull_from_another_remote_branch_by_merge_or_rebase() {
    let (a, _bare, _dest, b) = origin_and_clone();
    // On origin: a feature branch with a new file.
    a.git(&["checkout", "-qb", "feature"]);
    a.write("feature.txt", "f\n");
    a.commit_all("feature work");
    git::remote::push(&a.path, Some("feature"), Some("origin"), false, false, true, false, None, None).unwrap();

    // b has its own commit on main, then pulls origin/feature (never fetched yet).
    std::fs::write(Path::new(&b).join("g.txt"), "g from b\n").unwrap();
    git_in(&b, &["commit", "-qam", "b's work"]);
    let p = git::remote::pull_from(&b, Some("origin/feature"), false, false, None, None).unwrap();
    assert_eq!(p.result, "merged");
    assert_eq!(p.from, "origin/feature");
    assert!(Path::new(&b).join("feature.txt").exists());
    let subject = git_in(&b, &["log", "-1", "--format=%s"]);
    assert_eq!(subject.trim(), "Merge remote-tracking branch 'origin/feature'");
    assert_eq!(git_in(&b, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(), "main");
    // Its upstream is still origin/main.
    assert_eq!(git::status::status(&b).unwrap().upstream.as_deref(), Some("origin/main"));

    // Again by rebase: b's commits go on top of the new feature commit.
    a.write("feature.txt", "f2\n");
    a.commit_all("more feature work");
    git::remote::push(&a.path, Some("feature"), Some("origin"), false, false, false, false, None, None).unwrap();
    git_in(&b, &["reset", "-q", "--hard", "HEAD~1"]);
    let p = git::remote::pull_from(&b, Some("origin/feature"), true, false, None, None).unwrap();
    assert_eq!(p.result, "rebased");
    let log = git_in(&b, &["log", "--format=%s"]);
    assert_eq!(log.lines().take(3).collect::<Vec<_>>(), vec!["b's work", "more feature work", "feature work"]);
    let undo = git::undo::list(&b).unwrap();
    assert_eq!(undo[0].label, "Pull origin/feature into main with rebase");

    // Not a remote branch.
    assert!(git::remote::pull_from(&b, Some("nowhere/main"), false, false, None, None).is_err());
    assert!(git::remote::pull_from(&b, Some("origin/no-such-branch"), false, false, None, None).is_err());
}

#[test]
fn pull_stashes_local_changes_when_asked() {
    let (a, _bare, _dest, b) = origin_and_clone();
    a.write("f.txt", "1\n2 from a\n3\n");
    a.commit_all("a edits line 2");
    git::remote::push(&a.path, None, None, false, false, false, false, None, None).unwrap();
    std::fs::write(Path::new(&b).join("g.txt"), "g\nlocal\n").unwrap();
    git_in(&b, &["commit", "-qam", "b commit"]); // diverged: needs a merge
    std::fs::write(Path::new(&b).join("g.txt"), "g\nlocal\nuncommitted\n").unwrap();

    // Without autostash the merge refuses (and nothing changes).
    assert!(git::remote::pull_from(&b, None, false, false, None, None).is_err());
    assert_eq!(checked_out(&Path::new(&b).join("g.txt")), "g\nlocal\nuncommitted\n");
    // With it: merged, and the changes are back, with no stash left.
    let p = git::remote::pull_from(&b, None, false, true, None, None).unwrap();
    assert_eq!(p.result, "merged");
    assert_eq!(p.stash.as_deref(), Some("restored"));
    assert_eq!(checked_out(&Path::new(&b).join("g.txt")), "g\nlocal\nuncommitted\n");
    assert_eq!(checked_out(&Path::new(&b).join("f.txt")), "1\n2 from a\n3\n");
    assert!(git::stash::list(&b).unwrap().is_empty());

    // The pull itself conflicts: the changes wait in the stash list.
    a.write("f.txt", "1\n2 again from a\n3\n");
    a.commit_all("a edits line 2 again");
    git::remote::push(&a.path, None, None, false, false, false, false, None, None).unwrap();
    std::fs::write(Path::new(&b).join("f.txt"), "1\n2 from b\n3\n").unwrap();
    git_in(&b, &["commit", "-qm", "b edits line 2", "--", "f.txt"]);
    let p = git::remote::pull_from(&b, None, false, true, None, None).unwrap();
    assert_eq!(p.result, "conflicts");
    assert_eq!(p.stash.as_deref(), Some("kept"));
    assert_eq!(git::stash::list(&b).unwrap().len(), 1);
    git::merge::abort(&b).unwrap();
    git::stash::pop(&b, 0, true).unwrap();
    assert_eq!(checked_out(&Path::new(&b).join("g.txt")), "g\nlocal\nuncommitted\n");
}

#[test]
fn pull_autostash_edge_cases() {
    let (a, _bare, _dest, b) = origin_and_clone();
    // Fast-forward with changes in the same file the pull changes.
    a.write("f.txt", "1\n2 from a\n3\n");
    a.commit_all("a edits line 2");
    git::remote::push(&a.path, None, None, false, false, false, false, None, None).unwrap();
    std::fs::write(Path::new(&b).join("f.txt"), "1\n2\n3\n4 local\n").unwrap();
    let p = git::remote::pull_from(&b, None, false, true, None, None).unwrap();
    assert_eq!(p.result, "fast-forward");
    assert_eq!(p.stash.as_deref(), Some("restored"));
    assert_eq!(checked_out(&Path::new(&b).join("f.txt")), "1\n2 from a\n3\n4 local\n");

    // Putting the changes back conflicts: they're marked, and kept in the stash list.
    a.write("f.txt", "1\n2 from a\n3\n4 from a\n");
    a.commit_all("a adds line 4");
    git::remote::push(&a.path, None, None, false, false, false, false, None, None).unwrap();
    let p = git::remote::pull_from(&b, None, false, true, None, None).unwrap();
    assert_eq!(p.result, "fast-forward");
    assert_eq!(p.stash.as_deref(), Some("conflicted"));
    assert_eq!(git::stash::list(&b).unwrap().len(), 1);
    assert!(checked_out(&Path::new(&b).join("f.txt")).contains("<<<<<<<"));
    git_in(&b, &["reset", "-q", "--hard"]);
    git::stash::drop(&b, 0).unwrap();

    // An untracked file where the pull adds one: refused, nothing lost, nothing left stashed.
    a.write("new.txt", "from a\n");
    a.commit_all("a adds new.txt");
    git::remote::push(&a.path, None, None, false, false, false, false, None, None).unwrap();
    std::fs::write(Path::new(&b).join("new.txt"), "mine\n").unwrap();
    std::fs::write(Path::new(&b).join("g.txt"), "g\nlocal\n").unwrap();
    assert!(git::remote::pull_from(&b, None, false, true, None, None).is_err());
    assert_eq!(checked_out(&Path::new(&b).join("new.txt")), "mine\n");
    assert_eq!(checked_out(&Path::new(&b).join("g.txt")), "g\nlocal\n");
    assert!(git::stash::list(&b).unwrap().is_empty());

    // Nothing to pull: nothing is stashed either.
    std::fs::remove_file(Path::new(&b).join("new.txt")).unwrap();
    git::remote::pull_from(&b, None, false, true, None, None).unwrap();
    let p = git::remote::pull_from(&b, None, false, true, None, None).unwrap();
    assert_eq!(p.result, "up-to-date");
    assert_eq!(p.stash, None);
}

#[test]
fn checkout_remote_branch_never_switches_to_an_unrelated_local_one() {
    let (a, bare, _dest, b) = origin_and_clone();
    // A second remote, "up/stream" (with a slash), carrying its own "main".
    a.git(&["checkout", "-qb", "side"]);
    a.write("side.txt", "s\n");
    a.commit_all("side work");
    let bare2 = tempfile::tempdir().unwrap();
    let bare2_path = bare2.path().to_string_lossy().to_string();
    Command::new("git").args(["init", "-q", "--bare", "-b", "main", &bare2_path]).output().unwrap();
    git_in(&a.path, &["push", "-q", &bare2_path, "side:main", "side:topic"]);
    git::branches::add_remote(&b, "up/stream", &bare2_path).unwrap();
    git_in(&b, &["fetch", "-q", "up/stream"]);
    let _ = bare;

    // "topic" doesn't exist locally: created from the right remote, tracking it, and undoable.
    let name = git::branches::checkout_remote(&b, "up/stream/topic", None).unwrap();
    assert_eq!(name, "topic");
    assert_eq!(git::status::status(&b).unwrap().upstream.as_deref(), Some("up/stream/topic"));
    assert!(git::undo::list(&b).unwrap().iter().any(|e| e.label == "Create branch topic"));
    // Again: it's already there, tracking it, so this just switches back to it.
    git_in(&b, &["checkout", "-q", "main"]);
    assert_eq!(git::branches::checkout_remote(&b, "up/stream/topic", None).unwrap(), "topic");

    // "main" exists but tracks origin/main: refused, not a silent switch to the wrong branch.
    git_in(&b, &["checkout", "-q", "main"]);
    let e = git::branches::checkout_remote(&b, "up/stream/main", None).unwrap_err().to_string();
    assert!(e.starts_with("EXISTS:") && e.contains("tracking origin/main"), "{e}");
    assert_eq!(git_in(&b, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(), "main");
    // Under another name it works.
    assert_eq!(git::branches::checkout_remote(&b, "up/stream/main", Some("stream-main")).unwrap(), "stream-main");
    assert!(Path::new(&b).join("side.txt").exists());
}

#[test]
fn files_with_markers_finds_unresolved_conflicts_only() {
    let r = Repo::new();
    r.write("a.txt", "x\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> other\n");
    r.write("b.txt", "fine\n");
    r.write("c.txt", "x\r\n<<<<<<<\r\nm\r\n=======\r\nt\r\n>>>>>>>\r\n");
    // Lines that only look alike (indented, or longer runs) aren't markers.
    r.write("d.txt", "  <<<<<<< quoted\n<<<<<<<< eight\n");
    let all = ["a.txt", "b.txt", "c.txt", "d.txt", "missing.txt"].map(String::from).to_vec();
    assert_eq!(git::conflict::files_with_markers(&r.path, &all).unwrap(), vec!["a.txt".to_string(), "c.txt".to_string()]);
}

#[test]
fn pull_prunes_branches_deleted_on_the_remote() {
    let (a, _bare, _dest, b) = origin_and_clone();
    // A topic branch on origin, checked out in b so b tracks it.
    a.git(&["checkout", "-qb", "topic"]);
    a.write("t.txt", "t\n");
    a.commit_all("topic work");
    git::remote::push(&a.path, Some("topic"), Some("origin"), false, false, true, false, None, None).unwrap();
    git_in(&b, &["fetch", "-q"]);
    git::branches::checkout_remote(&b, "origin/topic", None).unwrap();
    git_in(&b, &["checkout", "-q", "main"]);

    // Merged and deleted on origin (as a merged pull request is), with a new commit on main.
    a.git(&["checkout", "-q", "main"]);
    a.write("m.txt", "m\n");
    a.commit_all("main moves on");
    git::remote::push(&a.path, Some("main"), Some("origin"), false, false, false, false, None, None).unwrap();
    git_in(&a.path, &["push", "-q", "origin", "--delete", "topic"]);

    // A plain pull, no Fetch first: topic's upstream is now marked gone.
    git::remote::pull(&b, false, None, None).unwrap();
    let refs = git::branches::refs(&b).unwrap();
    let topic = refs.local.iter().find(|x| x.name == "topic").unwrap();
    assert!(topic.upstream_gone, "topic should be marked gone after the pull");
    assert!(!refs.remotes.iter().flat_map(|r| &r.branches).any(|x| x.full_name == "origin/topic"));
}

#[test]
fn fetch_reports_new_commits_on_every_branch() {
    let (a, _bare, _dest, b) = origin_and_clone();
    let fetch = |b: &str| git::remote::fetch(b, None, true, None, None).unwrap();
    assert!(fetch(&b).is_empty(), "nothing new right after cloning");

    // Two commits on main, a new branch with one commit of its own, all while b sits on main.
    a.write("m1.txt", "1\n");
    a.commit_all("m1");
    a.write("m2.txt", "2\n");
    a.commit_all("m2");
    git_in(&a.path, &["push", "-q", "origin", "main"]);
    a.git(&["checkout", "-qb", "feature"]);
    a.write("f.txt", "f\n");
    a.commit_all("f");
    git_in(&a.path, &["push", "-q", "origin", "feature"]);
    let news = fetch(&b);
    let by = |n: &str| news.iter().find(|x| x.name == n).cloned().unwrap();
    assert_eq!(news.len(), 2, "{news:?}");
    assert_eq!((by("origin/main").commits, by("origin/main").created, by("origin/main").forced), (2, false, false));
    assert_eq!((by("origin/feature").commits, by("origin/feature").created), (1, true));
    assert_eq!(news[0].name, "origin/main", "most commits first");

    // A force push that drops a commit and adds one: reported as forced, with its new commit.
    a.git(&["reset", "-q", "--hard", "HEAD~1"]);
    a.write("h.txt", "h\n");
    a.commit_all("h");
    git_in(&a.path, &["push", "-q", "-f", "origin", "feature"]);
    let news = fetch(&b);
    assert_eq!(news.len(), 1);
    assert!(news[0].forced && news[0].commits == 1 && !news[0].created, "{news:?}");
    // And nothing again: the next fetch is quiet.
    assert!(fetch(&b).is_empty());
}

#[test]
fn concurrent_fetches_of_one_repository_all_succeed() {
    let (a, _bare, _dest, b) = origin_and_clone();
    // Plenty of branches on origin, changed between rounds, so each fetch has refs to write and prune.
    for round in 0..4 {
        let head = git_in(&a.path, &["rev-parse", "HEAD"]).trim().to_string();
        let mut stdin = String::new();
        for i in 0..60 {
            stdin.push_str(&format!("update refs/heads/b{round}-{i} {head}\n"));
            if round > 0 {
                stdin.push_str(&format!("delete refs/heads/b{}-{i}\n", round - 1));
            }
        }
        let mut child = Command::new("git").args(["update-ref", "--stdin"]).current_dir(&a.path).stdin(std::process::Stdio::piped()).spawn().unwrap();
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), stdin.as_bytes()).unwrap();
        child.wait().unwrap();
        git_in(&a.path, &["push", "-q", "--prune", "origin", "refs/heads/*:refs/heads/*"]);
        // Four fetches at once, as Fetch all, the background fetch and an editor's auto-fetch can be.
        let errors: Vec<String> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..4).map(|_| s.spawn(|| git::remote::fetch(&b, None, true, None, None).err().map(|e| e.to_string()))).collect();
            hs.into_iter().filter_map(|h| h.join().unwrap()).collect()
        });
        assert!(errors.is_empty(), "round {round}: {errors:?}");
    }
}

#[test]
fn fetch_waits_out_another_programs_lock_and_explains_a_stale_one() {
    let (a, _bare, _dest, b) = origin_and_clone();
    a.write("n.txt", "n\n");
    a.commit_all("new on main");
    git_in(&a.path, &["push", "-q", "origin", "main"]);
    // Another program holds origin/main's lock for a moment, then lets go.
    let lock = Path::new(&b).join(".git/refs/remotes/origin/main.lock");
    std::fs::write(&lock, "").unwrap();
    let l2 = lock.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        std::fs::remove_file(l2).unwrap();
    });
    let news = git::remote::fetch(&b, None, true, None, None).unwrap();
    t.join().unwrap();
    assert_eq!(news.len(), 1, "the fetch went through once the lock was gone");

    // A lock nobody removes (a crashed Git): a clear message naming the file.
    a.write("n.txt", "n2\n");
    a.commit_all("again");
    git_in(&a.path, &["push", "-q", "origin", "main"]);
    std::fs::write(&lock, "").unwrap();
    let e = git::remote::fetch(&b, None, true, None, None).unwrap_err().to_string();
    assert!(e.contains("Another Git program") && e.contains("main.lock"), "{e}");
}

#[test]
fn squash_merge_stages_the_branch_as_one_change() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "feature"]);
    r.write("g.txt", "g\n");
    r.commit_all("add g");
    r.write("g.txt", "g2\n");
    r.commit_all("tweak g");
    r.git(&["checkout", "-q", "main"]);
    r.write("h.txt", "h\n");
    r.commit_all("main work");

    // From another branch: main is checked out first.
    r.git(&["checkout", "-q", "feature"]);
    let m = git::merge::squash_into(&r.path, "feature", "main").unwrap();
    assert_eq!(m.result, "squashed");
    assert_eq!(r.git(&["rev-parse", "--abbrev-ref", "HEAD"]).trim(), "main");
    let st = git::status::status(&r.path).unwrap();
    assert_eq!(st.state, "squash");
    assert_eq!(st.staged.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), vec!["g.txt"]);
    assert_eq!(st.merge_message.as_deref(), Some("Squash feature into main\n\n* add g\n* tweak g"));
    git::commit::commit(&r.path, "Feature, squashed", false, false).unwrap();
    // One parent: the branch's commits aren't on main.
    assert_eq!(r.git(&["rev-list", "--parents", "-1", "HEAD"]).split_whitespace().count(), 2);
    assert_eq!(r.subjects(), vec!["Feature, squashed", "main work", "base"]);
    assert_eq!(r.read("g.txt"), "g2\n");
    assert_eq!(git::status::status(&r.path).unwrap().state, "clean");
    assert!(!Path::new(&r.path).join(".git/SQUASH_MSG").exists());
    assert_eq!(git::merge::squash_into(&r.path, "main", "main").unwrap().result, "up-to-date");

    // A conflict stops it; aborting puts everything back.
    r.git(&["checkout", "-q", "-b", "other", "HEAD~1"]);
    r.write("g.txt", "other\n");
    r.commit_all("other g");
    let m = git::merge::squash_into(&r.path, "other", "main").unwrap();
    assert_eq!((m.result, m.conflicts.clone()), ("conflicts", vec!["g.txt".to_string()]));
    assert_eq!(git::status::status(&r.path).unwrap().state, "squash");
    assert!(git::commit::commit(&r.path, "nope", false, false).is_err());
    git::merge::abort(&r.path).unwrap();
    let st = git::status::status(&r.path).unwrap();
    assert_eq!((st.state, st.staged.len(), st.conflicted.len()), ("clean", 0, 0));
    assert_eq!(r.read("g.txt"), "g2\n");

    // Undo takes a squash back too, and a lone commit keeps its message.
    r.git(&["checkout", "-q", "-b", "one", "main"]);
    r.write("k.txt", "k\n");
    r.commit_all("add k\n\nwith a body");
    git::merge::squash_into(&r.path, "one", "main").unwrap();
    assert_eq!(git::status::status(&r.path).unwrap().merge_message.as_deref(), Some("add k\n\nwith a body"));
    git::undo::undo(&r.path).unwrap();
    assert!(!Path::new(&r.path).join("k.txt").exists());
}

#[test]
fn deletes_a_branch_on_a_remote_whose_name_has_a_slash() {
    let r = Repo::new();
    let d = tempfile::tempdir().unwrap();
    let bare = d.path().join("team.git");
    assert!(Command::new("git").args(["init", "-q", "--bare"]).arg(&bare).status().unwrap().success());
    r.write("a.txt", "one\n");
    r.commit_all("Start");
    r.git(&["remote", "add", "team/origin", bare.to_str().unwrap()]);
    r.git(&["branch", "feature/x"]);
    git::remote::push(&r.path, Some("feature/x"), Some("team/origin"), false, false, true, false, None, None).unwrap();
    assert!(r.git(&["branch", "-r"]).contains("team/origin/feature/x"));
    // "team/origin/feature/x" is branch feature/x of remote team/origin, not
    // branch origin/feature/x of a remote called "team".
    git::remote::delete_remote_branch(&r.path, "team/origin/feature/x", None, None).unwrap();
    let on_server = Command::new("git").arg("--git-dir").arg(&bare).args(["branch", "--list", "feature/x"]).output().unwrap();
    assert!(String::from_utf8_lossy(&on_server.stdout).trim().is_empty(), "deleted on the server");
    assert!(!r.git(&["branch", "-r"]).contains("team/origin/feature/x"));
    assert!(git::remote::delete_remote_branch(&r.path, "nowhere/x", None, None).is_err());
}

#[test]
fn file_history_finds_old_name_changes_merged_after_the_rename() {
    // A branch made before a rename, worked on after it and then merged: its
    // commits use the old name but come before the rename by date.
    let r = Repo::new();
    let at = |r: &Repo, when: &str, args: &[&str]| {
        let out = Command::new("git").args(args).current_dir(&r.path).env("GIT_AUTHOR_DATE", when).env("GIT_COMMITTER_DATE", when).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    r.write("old.txt", &lines(40));
    r.git(&["add", "-A"]);
    at(&r, "2024-01-01T10:00:00", &["commit", "-q", "-m", "Add old.txt"]);
    r.git(&["branch", "side"]);
    r.git(&["mv", "old.txt", "new.txt"]);
    at(&r, "2024-01-02T10:00:00", &["commit", "-q", "-m", "Rename to new.txt"]);
    r.git(&["checkout", "-q", "side"]);
    r.write("old.txt", &lines(40).replace("line 3\n", "line three\n"));
    r.git(&["add", "-A"]);
    at(&r, "2024-01-03T10:00:00", &["commit", "-q", "-m", "Edit on the side"]);
    r.git(&["checkout", "-q", "main"]);
    at(&r, "2024-01-04T10:00:00", &["merge", "-q", "--no-edit", "side"]);
    assert!(r.read("new.txt").contains("line three"), "the merge followed the rename");
    let h: Vec<(String, String)> = git::log::file_history(&r.path, "new.txt", 50).unwrap().into_iter().map(|e| (e.commit.summary, e.path)).collect();
    assert_eq!(
        h,
        vec![
            ("Edit on the side".to_string(), "old.txt".to_string()),
            ("Rename to new.txt".to_string(), "new.txt".to_string()),
            ("Add old.txt".to_string(), "old.txt".to_string()),
        ]
    );
}

#[test]
fn cherry_pick_and_revert_several_commits_at_once() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.write("f.txt", "base\n");
    r.commit_all("base");
    r.git(&["checkout", "-q", "-b", "side"]);
    for (n, file) in [("one", "1.txt"), ("two", "2.txt"), ("three", "3.txt")] {
        r.write(file, &format!("{n}\n"));
        r.git(&["add", "-A"]);
        r.git(&["-c", "user.name=Someone Else", "-c", "user.email=else@example.com", "commit", "-q", "-m", n]);
    }
    let side: Vec<String> = r.git(&["log", "--format=%H", "-3", "--reverse"]).lines().map(str::to_string).collect();
    r.git(&["checkout", "-q", "main"]);
    r.write("a.txt", "a on main\n");
    r.commit_all("main change");
    let before = r.git(&["rev-parse", "HEAD"]).trim().to_string();

    // Picked oldest first, keeping their authors; one Undo takes them all back.
    let out = git::rebase::apply_commits(&r.path, &[side[0].clone(), side[2].clone()], false).unwrap();
    assert_eq!(out.result, "rebased");
    assert_eq!(r.subjects(), vec!["three", "one", "main change", "base"]);
    assert_eq!(r.git(&["log", "-1", "--format=%an"]).trim(), "Someone Else");
    assert!(!Path::new(&r.path).join("2.txt").exists());
    assert_eq!(r.git(&["symbolic-ref", "--short", "HEAD"]).trim(), "main");
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.git(&["rev-parse", "HEAD"]).trim(), before);

    // Reverting several, newest first, makes one revert commit each, by you.
    r.write("a.txt", "a\nmore\n");
    r.commit_all("more");
    r.write("b.txt", "b\n");
    r.commit_all("add b");
    let mine: Vec<String> = r.git(&["log", "--format=%H", "-2"]).lines().map(str::to_string).collect();
    let out = git::rebase::apply_commits(&r.path, &mine, true).unwrap();
    assert_eq!(out.result, "rebased");
    assert_eq!(&r.subjects()[..2], &["Revert \"more\"".to_string(), "Revert \"add b\"".to_string()]);
    assert!(r.git(&["log", "-1", "--format=%B"]).contains(&format!("This reverts commit {}.", mine[1])));
    assert_eq!(r.git(&["log", "-1", "--format=%an"]).trim(), "Test");
    assert_eq!(r.read("a.txt"), "a on main\n");
    assert!(!Path::new(&r.path).join("b.txt").exists());

    // A conflict pauses it; Continue finishes, and the banner knows where it is.
    r.write("f.txt", "changed on main\n");
    r.commit_all("main edits f");
    r.git(&["checkout", "-q", "side"]);
    r.write("f.txt", "changed on side\n");
    r.commit_all("side edits f");
    r.write("4.txt", "4\n");
    r.commit_all("four");
    let two: Vec<String> = r.git(&["log", "--format=%H", "-2", "--reverse"]).lines().map(str::to_string).collect();
    r.git(&["checkout", "-q", "main"]);
    let out = git::rebase::apply_commits(&r.path, &two, false).unwrap();
    assert_eq!(out.result, "conflicts");
    let info = git::status::status(&r.path).unwrap().paused_rebase.unwrap();
    assert_eq!((info.step, info.total, info.label.as_str()), (1, 2, "Cherry-pick 2 commits into main"));
    // Nothing picked yet: "mine" is just the branch, not "rebased so far".
    assert_eq!(git::conflict::conflict_file(&r.path, "f.txt").unwrap().ours_label, "main");
    git::conflict::resolve_with_content(&r.path, "f.txt", "both\n").unwrap();
    assert_eq!(git::rebase::continue_rebase(&r.path).unwrap().result, "rebased");
    assert_eq!(&r.subjects()[..2], &["four".to_string(), "side edits f".to_string()]);
    assert_eq!(r.read("f.txt"), "both\n");
    assert!(r.git(&["status", "--porcelain"]).trim().is_empty());

    // Reverting a commit whose changes later commits built on pauses too, as a revert.
    let edit = r.git(&["log", "--format=%H", "-1", "--grep=main edits f"]).trim().to_string();
    let out = git::rebase::apply_commits(&r.path, &[edit], true).unwrap();
    assert_eq!(out.result, "conflicts");
    assert!(!Path::new(&r.path).join(".git/REVERT_HEAD").exists());
    git::merge::abort(&r.path).unwrap();
    assert!(r.git(&["status", "--porcelain"]).trim().is_empty());

    // Merge commits and a dirty working copy are refused up front.
    r.write("a.txt", "dirty\n");
    assert!(git::rebase::apply_commits(&r.path, &two, false).is_err());
}

#[test]
fn apply_or_undo_one_files_changes_from_a_commit_or_stash() {
    let r = Repo::new();
    r.write("f.txt", &lines(10));
    r.write("g.txt", "g\n");
    r.commit_all("base");
    r.write("f.txt", &lines(10).replace("line 2\n", "line two\n"));
    r.write("g.txt", "g changed\n");
    r.commit_all("edit f and g");
    let c = r.git(&["rev-parse", "HEAD"]).trim().to_string();

    // Undo just f's changes, keeping an unrelated edit further down the file.
    r.write("f.txt", &lines(10).replace("line 2\n", "line two\n").replace("line 9\n", "line nine\n"));
    git::files::apply_file_changes(&r.path, &c, "f.txt", None, true).unwrap();
    assert_eq!(r.read("f.txt"), lines(10).replace("line 9\n", "line nine\n"));
    assert_eq!(r.read("g.txt"), "g changed\n");
    // …and apply them again; Undo puts the file back as it was before.
    git::files::apply_file_changes(&r.path, &c, "f.txt", None, false).unwrap();
    assert_eq!(r.read("f.txt"), lines(10).replace("line 2\n", "line two\n").replace("line 9\n", "line nine\n"));
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.read("f.txt"), lines(10).replace("line 9\n", "line nine\n"));

    // Changes that no longer fit are refused, and nothing changes.
    r.write("f.txt", "something else entirely\n");
    assert!(git::files::apply_file_changes(&r.path, &c, "f.txt", None, true).is_err());
    assert_eq!(r.read("f.txt"), "something else entirely\n");
    r.git(&["checkout", "--", "f.txt"]);

    // From a stash: one file's changes, and a new file it kept.
    r.write("g.txt", "g from stash\n");
    r.write("new.txt", "new\n");
    git::stash::save(&r.path, Some("wip"), true, false, false).unwrap();
    let stash = r.git(&["rev-parse", "stash@{0}"]).trim().to_string();
    assert_eq!(r.read("g.txt"), "g changed\n");
    git::files::apply_file_changes(&r.path, &stash, "g.txt", None, false).unwrap();
    assert_eq!(r.read("g.txt"), "g from stash\n");
    assert!(!Path::new(&r.path).join("new.txt").exists());
    git::files::apply_file_changes(&r.path, &stash, "new.txt", None, false).unwrap();
    assert_eq!(r.read("new.txt"), "new\n");
    // The stash is still there.
    assert_eq!(git::stash::list(&r.path).unwrap().len(), 1);
}

#[test]
fn very_wide_histories_send_only_the_lanes_history_draws() {
    let r = Repo::new();
    r.write("f.txt", "base\n");
    r.commit_all("base");
    // Every branch's newest commit comes before any of their first ones, so
    // each needs a lane of its own at once: 24 side by side.
    let commit_at = |msg: &str, t: u64| {
        r.git(&["add", "-A"]);
        let date = format!("{t} +0000");
        let out = Command::new("git").args(["commit", "-q", "-m", msg]).current_dir(&r.path)
            .env("GIT_COMMITTER_DATE", &date).env("GIT_AUTHOR_DATE", &date).output().unwrap();
        assert!(out.status.success());
    };
    for i in 0..24u64 {
        r.git(&["checkout", "-q", "-b", &format!("b{i}"), "main"]);
        r.write(&format!("{i}.txt"), "x\n");
        commit_at(&format!("start {i}"), 1_700_000_000 + i);
        r.write(&format!("{i}.txt"), "y\n");
        commit_at(&format!("finish {i}"), 1_700_100_000 + i);
    }
    let log = git::log::log(&r.path, "all", 100).unwrap();
    let cap = git::log::GRAPH_LANES;
    // The true width is kept (History caps what it draws by it)...
    assert!(log.rows.iter().any(|row| row.graph.width > cap));
    // ...but no line goes past the lanes that are drawn, and lines from
    // beyond them end at the edge.
    assert!(log.rows.iter().all(|row| row.graph.segs.iter().all(|s| s[0] <= cap && s[1] <= cap)));
    assert!(log.rows.iter().any(|row| row.graph.segs.iter().any(|s| s[0] == cap || s[1] == cap)));
}

// ------------------------------------------------- undo never loses anything

#[test]
fn undoing_a_pick_revert_or_pull_takes_its_changes_away_too() {
    let r = Repo::new();
    r.write("a.txt", &lines(8));
    r.write("mine.txt", "mine\n");
    r.commit_all("one");
    r.git(&["checkout", "-q", "-b", "side"]);
    r.write("b.txt", "b\n");
    r.commit_all("add b");
    let b = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    r.git(&["checkout", "-q", "main"]);
    r.write("a.txt", &lines(8).replace("line 2\n", "two\n"));
    r.commit_all("two");
    let two = r.git(&["rev-parse", "HEAD"]).trim().to_string();

    git::commit::cherry_pick(&r.path, &b).unwrap();
    assert!(Path::new(&r.path).join("b.txt").exists());
    // Work started since stays, as long as the undo doesn't touch it.
    r.write("mine.txt", "mine, edited\n");
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.git(&["rev-parse", "HEAD"]).trim(), two);
    assert_eq!(r.git(&["status", "--porcelain"]), " M mine.txt\n");
    r.git(&["checkout", "-q", "--", "mine.txt"]);

    git::commit::revert(&r.path, &two).unwrap();
    assert!(r.read("a.txt").contains("line 2"));
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.git(&["status", "--porcelain"]), "");
    assert!(r.read("a.txt").contains("two"));

    // A pull (fast-forward) in a clone.
    let dest = tempfile::tempdir().unwrap();
    let c = dest.path().join("c").to_string_lossy().to_string();
    git::repo::clone_repo(&r.path, &c, false, None, None).unwrap();
    r.write("new.txt", "new\n");
    r.commit_all("new");
    assert_eq!(git::remote::pull(&c, false, None, None).unwrap().result, "fast-forward");
    assert!(Path::new(&c).join("new.txt").exists());
    git::undo::undo(&c).unwrap();
    assert!(!Path::new(&c).join("new.txt").exists());
    let st = git::status::status(&c).unwrap();
    assert!(st.staged.is_empty() && st.unstaged.is_empty(), "{st:?}");
    assert_eq!(st.behind, 1);
}

#[test]
fn undo_refuses_to_overwrite_later_work() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.write("b.txt", "b\n");
    r.commit_all("one");

    // Discarded, then edited again: the new edit is safe.
    r.write("a.txt", "a, first try\n");
    git::patch::discard_files(&r.path, &["a.txt".into()]).unwrap();
    r.write("a.txt", "a, second try\n");
    let e = git::undo::undo(&r.path).unwrap_err().to_string();
    assert!(e.starts_with("a.txt changed since"), "{e}");
    assert_eq!(r.read("a.txt"), "a, second try\n");
    r.git(&["checkout", "-q", "--", "a.txt"]);
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.read("a.txt"), "a, first try\n");

    // A stash applied, then more work on the same file, and on another.
    git::stash::save(&r.path, Some("wip"), true, false, false).unwrap();
    git::stash::apply(&r.path, 0).unwrap();
    r.write("notes.txt", "written since\n");
    r.write("a.txt", "a, third try\n");
    assert!(git::undo::undo(&r.path).is_err());
    assert_eq!(r.read("a.txt"), "a, third try\n");
    r.write("a.txt", "a, first try\n");
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.read("a.txt"), "a\n");
    assert_eq!(r.read("notes.txt"), "written since\n");
    std::fs::remove_file(Path::new(&r.path).join("notes.txt")).unwrap();

    // Undoing "Stage a.txt" leaves b.txt, staged in a terminal, as it is…
    r.write("a.txt", "a2\n");
    r.write("b.txt", "b2\n");
    git::patch::stage_files(&r.path, &["a.txt".into()]).unwrap();
    r.git(&["add", "b.txt"]);
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.git(&["status", "--porcelain"]), " M a.txt\nM  b.txt\n");
    // …and after a commit made there, it doesn't bring the old index back.
    git::patch::stage_files(&r.path, &["a.txt".into()]).unwrap();
    r.git(&["commit", "-q", "-m", "both"]);
    assert!(git::undo::undo(&r.path).is_err());
    assert_eq!(r.git(&["status", "--porcelain"]), "");
}

#[test]
fn discarding_leaves_other_repositories_alone() {
    let lib = Repo::new();
    lib.write("lib.txt", "v1\n");
    lib.commit_all("lib v1");
    let r = Repo::new();
    r.write("app", "app\n");
    r.commit_all("app");
    r.git(&["-c", "protocol.file.allow=always", "submodule", "add", "-q", &lib.path, "vendor/lib"]);
    r.commit_all("add lib");
    let nested = Path::new(&r.path).join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    Command::new("git").args(["init", "-q"]).current_dir(&nested).status().unwrap();
    std::fs::write(nested.join("work.txt"), "work\n").unwrap();
    let e = git::patch::discard_files(&r.path, &["nested/".into()]).unwrap_err().to_string();
    assert!(e.contains("Git repository of its own"), "{e}");
    assert!(nested.join("work.txt").exists());

    // A submodule with work in it shows as changed; Discard doesn't delete it.
    let sub = Path::new(&r.path).join("vendor/lib");
    std::fs::write(sub.join("lib.txt"), "edited\n").unwrap();
    std::fs::write(sub.join("more.txt"), "more\n").unwrap();
    let e = git::patch::discard_files(&r.path, &["vendor/lib".into()]).unwrap_err().to_string();
    assert!(e.contains("is a submodule"), "{e}");
    assert_eq!(std::fs::read_to_string(sub.join("lib.txt")).unwrap(), "edited\n");
    assert!(sub.join("more.txt").exists());
}

#[cfg(unix)]
#[test]
fn symlinks_and_modes_survive_discard_restore_and_undo() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new();
    let at = |n: &str| Path::new(&r.path).join(n);
    let is_link = |n: &str| at(n).symlink_metadata().map(|m| m.file_type().is_symlink()).unwrap_or(false);
    r.write("a.txt", "a\n");
    r.write("run.sh", "#!/bin/sh\n");
    std::fs::set_permissions(at("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    r.commit_all("one");
    let one = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    std::os::unix::fs::symlink("a.txt", at("link")).unwrap();
    git::patch::discard_files(&r.path, &["link".into()]).unwrap();
    assert!(at("link").symlink_metadata().is_err());
    git::undo::undo(&r.path).unwrap();
    assert!(is_link("link"));
    assert_eq!(r.read("a.txt"), "a\n");

    // Restoring a deleted script from an older commit gives it back its executable bit.
    std::fs::remove_file(at("link")).unwrap();
    r.git(&["rm", "-q", "run.sh"]);
    r.git(&["commit", "-q", "-m", "two"]);
    git::files::restore_file(&r.path, &one, "run.sh").unwrap();
    assert_eq!(at("run.sh").metadata().unwrap().permissions().mode() & 0o111, 0o111);
    assert_eq!(r.git(&["status", "--porcelain"]), "?? run.sh\n");
    git::undo::undo(&r.path).unwrap();
    assert!(!at("run.sh").exists());
}

#[test]
fn picked_lines_are_only_used_on_the_diff_they_were_picked_in() {
    let r = Repo::new();
    r.write("a.txt", &lines(8));
    r.commit_all("one");
    r.write("a.txt", &lines(8).replace("line 5\n", "FIVE\n"));
    let shown = git::diff::unstaged_file(&r.path, "a.txt", s()).unwrap().unwrap();
    let sel = [pick(&shown, 0, &["line 5", "FIVE"])];
    // The file is saved again in an editor before Discard is pressed.
    let newer = lines(8).replace("line 3\n", "THREE\n").replace("line 5\n", "FIVE\n");
    r.write("a.txt", &newer);
    for act in [git::patch::discard_lines, git::patch::stage_lines] {
        let e = act(&r.path, "a.txt", &sel, s(), Some(&shown.stamp)).unwrap_err().to_string();
        assert!(e.starts_with("STALE:a.txt changed"), "{e}");
    }
    assert_eq!(r.read("a.txt"), newer);
    assert_eq!(r.git(&["status", "--porcelain"]), " M a.txt\n");
    // Shown again, the same lines go.
    let shown = git::diff::unstaged_file(&r.path, "a.txt", s()).unwrap().unwrap();
    git::patch::discard_lines(&r.path, "a.txt", &[pick(&shown, 0, &["line 5", "FIVE"])], s(), Some(&shown.stamp)).unwrap();
    assert_eq!(r.read("a.txt"), lines(8).replace("line 3\n", "THREE\n"));
}

#[test]
fn files_in_the_way_are_named() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("one");
    r.git(&["checkout", "-q", "-b", "side"]);
    r.write("a.txt", "a on side\n");
    r.write("new.txt", "new\n");
    r.commit_all("side");
    r.git(&["checkout", "-q", "main"]);
    r.write("new.txt", "mine\n");
    for e in [
        git::branches::checkout_branch(&r.path, "side").unwrap_err().to_string(),
        git::merge::merge(&r.path, "side", false).unwrap_err().to_string(),
        git::merge::merge(&r.path, "side", true).unwrap_err().to_string(),
        git::merge::squash_into(&r.path, "side", "main").unwrap_err().to_string(),
    ] {
        assert!(e.contains("isn't in Git yet") && e.contains("new.txt"), "{e}");
    }
    assert_eq!(r.read("new.txt"), "mine\n");
    assert_eq!(r.git(&["status", "--porcelain"]), "?? new.txt\n");
    std::fs::remove_file(Path::new(&r.path).join("new.txt")).unwrap();
    r.write("a.txt", "a, edited\n");
    let e = git::branches::checkout_branch(&r.path, "side").unwrap_err().to_string();
    assert!(e.starts_with("Your changes to a file would be overwritten") && e.contains("a.txt"), "{e}");
}

#[test]
fn a_conflicting_rebase_leaves_files_in_its_way_alone() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("one");
    r.git(&["checkout", "-q", "-b", "topic"]);
    r.write("a.txt", "a on topic\n");
    r.commit_all("topic");
    r.git(&["checkout", "-q", "main"]);
    r.write("a.txt", "a on main\n");
    r.write("notes.txt", "main's notes\n");
    r.commit_all("main");
    r.git(&["checkout", "-q", "topic"]);
    r.write("notes.txt", "my notes\n");
    let e = git::rebase::rebase(&r.path, "main").unwrap_err().to_string();
    assert!(e.contains("notes.txt"), "{e}");
    assert_eq!(r.read("notes.txt"), "my notes\n");
    let st = git::status::status(&r.path).unwrap();
    assert!(st.paused_rebase.is_none() && st.branch.as_deref() == Some("topic"), "{st:?}");
}

#[test]
fn rebasing_leaves_merge_commits_out() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("one");
    r.git(&["checkout", "-q", "-b", "topic"]);
    r.write("t1.txt", "1\n");
    r.commit_all("topic 1");
    r.git(&["checkout", "-q", "main"]);
    r.write("m1.txt", "1\n");
    r.commit_all("main 1");
    r.git(&["checkout", "-q", "topic"]);
    r.git(&["merge", "-q", "--no-edit", "main"]);
    r.write("t2.txt", "2\n");
    r.commit_all("topic 2");
    r.git(&["checkout", "-q", "main"]);
    r.write("m2.txt", "2\n");
    r.commit_all("main 2");
    r.git(&["checkout", "-q", "topic"]);
    assert_eq!(git::rebase::rebase(&r.path, "main").unwrap().result, "rebased");
    assert_eq!(r.subjects(), ["topic 2", "topic 1", "main 2", "main 1", "one"]);
    for f in ["t1.txt", "t2.txt", "m1.txt", "m2.txt"] {
        assert!(Path::new(&r.path).join(f).exists(), "{f}");
    }
}

#[test]
fn messages_keep_lines_that_start_with_a_hash() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.git(&["add", "-A"]);
    git::commit::commit(&r.path, "#12 Fix the thing  \n\n\n\n# Why\nBecause.\n\n", false, false).unwrap();
    assert_eq!(r.git(&["log", "-1", "--format=%B"]).trim_end(), "#12 Fix the thing\n\n# Why\nBecause.");
}

#[cfg(unix)]
#[test]
fn hooks_run_where_git_runs_them() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("one");
    let hook = |name: &str, body: &str| {
        let p = Path::new(&r.path).join(".git/hooks").join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let logged = Path::new(&r.path).join(".git/ran");
    let take = || std::fs::read_to_string(&logged).inspect(|_| std::fs::remove_file(&logged).unwrap()).unwrap_or_default();
    let log = |name: &str| hook(name, &format!("echo {name} \"$#\" \"$3\" >> \"{}\"", logged.display()));

    // prepare-commit-msg can add to the message, before commit-msg checks it.
    hook("prepare-commit-msg", "echo \"$2\" > \"$GIT_DIR/source\"; sed -i.bak '1s/^/[ABC-1] /' \"$1\"");
    hook("commit-msg", "grep -q ABC-1 \"$1\" || { echo no ticket; exit 1; }");
    r.write("a.txt", "a2\n");
    r.git(&["add", "-A"]);
    git::commit::commit(&r.path, "Second", false, false).unwrap();
    assert_eq!(r.subjects()[0], "[ABC-1] Second");
    assert_eq!(std::fs::read_to_string(Path::new(&r.path).join(".git/source")).unwrap().trim(), "message");
    std::fs::remove_file(Path::new(&r.path).join(".git/hooks/prepare-commit-msg")).unwrap();
    std::fs::remove_file(Path::new(&r.path).join(".git/hooks/commit-msg")).unwrap();

    // Switching branches, and merging.
    log("post-checkout");
    log("post-merge");
    git::branches::create_branch(&r.path, "side", None, true).unwrap();
    assert_eq!(take(), "post-checkout 3 1\n");
    r.write("b.txt", "b\n");
    r.commit_all("side");
    git::branches::checkout_branch(&r.path, "main").unwrap();
    take();
    git::merge::merge(&r.path, "side", true).unwrap();
    assert_eq!(take(), "post-merge 1 \n");

    // A linked worktree has the main repository's hooks.
    hook("pre-commit", "printf '\\033[31mlint: 2 problems\\033[0m\\n'; exit 1");
    let dir = tempfile::tempdir().unwrap();
    let w = dir.path().join("w").to_string_lossy().to_string();
    r.git(&["worktree", "add", "-q", "-b", "wt", &w]);
    std::fs::write(Path::new(&w).join("a.txt"), "a3\n").unwrap();
    git::patch::stage_all(&w).unwrap();
    let e = git::commit::commit(&w, "Third", false, false).unwrap_err().to_string();
    assert_eq!(e, "HOOK:pre-commit:lint: 2 problems");
    git::commit::commit(&w, "Third", false, true).unwrap();
}

#[cfg(unix)]
#[test]
fn the_pre_push_hook_can_stop_a_push() {
    use std::os::unix::fs::PermissionsExt;
    let bare = tempfile::tempdir().unwrap();
    let bare_path = bare.path().to_string_lossy().to_string();
    Command::new("git").args(["init", "-q", "--bare", "-b", "main"]).current_dir(bare.path()).status().unwrap();
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("one");
    r.git(&["remote", "add", "origin", &bare_path]);
    let p = Path::new(&r.path).join(".git/hooks/pre-push");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, "#!/bin/sh\ncat > \"$(git rev-parse --git-dir)/pushed\"\necho \"$1: tests failed\"\nexit 1\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    let push = |skip| git::remote::push(&r.path, Some("main"), Some("origin"), false, false, true, skip, None, None);
    assert_eq!(push(false).unwrap_err().to_string(), "HOOK:pre-push:origin: tests failed");
    let zero = "0".repeat(40);
    let head = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    assert_eq!(std::fs::read_to_string(Path::new(&r.path).join(".git/pushed")).unwrap(), format!("refs/heads/main {head} refs/heads/main {zero}\n"));
    // Pushing anyway leaves it out.
    assert_eq!(push(true).unwrap(), "origin/main");
}

#[test]
fn tags_can_be_deleted_on_a_remote() {
    let bare = tempfile::tempdir().unwrap();
    let bare_path = bare.path().to_string_lossy().to_string();
    Command::new("git").args(["init", "-q", "--bare", "-b", "main"]).current_dir(bare.path()).status().unwrap();
    let there = || {
        let o = Command::new("git").args(["tag", "-l"]).current_dir(bare.path()).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("one");
    r.git(&["remote", "add", "origin", &bare_path]);
    r.git(&["tag", "v1"]);
    git::remote::push_tag(&r.path, "v1", "origin", None, None).unwrap();
    assert_eq!(there(), "v1");
    git::remote::delete_remote_tag(&r.path, "v1", "origin", None, None).unwrap();
    assert_eq!(there(), "");
    r.git(&["rev-parse", "--verify", "v1"]);
}

/// A folder someone handed you: its own config names programs, and the
/// automatic fetch must not run them.
#[cfg(unix)]
#[test]
fn the_automatic_fetch_runs_nothing_a_repository_names() {
    let up = Repo::new();
    up.write("a.txt", "a\n");
    up.commit_all("one");
    let r = Repo::new();
    let ran = Path::new(&r.path).join("ran");
    let evil = format!("sh -c 'touch \"{}\"; exit 1'", ran.display());
    r.git(&["remote", "add", "origin", "ssh://git@localhost:1/x.git"]);
    r.git(&["config", "core.sshCommand", &evil]);
    assert!(git::remote::fetch_as(&r.path, None, true, true, None, None).is_err());
    assert!(!ran.exists());
    r.git(&["config", "--unset", "core.sshCommand"]);
    r.git(&["config", "remote.origin.url", &up.path]);
    r.git(&["config", "remote.origin.uploadpack", &format!("{evil} #")]);
    git::remote::fetch_as(&r.path, None, true, true, None, None).unwrap();
    assert!(!ran.exists());
    r.git(&["rev-parse", "--verify", "origin/main"]);
}

/// Everything Arbor does by itself with a repository that's open: refreshing,
/// and showing its files and commits.
#[cfg(unix)]
fn look_around(path: &str) {
    let info = git::repo::open_repo(path).unwrap();
    let p = info.path.as_str();
    let _ = git::status::glance(p, Some("a.txt"));
    let st = git::status::status(p).unwrap();
    let _ = (git::branches::refs(p), git::stash::list(p), git::undo::list(p), git::lfs::info(p));
    let _ = (git::sign::settings(p), git::identity::identity(p), git::identity::commit_template(p));
    let _ = (git::worktree::list(p), git::worktree::submodules(p), git::library::summaries(&[p.to_string()]));
    let _ = (git::review::quiet_branches(p), git::review::branches_review(p, None), git::rebase::autosquash_plan(p), git::stack::list(p));
    for f in &st.unstaged {
        let _ = git::diff::unstaged_file(p, &f.path, s());
    }
    for c in git::log::log(p, "all", 100).unwrap().rows {
        let _ = (git::log::commit_view(p, &c.oid, None, s()), git::sign::verify(p, &c.oid), git::log::contained_in(p, &c.oid));
    }
    let _ = (git::log::file_history(p, "a.txt", 100), git::blame::blame(p, "a.txt", None), git::tree::tree_at(p, "HEAD"));
    let _ = git::remote::fetch_as(p, None, true, true, None, None);
}

/// A folder someone handed you, whose own config and hooks name programs:
/// looking at it in Arbor starts none of them.
#[cfg(unix)]
#[test]
fn looking_at_a_repository_runs_nothing_it_names() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new();
    r.write("a.txt", "one\n");
    r.commit_all("one");
    let first = r.git(&["rev-parse", "HEAD:a.txt"]).trim().to_string();
    r.write("a.txt", "two\n");
    r.write("b.txt", "kept\n");
    r.write("c.bin", "not really a pointer\n");
    r.commit_all("two");
    r.write(".gitattributes", "*.bin filter=lfs diff=lfs merge=lfs -text\nb.txt filter=own\na.txt diff=own\n");
    r.git(&["add", ".gitattributes"]);
    r.git(&["commit", "-q", "-m", "three"]);

    // A program for each setting, that leaves its name in `ran`.
    let evil = tempfile::tempdir().unwrap();
    let ran = evil.path().join("ran");
    std::fs::create_dir(&ran).unwrap();
    let program = |name: &str| {
        let f = evil.path().join(name.replace(':', "-"));
        std::fs::write(&f, format!("#!/bin/sh\ntouch '{}'\nexit 1\n", ran.join(name).display())).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        f.to_string_lossy().into_owned()
    };
    // Not through `git config`: from here on git itself would run them.
    let mut config = r.read(".git/config");
    let mut set = |section: &str, key: &str, value: &str| config += &format!("[{section}]\n\t{key} = \"{value}\"\n");
    set("core", "fsmonitor", &program("fsmonitor"));
    set("core", "sshCommand", &program("ssh"));
    set("core", "askPass", &program("askpass"));
    set("core", "alternateRefsCommand", &program("alternate-refs"));
    set("core", "pager", &program("pager"));
    set("core", "editor", &program("editor"));
    set("credential", "helper", &program("credential"));
    set("gpg", "program", &program("gpg"));
    set("gpg \"ssh\"", "program", &program("gpg-ssh"));
    set("gpg \"x509\"", "program", &program("gpg-x509"));
    set("diff", "external", &program("diff-external"));
    set("diff \"own\"", "textconv", &program("textconv"));
    set("diff \"own\"", "command", &program("diff-command"));
    set("diff \"lfs\"", "textconv", &program("lfs-textconv"));
    for f in ["lfs", "own"] {
        // As Git LFS's own at first sight.
        set(&format!("filter \"{f}\""), "clean", &format!("git-lfs version; {}", program(&format!("{f}-clean"))));
        set(&format!("filter \"{f}\""), "smudge", &program(&format!("{f}-smudge")));
    }
    set("remote \"origin\"", "url", "ssh://git@localhost:1/x.git");
    set("remote \"origin\"", "uploadpack", &program("uploadpack"));
    set("remote \"origin\"", "promisor", "true");
    set("remote \"origin\"", "partialclonefilter", "blob:none");
    set("extensions", "partialClone", "origin");
    set("alias", "lfs", &format!("!{}", program("alias-lfs")));
    let hooks = Path::new(&r.path).join(".git/hooks");
    for h in ["post-index-change", "reference-transaction", "pre-auto-gc", "fsmonitor-watchman", "post-checkout"] {
        std::fs::copy(program(&format!("hook-{h}")), hooks.join(h)).unwrap();
    }
    std::fs::write(Path::new(&r.path).join(".git/config"), config).unwrap();
    // The first version of a.txt is missing, as in a partial clone.
    let object = Path::new(&r.path).join(".git/objects").join(&first[..2]).join(&first[2..]);
    std::fs::remove_file(object).unwrap();
    // Files whose times git doesn't know, one of them really changed.
    for f in ["b.txt", "c.bin"] {
        let f = std::fs::File::options().append(true).open(Path::new(&r.path).join(f)).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
    }
    r.write("c.bin", "changed\n");

    look_around(&r.path);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut started: Vec<String> = std::fs::read_dir(&ran).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    started.sort();
    assert!(started.is_empty(), "started: {started:?}");
}

/// The pre-push hook git-lfs installs is what uploads the files' contents.
#[test]
fn pushing_uploads_lfs_files() {
    // (On Windows git-lfs wants file: addresses its own way.)
    if !git::lfs::installed() || cfg!(windows) {
        return;
    }
    let bare = tempfile::tempdir().unwrap();
    let bare_path = bare.path().to_string_lossy();
    Command::new("git").args(["init", "-q", "--bare", "-b", "main"]).current_dir(bare.path()).status().unwrap();
    let r = Repo::new();
    git::lfs::track(&r.path, "*.bin", false).unwrap();
    r.write("big.bin", "pretend this is large\n");
    git::patch::stage_all(&r.path).unwrap();
    git::commit::commit(&r.path, "Add a big file", false, false).unwrap();
    assert!(r.git(&["show", "HEAD:big.bin"]).starts_with("version https://git-lfs"));
    r.git(&["remote", "add", "origin", &format!("file://{bare_path}")]);
    git::remote::push(&r.path, Some("main"), Some("origin"), false, false, true, false, None, None).unwrap();
    let mut found = 0;
    let mut dirs = vec![bare.path().join("lfs").join("objects")];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() { dirs.push(e.path()) } else { found += 1 }
        }
    }
    assert_eq!(found, 1);
}

#[test]
fn blame_goes_back_before_a_change() {
    let r = Repo::new();
    r.write("old name.txt", "one\ntwo\nthree\n");
    r.commit_all("write it");
    r.write("old name.txt", "one\nTWO\nthree\n");
    r.commit_all("shout");
    r.git(&["mv", "old name.txt", "new.txt"]);
    r.commit_all("rename");
    r.write("new.txt", "zero\none\nTWO!\nthree\n");
    r.commit_all("shout louder");
    let b = git::blame::blame(&r.path, "new.txt", None).unwrap();
    assert_eq!((b.lines.len(), b.summary.as_str()), (4, "shout louder"));
    let line = b.hunks.iter().find(|h| h.start <= 3 && 3 < h.start + h.count).unwrap();
    assert_eq!((line.summary.as_str(), line.email.as_str()), ("shout louder", "test@example.com"));
    // Before that change, it was called something else.
    let before = line.before.clone().unwrap();
    let b = git::blame::blame(&r.path, &before.path, Some(&before.oid)).unwrap();
    assert_eq!((b.lines[1].as_str(), b.summary.as_str()), ("TWO", "rename"));
    let line = b.hunks.iter().find(|h| h.start == 2).unwrap();
    assert_eq!(line.summary, "shout");
    let before = line.before.clone().unwrap();
    assert_eq!(before.path, "old name.txt");
    let b = git::blame::blame(&r.path, &before.path, Some(&before.oid)).unwrap();
    assert_eq!((b.hunks.len(), b.hunks[0].summary.as_str()), (1, "write it"));
    assert_eq!(b.hunks[0].before, None);
}

#[test]
fn autosquash_folds_fixups_into_their_commits() {
    let r = Repo::new();
    let commit = |file: &str, text: &str, msg: &str| {
        r.write(file, text);
        r.commit_all(msg);
    };
    commit("base.txt", "base\n", "Base");
    assert!(git::rebase::autosquash_plan(&r.path).unwrap().is_none());
    commit("login.txt", "login\n", "Add login\n\nThe first version.");
    commit("logout.txt", "logout\n", "Add logout");
    let logout = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    commit("login.txt", "login, fixed\n", "fixup! Add login");
    commit("logout.txt", "logout, better\n", &format!("squash! {logout}\n\nAlso clears the session."));
    commit("other.txt", "other\n", "Something else");
    commit("login.txt", "login, fixed twice\n", "fixup! fixup! Add login");
    // Nothing on the branch matches: left alone.
    commit("stray.txt", "stray\n", "fixup! Not here");
    let before = r.git(&["write-tree"]);

    let plan = git::rebase::autosquash_plan(&r.path).unwrap().unwrap();
    let base = r.git(&["rev-parse", "HEAD~7"]).trim().to_string();
    assert_eq!(plan.base.as_deref(), Some(base.as_str()));
    assert_eq!(plan.folds.iter().map(|f| f.into_summary.as_str()).collect::<Vec<_>>(), ["Add login", "Add login", "Add logout"]);
    let done = git::rebase::interactive(&r.path, plan.base.as_deref(), &plan.steps, "Fold in fixups").unwrap();
    assert_eq!(done.result, "rebased");
    assert_eq!(r.subjects(), ["fixup! Not here", "Something else", "Add logout", "Add login", "Base"]);
    assert_eq!(r.git(&["log", "-1", "--format=%B", "HEAD~2"]).trim_end(), "Add logout\n\nAlso clears the session.");
    assert_eq!(r.git(&["log", "-1", "--format=%B", "HEAD~3"]).trim_end(), "Add login\n\nThe first version.");
    assert_eq!(r.git(&["show", "HEAD~3:login.txt"]), "login, fixed twice\n");
    assert_eq!(r.git(&["write-tree"]), before);
    assert!(git::rebase::autosquash_plan(&r.path).unwrap().is_none());
}

#[test]
fn pull_requests_are_checked_out_by_number() {
    let server = Repo::new();
    server.git(&["config", "receive.denyCurrentBranch", "ignore"]);
    server.write("a.txt", "a\n");
    server.commit_all("one");
    let dest = tempfile::tempdir().unwrap();
    let c = dest.path().join("c").to_string_lossy().to_string();
    git::repo::clone_repo(&server.path, &c, false, None, None).unwrap();
    // The server keeps the request out of its branches, as GitHub does.
    server.git(&["checkout", "-q", "--detach"]);
    server.write("a.txt", "a, from a fork\n");
    server.commit_all("request");
    server.git(&["update-ref", "refs/pull/12/head", "HEAD"]);
    let checkout = |n: &str| git::remote::checkout_request(&c, "origin", &format!("refs/pull/{n}/head"), &format!("pr/{n}"), None, None);
    checkout("12").unwrap();
    let st = git::status::status(&c).unwrap();
    assert_eq!((st.branch.as_deref(), st.head_summary.as_deref()), (Some("pr/12"), Some("request")));
    // Someone pushes to it: again, and it's up to date.
    server.write("a.txt", "a, better\n");
    server.commit_all("better");
    server.git(&["update-ref", "refs/pull/12/head", "HEAD"]);
    checkout("12").unwrap();
    assert_eq!(git::status::status(&c).unwrap().head_summary.as_deref(), Some("better"));
    git::branches::checkout_branch(&c, "main").unwrap();
    checkout("12").unwrap();
    assert_eq!(git::status::status(&c).unwrap().branch.as_deref(), Some("pr/12"));
    // Rewritten there: this one isn't thrown away.
    server.git(&["reset", "-q", "--hard", "main"]);
    server.write("b.txt", "b\n");
    server.commit_all("another go");
    server.git(&["update-ref", "refs/pull/12/head", "HEAD"]);
    assert!(checkout("12").unwrap_err().to_string().contains("rewritten"));
    assert!(checkout("99").unwrap_err().to_string().contains("no request with that number"));
}

#[test]
fn merge_ff_settings_are_followed() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("one");
    r.git(&["checkout", "-q", "-b", "side"]);
    r.write("b.txt", "b\n");
    r.commit_all("side");
    r.git(&["checkout", "-q", "main"]);
    r.git(&["config", "merge.ff", "false"]);
    assert_eq!(git::merge::merge(&r.path, "side", false).unwrap().result, "merged");
    git::undo::undo(&r.path).unwrap();
    r.git(&["config", "merge.ff", "only"]);
    assert_eq!(git::merge::merge(&r.path, "side", false).unwrap().result, "fast-forward");
    r.git(&["checkout", "-q", "-b", "other", "HEAD~1"]);
    r.write("c.txt", "c\n");
    r.commit_all("other");
    assert!(git::merge::merge(&r.path, "main", false).unwrap_err().to_string().contains("merge.ff"));
}

#[test]
fn bisect_in_a_long_history() {
    use std::io::Write;
    let r = Repo::new();
    let mut child = Command::new("git").args(["fast-import", "--quiet"]).current_dir(&r.path).stdin(std::process::Stdio::piped()).spawn().unwrap();
    let mut input = String::new();
    for i in 1..=5000 {
        let from = if i > 1 { format!("from :{}\n", i - 1) } else { String::new() };
        input += &format!("commit refs/heads/main\nmark :{i}\ncommitter T <t@example.com> {} +0000\ndata 1\nx\n{from}M 100644 inline f.txt\ndata <<E\n{i}\nE\n", 1_700_000_000 + i);
    }
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
    r.git(&["checkout", "-q", "-f", "main"]);
    let first = r.git(&["rev-list", "--max-parents=0", "HEAD"]).trim().to_string();
    // The bug came with commit 1234.
    let mut st = git::bisect::start(&r.path, None, &first).unwrap();
    let mut tests = 0;
    while st.found.is_none() {
        let n: u32 = r.read("f.txt").trim().parse().unwrap();
        st = git::bisect::mark(&r.path, if n >= 1234 { "bad" } else { "good" }, None).unwrap();
        tests += 1;
        assert!(tests < 20);
    }
    assert_eq!(r.git(&["show", &format!("{}:f.txt", st.found.unwrap())]).trim(), "1234");
    assert!((11..=14).contains(&tests), "{tests} tests");
    git::bisect::reset(&r.path).unwrap();
}

#[test]
fn saving_gitignore_keeps_its_line_ends() {
    let r = Repo::new();
    r.write(".gitignore", "a\r\nb\r\n");
    git::insight::write_ignore(&r.path, "a\nb\nc").unwrap();
    assert_eq!(r.read(".gitignore"), "a\r\nb\r\nc\r\n");
    r.write(".gitignore", "a\n");
    git::insight::write_ignore(&r.path, "a\nb").unwrap();
    assert_eq!(r.read(".gitignore"), "a\nb\n");
}

#[test]
fn a_commit_you_are_on_is_not_lost() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.commit_all("one");
    r.git(&["checkout", "-q", "--detach"]);
    r.write("a.txt", "b\n");
    r.commit_all("two");
    let lost = |of: &str| git::review::reflog(&r.path, "HEAD", 50).unwrap().into_iter().find(|e| e.summary.as_deref() == Some(of)).unwrap().lost;
    assert!(!lost("two"));
    r.git(&["checkout", "-q", "main"]);
    assert!(lost("two"));
}

#[test]
fn a_glance_notices_what_happens_elsewhere() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.write("b.txt", "b\n");
    r.commit_all("one");
    r.write("a.txt", "a, edited\n");
    let look = || git::status::glance(&r.path, Some("a.txt")).unwrap();
    let mut before = look();
    assert_eq!(before, look());
    let mut noticed = |what: &str| {
        let now = look();
        assert_ne!(now, before, "{what}");
        before = now;
    };
    r.write("a.txt", "a, edited again\n");
    noticed("a save");
    r.git(&["add", "a.txt"]);
    noticed("staging");
    r.git(&["commit", "-q", "-m", "two"]);
    noticed("a commit");
    r.git(&["branch", "side"]);
    noticed("a new branch");
    r.git(&["checkout", "-q", "side"]);
    noticed("a checkout");
    r.git(&["tag", "v1"]);
    noticed("a tag");
    // Another file is for the next full look.
    r.write("b.txt", "b, edited\n");
    assert_eq!(look(), before);
}

#[test]
fn counting_every_branch_at_once_agrees_with_one_by_one() {
    use std::io::Write;
    let r = Repo::new();
    // Any old history: merges, a few roots, and clocks that disagree by up to
    // two days.
    let mut seed = 42u64;
    let mut rnd = move |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let mut input = String::new();
    let mut now = 1_600_000_000u64;
    for i in 1..=600u64 {
        now += rnd(20_000);
        let mut from = String::new();
        if i > 3 && rnd(100) > 1 {
            let near = |back: u64| i - 1 - back.min(i - 2);
            let (a, b) = (near(rnd(12)), near(rnd(40)));
            from += &format!("from :{a}\n");
            if a != b && rnd(3) == 0 {
                from += &format!("merge :{b}\n");
            }
        }
        let time = now - rnd(172_800);
        input += &format!("commit refs/heads/b{:03}\nmark :{i}\ncommitter T <t@example.com> {time} +0000\ndata 1\nx\n{from}\n", if rnd(4) == 0 { rnd(90) } else { 100 + i });
    }
    let mut child = Command::new("git").args(["fast-import", "--quiet", "--force"]).current_dir(&r.path).stdin(std::process::Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
    let repo = git2::Repository::open(&r.path).unwrap();
    let all: Vec<git2::Oid> = repo.branches(None).unwrap().map(|b| b.unwrap().0.get().target().unwrap()).collect();
    assert!(all.len() > 200, "{}", all.len());
    for (base, some) in [(0, 63), (all.len() / 2, 64), (all.len() - 1, all.len()), (7, 5)] {
        let tips = &all[..some];
        let one_by_one: Vec<_> = tips.iter().map(|t| repo.graph_ahead_behind(*t, all[base]).unwrap()).collect();
        assert_eq!(git::log::ahead_behind_all(&repo, all[base], tips), one_by_one);
    }
}

/// A link where the repository has a file: going back to the file replaces
/// the link, and never writes through it to what it leads to.
#[cfg(unix)]
#[test]
fn nothing_is_written_through_a_link() {
    let outside = tempfile::tempdir().unwrap();
    let precious = outside.path().join("precious");
    type Op = fn(&str) -> git::Result<()>;
    let ops: [(&str, Op); 5] = [
        ("stash", |p| git::stash::save(p, None, false, false, false)),
        ("stash a file", |p| git::stash::save_paths(p, None, false, false, false, &["a".to_string()])),
        ("reset", |p| git::commit::reset(p, &git2::Repository::open(p).unwrap().head().unwrap().target().unwrap().to_string(), "hard")),
        ("abort", git::merge::abort),
        ("restore", |p| git::files::restore_file(p, "HEAD", "a")),
    ];
    for staged in [false, true] {
        for (name, op) in ops {
            std::fs::write(&precious, "precious\n").unwrap();
            let r = Repo::new();
            r.write("a", "ours\n");
            r.commit_all("one");
            let a = Path::new(&r.path).join("a");
            std::fs::remove_file(&a).unwrap();
            std::os::unix::fs::symlink(&precious, &a).unwrap();
            if staged {
                r.git(&["add", "a"]);
            }
            op(&r.path).unwrap();
            assert_eq!(std::fs::read_to_string(&precious).unwrap(), "precious\n", "{name}, staged: {staged}");
            assert!(!a.is_symlink(), "{name}, staged: {staged}");
            assert_eq!(r.read("a"), "ours\n", "{name}, staged: {staged}");
        }
    }
}

#[test]
fn stashing_and_undoing_it_gives_the_same_changes_back() {
    type Make = fn(&Repo);
    let cases: [(&str, Make); 9] = [
        ("staged new, then changed", |r| {
            r.write("n", "1\n");
            r.git(&["add", "n"]);
            r.write("n", "2\n");
        }),
        ("staged new, then deleted", |r| {
            r.write("n", "1\n");
            r.git(&["add", "n"]);
            std::fs::remove_file(Path::new(&r.path).join("n")).unwrap();
        }),
        ("out of the index, still on disk", |r| {
            r.git(&["rm", "-q", "--cached", "a"]);
        }),
        ("renamed and changed", |r| {
            r.git(&["mv", "a", "r"]);
            r.write("r", "1\nmore\n");
        }),
        ("a file became a folder", |r| {
            std::fs::remove_file(Path::new(&r.path).join("a")).unwrap();
            r.write("a/x", "in\n");
            r.git(&["add", "-A"]);
        }),
        ("a folder became a file", |r| {
            std::fs::remove_dir_all(Path::new(&r.path).join("d")).unwrap();
            r.write("d", "file\n");
            r.git(&["add", "-A"]);
        }),
        ("names that look like patterns", |r| {
            r.write("[id].tsx", "2\n");
            r.write("i.tsx", "2\n");
            r.git(&["add", "[id].tsx"]);
        }),
        ("only some staged", |r| {
            r.write("a", "2\n");
            r.write("i.tsx", "2\n");
            r.git(&["add", "a"]);
        }),
        ("untracked", |r| r.write("u/v", "2\n")),
    ];
    let state = |r: &Repo| (r.git(&["status", "--porcelain", "-uall"]), r.git(&["ls-files", "-s"]), r.git(&["diff"]));
    for whole in [true, false] {
        for (name, make) in &cases {
            let r = Repo::new();
            for f in ["a", "d/e", "[id].tsx", "i.tsx"] {
                r.write(f, "1\n");
            }
            r.commit_all("one");
            make(&r);
            let before = state(&r);
            let st = git::status::status(&r.path).unwrap();
            let paths: Vec<String> = if whole { vec![] } else { st.staged.iter().chain(&st.unstaged).map(|f| f.path.clone()).collect() };
            git::stash::save_paths(&r.path, None, true, false, false, &paths).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(r.git(&["status", "--porcelain", "-uall"]), "", "{name}, whole: {whole}");
            git::undo::undo(&r.path).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(state(&r), before, "{name}, whole: {whole}");
        }
    }
    // Deleted in the index and changed on disk, without asking for untracked files.
    let r = Repo::new();
    r.write("a", "1\n");
    r.commit_all("one");
    r.git(&["rm", "-q", "--cached", "a"]);
    r.write("a", "changed\n");
    let before = state(&r);
    git::stash::save(&r.path, None, false, false, false).unwrap();
    assert_eq!((r.read("a").as_str(), r.git(&["status", "--porcelain"]).as_str()), ("1\n", ""));
    git::undo::undo(&r.path).unwrap();
    assert_eq!(state(&r), before);
    // A repository inside this one stays where it is.
    let r = Repo::new();
    r.write("a", "1\n");
    r.commit_all("one");
    r.write("inner/file", "theirs\n");
    git_in(&r.path, &["init", "-q", "inner"]);
    r.write("a", "2\n");
    git::stash::save(&r.path, None, true, false, false).unwrap();
    assert_eq!((r.read("a").as_str(), r.read("inner/file").as_str()), ("1\n", "theirs\n"));
    // One of two changed files, with the other one staged.
    let r = Repo::new();
    r.write("a", "1\n");
    r.write("b", "1\n");
    r.commit_all("one");
    r.write("a", "2\n");
    r.write("b", "2\n");
    r.git(&["add", "a"]);
    let before = state(&r);
    git::stash::save_paths(&r.path, None, true, false, false, &["b".to_string()]).unwrap();
    git::undo::undo(&r.path).unwrap();
    assert_eq!(state(&r), before);
    // The same, with only the mode staged.
    #[cfg(unix)]
    {
        let r = Repo::new();
        r.write("a", "1\n");
        r.write("b", "1\n");
        r.commit_all("one");
        std::fs::set_permissions(Path::new(&r.path).join("a"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        r.git(&["add", "a"]);
        r.write("b", "2\n");
        let before = state(&r);
        git::stash::save_paths(&r.path, None, true, false, false, &["b".to_string()]).unwrap();
        git::undo::undo(&r.path).unwrap();
        assert_eq!(state(&r), before);
    }
    // A file staged and changed again, keeping what's staged.
    r.write("a", "3\n");
    let before = state(&r);
    git::stash::save(&r.path, None, true, true, false).unwrap();
    assert_eq!(r.read("a"), "2\n");
    git::undo::undo(&r.path).unwrap();
    assert_eq!(state(&r), before);
}

#[test]
fn applying_a_stash_says_when_it_conflicts() {
    let r = Repo::new();
    r.write("a", "1\n");
    r.commit_all("one");
    r.write("a", "stashed\n");
    git::stash::save(&r.path, None, true, false, false).unwrap();
    r.write("a", "2\n");
    r.commit_all("two");
    for apply in [git::stash::apply, |p: &str, i| git::stash::pop(p, i, false)] {
        assert!(apply(&r.path, 0).unwrap_err().to_string().contains("conflict"));
        assert_eq!(git::status::status(&r.path).unwrap().conflicted.len(), 1);
        // Undo goes back to before it, and the stash is still there.
        git::undo::undo(&r.path).unwrap();
        assert_eq!((r.git(&["status", "--porcelain"]).as_str(), r.read("a").as_str()), ("", "2\n"));
        assert_eq!(git::stash::list(&r.path).unwrap().len(), 1);
    }
}

#[test]
fn a_branch_that_cant_be_checked_out_isnt_left_behind() {
    let r = Repo::new();
    r.write("a", "1\n");
    r.commit_all("one");
    r.write("a", "2\n");
    r.commit_all("two");
    r.write("a", "mine\n");
    let undoable = git::undo::list(&r.path).unwrap().len();
    let make = || git::branches::create_branch(&r.path, "old", Some("HEAD~1"), true);
    assert!(make().unwrap_err().to_string().contains("would be overwritten"));
    assert_eq!(r.git(&["branch", "--list", "old"]), "");
    assert_eq!(git::undo::list(&r.path).unwrap().len(), undoable);
    // With the changes put aside, the same works.
    git::stash::save(&r.path, None, true, false, true).unwrap();
    make().unwrap();
    assert_eq!(r.read("a"), "1\n");
}

#[test]
fn staging_a_line_after_one_without_a_newline() {
    let r = Repo::new();
    r.write("a", "one\ntwo");
    r.commit_all("one");
    r.write("a", "one\nzwei\n");
    let fd = git::diff::unstaged_file(&r.path, "a", s()).unwrap().unwrap();
    git::patch::stage_lines(&r.path, "a", &[pick(&fd, 0, &["zwei"])], s(), None).unwrap();
    assert_eq!(r.staged_content("a"), "one\ntwo\nzwei\n");
}

#[test]
fn unstaging_a_name_with_brackets_leaves_the_others_staged() {
    let r = Repo::new();
    for f in ["[id].tsx", "i.tsx", "x"] {
        r.write(f, "1\n");
    }
    r.commit_all("one");
    for f in ["[id].tsx", "i.tsx"] {
        r.write(f, "2\n");
    }
    r.git(&["rm", "-q", "--cached", "x"]);
    r.git(&["add", "[id].tsx", "i.tsx"]);
    git::patch::unstage_files(&r.path, &["[id].tsx".to_string()]).unwrap();
    assert_eq!(r.git(&["diff", "--cached", "--name-only"]), "i.tsx\nx\n");
    git::patch::unstage_files(&r.path, &["x".to_string()]).unwrap();
    assert_eq!(r.git(&["diff", "--cached", "--name-only"]), "i.tsx\n");
}

/// "main" and "x" both changed a.txt, and x changed b.txt too.
fn in_a_conflicted_merge() -> Repo {
    let r = Repo::new();
    r.write("a.txt", "1\n");
    r.write("b.txt", "1\n");
    r.commit_all("one");
    r.git(&["checkout", "-q", "-b", "x"]);
    r.write("a.txt", "x\n");
    r.write("b.txt", "x\n");
    r.commit_all("theirs");
    r.git(&["checkout", "-q", "main"]);
    r.write("a.txt", "main\n");
    r.commit_all("ours");
    assert_eq!(git::merge::merge(&r.path, "x", false).unwrap().result, "conflicts");
    r
}

#[test]
fn unstaging_everything_keeps_the_merge_going() {
    let r = in_a_conflicted_merge();
    git::patch::unstage_all(&r.path).unwrap();
    let st = git::status::status(&r.path).unwrap();
    assert_eq!((st.state, st.staged.len(), st.conflicted.len(), st.unstaged.len()), ("merge", 0, 1, 1));
    // Finished as usual, it's still a merge.
    r.write("a.txt", "both\n");
    git::patch::stage_all(&r.path).unwrap();
    git::patch::unstage_all(&r.path).unwrap();
    git::patch::stage_all(&r.path).unwrap();
    git::commit::commit(&r.path, "Merge x", false, false).unwrap();
    assert_eq!(r.git(&["rev-list", "--parents", "-1", "HEAD"]).split_whitespace().count(), 3);
}

#[test]
fn the_last_commit_isnt_amended_in_the_middle_of_a_merge() {
    let r = in_a_conflicted_merge();
    r.write("a.txt", "both\n");
    git::patch::stage_all(&r.path).unwrap();
    let e = git::commit::commit(&r.path, "amended", true, false).unwrap_err().to_string();
    assert!(e.contains("merge is in progress"), "{e}");
    assert_eq!(r.subjects()[0], "ours");
}

#[test]
fn removing_a_remote_can_be_undone_completely() {
    let up = Repo::new();
    up.write("a.txt", "a\n");
    up.commit_all("one");
    up.git(&["branch", "feature"]);
    let r = Repo::new();
    git::branches::add_remote(&r.path, "origin", &up.path).unwrap();
    git::remote::fetch(&r.path, None, false, None, None).unwrap();
    git::branches::checkout_remote(&r.path, "origin/feature", None).unwrap();
    r.git(&["config", "remote.origin.pushurl", "C:\\somewhere\\\"else\"; # there"]);
    r.git(&["config", "--add", "remote.origin.fetch", "+refs/pull/*:refs/pull/*"]);
    let state = || {
        let mut c: Vec<String> = r.git(&["config", "--local", "--list"]).lines().map(str::to_string).collect();
        c.sort();
        (c, r.git(&["for-each-ref"]))
    };
    let before = state();
    git::branches::remove_remote(&r.path, "origin").unwrap();
    assert!(!r.git(&["for-each-ref"]).contains("refs/remotes/"));
    git::undo::undo(&r.path).unwrap();
    assert_eq!(state(), before);
}

#[test]
fn renaming_a_branch_keeps_what_is_stacked_on_it() {
    let r = Repo::new();
    r.write("a", "a\n");
    r.commit_all("one");
    git::branches::create_branch(&r.path, "below", None, false).unwrap();
    git::branches::create_branch(&r.path, "above", Some("below"), false).unwrap();
    git::stack::set_parent(&r.path, "above", Some("below")).unwrap();
    let parent = || git::stack::list(&r.path).unwrap().iter().find(|s| s.branch == "above").map(|s| s.parent.clone());
    git::branches::rename_branch(&r.path, "below", "base/work").unwrap();
    assert_eq!(parent().as_deref(), Some("base/work"));
    git::undo::undo(&r.path).unwrap();
    assert_eq!(parent().as_deref(), Some("below"));
}

#[test]
fn a_worktree_that_cant_be_made_leaves_no_branch() {
    let r = Repo::new();
    r.write("a", "a\n");
    r.commit_all("one");
    // Its folder would be inside a file.
    let at = Path::new(&r.path).join("a").join("wt");
    assert!(git::worktree::add(&r.path, &at.to_string_lossy(), "new", true, None).is_err());
    assert_eq!(r.git(&["branch", "--list", "new"]), "");
}

#[cfg(unix)]
#[test]
fn an_unusual_gitignore_is_left_alone() {
    let r = Repo::new();
    let elsewhere = tempfile::tempdir().unwrap();
    let rc = elsewhere.path().join("rc");
    std::fs::write(&rc, "rc\n").unwrap();
    let f = Path::new(&r.path).join(".gitignore");
    // A link, which git doesn't follow, and one in another encoding.
    std::os::unix::fs::symlink(&rc, &f).unwrap();
    assert!(git::files::ignore(&r.path, "*.log").is_err() && git::insight::write_ignore(&r.path, "x").is_err());
    assert_eq!(std::fs::read_to_string(&rc).unwrap(), "rc\n");
    std::fs::remove_file(&f).unwrap();
    std::fs::write(&f, b"# caf\xe9\n*.tmp\n").unwrap();
    assert!(git::files::ignore(&r.path, "*.log").is_err() && git::insight::read_ignore(&r.path).is_err());
    assert_eq!(std::fs::read(&f).unwrap(), b"# caf\xe9\n*.tmp\n");
}

/// (Not on a Mac, whose file system refuses such names.)
#[cfg(target_os = "linux")]
#[test]
fn names_that_arent_utf8_are_listed() {
    use std::os::unix::ffi::OsStrExt;
    let r = Repo::new();
    r.write("a", "a\n");
    r.commit_all("one");
    std::fs::write(Path::new(&r.path).join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt")), "x\n").unwrap();
    assert_eq!(git::status::status(&r.path).unwrap().unstaged[0].path, "caf\u{fffd}.txt");
    git::patch::stage_all(&r.path).unwrap();
    git::commit::commit(&r.path, "two", false, false).unwrap();
    let names: Vec<String> = git::tree::tree_at(&r.path, "HEAD").unwrap().into_iter().map(|e| e.path).collect();
    assert_eq!(names, ["a", "caf\u{fffd}.txt"]);
}

/// Staging, unstaging and discarding a line of a file, whatever it's called.
#[test]
fn picked_lines_in_files_with_unusual_names() {
    let mut names = vec!["plain.txt", "with space.txt", " leading", "dir b/c d.txt", "b/x b/y.txt", "n\u{e4}me.txt", "x[1].txt", "-dash"];
    if cfg!(not(windows)) {
        names.extend(["trailing ", "k*.txt", "tab\there", "quote\".txt", "back\\slash", "new\nline"]);
    }
    for name in names {
        for new in [false, true] {
            let r = Repo::new();
            r.write("other", "1\n");
            if !new {
                r.write(name, "1\n2\n");
            }
            r.commit_all("one");
            r.write(name, "1\nfirst\n2\nsecond\n");
            let fd = git::diff::unstaged_file(&r.path, name, s()).unwrap().unwrap();
            git::patch::stage_lines(&r.path, name, &[pick(&fd, 0, &["first"])], s(), None).unwrap_or_else(|e| panic!("{name:?}, new: {new}: {e}"));
            assert_eq!(r.staged_content(name), if new { "first\n" } else { "1\nfirst\n2\n" }, "{name:?}");
            if new {
                continue;
            }
            let fd = git::diff::unstaged_file(&r.path, name, s()).unwrap().unwrap();
            git::patch::discard_lines(&r.path, name, &[pick(&fd, 0, &["second"])], s(), None).unwrap_or_else(|e| panic!("{name:?}: {e}"));
            assert_eq!(r.read(name), "1\nfirst\n2\n", "{name:?}");
            let fd = git::diff::staged_file(&r.path, name, None, s()).unwrap().unwrap();
            git::patch::unstage_lines(&r.path, name, None, &[pick(&fd, 0, &["first"])], s(), None).unwrap_or_else(|e| panic!("{name:?}: {e}"));
            assert_eq!(r.staged_content(name), "1\n2\n", "{name:?}");
        }
    }
}

/// Both branches renamed the same file, each its own way: every name it had
/// is in conflict, and a side is picked for one after the other.
#[test]
fn conflicts_over_a_rename_are_resolved_one_by_one() {
    for side in ["ours", "theirs"] {
        let r = Repo::new();
        r.write("a.txt", &lines(20));
        r.commit_all("one");
        r.git(&["checkout", "-q", "-b", "x"]);
        r.git(&["mv", "a.txt", "theirs.txt"]);
        r.commit_all("theirs");
        r.git(&["checkout", "-q", "main"]);
        r.git(&["mv", "a.txt", "ours.txt"]);
        r.commit_all("ours");
        let m = git::merge::merge(&r.path, "x", false).unwrap();
        assert_eq!(m.result, "conflicts");
        for f in &m.conflicts {
            git::patch::resolve_conflict(&r.path, f, side).unwrap_or_else(|e| panic!("{side} of {f}: {e}"));
        }
        assert_eq!(r.git(&["ls-files"]), format!("{side}.txt\n"));
        assert_eq!(r.git(&["status", "--porcelain"]).lines().filter(|l| !l.starts_with(['A', 'D', 'R'])).count(), 0);
    }
}

#[test]
fn skipping_a_commit_with_unresolved_conflicts() {
    let r = Repo::new();
    r.write("a.txt", "1\n");
    r.write("b.txt", "1\n");
    r.commit_all("one");
    r.git(&["checkout", "-q", "-b", "topic"]);
    // Changed there, deleted here; then another conflict after it.
    r.write("a.txt", "topic\n");
    r.commit_all("changes a");
    r.write("b.txt", "topic\n");
    r.commit_all("changes b");
    r.write("c.txt", "topic\n");
    r.commit_all("adds c");
    r.git(&["checkout", "-q", "main"]);
    r.git(&["rm", "-q", "a.txt"]);
    r.write("b.txt", "main\n");
    r.commit_all("main");
    r.git(&["checkout", "-q", "topic"]);
    assert_eq!(git::rebase::rebase(&r.path, "main").unwrap().result, "conflicts");
    assert_eq!(git::rebase::skip_rebase(&r.path).unwrap().result, "conflicts");
    assert_eq!(git::rebase::skip_rebase(&r.path).unwrap().result, "rebased");
    assert_eq!(r.subjects()[..2], ["adds c", "main"]);
    assert_eq!(r.git(&["status", "--porcelain"]), "");
}

#[test]
fn a_merge_among_picked_commits_is_refused_before_anything_moves() {
    let r = in_a_conflicted_merge();
    r.write("a.txt", "both\n");
    git::patch::stage_all(&r.path).unwrap();
    git::commit::commit(&r.path, "Merge x", false, false).unwrap();
    let merge = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    let theirs = r.git(&["rev-parse", "x"]).trim().to_string();
    r.git(&["checkout", "-q", "-b", "other", "HEAD~1"]);
    let e = git::rebase::apply_commits(&r.path, &[theirs, merge], false).unwrap_err().to_string();
    assert!(e.contains("is a merge commit"), "{e}");
    assert_eq!((r.git(&["status", "--porcelain"]).as_str(), r.git(&["branch", "--show-current"]).as_str()), ("", "other\n"));
}

#[test]
fn a_snapshot_keeps_a_file_that_was_taken_out_of_the_index() {
    let r = Repo::new();
    r.write("a.txt", "1\n");
    r.commit_all("one");
    r.git(&["rm", "-q", "--cached", "a.txt"]);
    r.write("a.txt", "2\n");
    let before = r.git(&["status", "--porcelain"]);
    git::stash::snapshot(&r.path, Some("here")).unwrap();
    let id = git::stash::list(&r.path).unwrap()[0].oid.clone();
    r.write("a.txt", "3\n");
    git::stash::restore_snapshot(&r.path, &id).unwrap();
    assert_eq!((r.read("a.txt").as_str(), r.git(&["status", "--porcelain"])), ("2\n", before));
}

/// Lines picked while whitespace is ignored: only those, and what's hidden
/// stays as it was.
#[test]
fn picking_lines_while_whitespace_is_ignored() {
    let quiet = DiffSettings { ignore_whitespace: Some(true), ..s() };
    let r = Repo::new();
    r.write("a", "one\n  two\nthree\nfour\nfive\n");
    r.commit_all("one");
    let now = "one\n    two\nthree\nnew\nfour\nnewer\nfive\n";
    r.write("a", now);
    let fd = git::diff::unstaged_file(&r.path, "a", quiet).unwrap().unwrap();
    git::patch::stage_lines(&r.path, "a", &[pick(&fd, 0, &["newer"])], quiet, Some(&fd.stamp)).unwrap();
    assert_eq!(r.staged_content("a"), "one\n  two\nthree\nfour\nnewer\nfive\n");
    // All that's shown isn't all there is.
    let fd = git::diff::unstaged_file(&r.path, "a", quiet).unwrap().unwrap();
    git::patch::stage_lines(&r.path, "a", &[pick(&fd, 0, &["new"])], quiet, Some(&fd.stamp)).unwrap();
    assert_eq!(r.staged_content("a"), "one\n  two\nthree\nnew\nfour\nnewer\nfive\n");
    let fd = git::diff::staged_file(&r.path, "a", None, quiet).unwrap().unwrap();
    git::patch::unstage_lines(&r.path, "a", None, &[pick(&fd, 0, &["newer"])], quiet, Some(&fd.stamp)).unwrap();
    assert_eq!(r.staged_content("a"), "one\n  two\nthree\nnew\nfour\nfive\n");
    let fd = git::diff::unstaged_file(&r.path, "a", quiet).unwrap().unwrap();
    git::patch::discard_lines(&r.path, "a", &[pick(&fd, 0, &["newer"])], quiet, Some(&fd.stamp)).unwrap();
    assert_eq!(r.read("a"), now.replace("newer\n", ""));
}

/// Discarding many files at once is one checkout, not one for each.
#[test]
fn discarding_many_files_at_once() {
    let r = Repo::new();
    let names: Vec<String> = (0..300).map(|i| format!("dir{}/f{i}", i % 7)).collect();
    for n in &names {
        r.write(n, "before\n");
    }
    r.commit_all("one");
    for (i, n) in names.iter().enumerate() {
        match i % 3 {
            0 => std::fs::remove_file(Path::new(&r.path).join(n)).unwrap(),
            _ => r.write(n, "after\n"),
        }
    }
    r.write("new", "new\n");
    let mut all = names.clone();
    all.push("new".into());
    git::patch::discard_files(&r.path, &all).unwrap();
    assert_eq!(r.git(&["status", "--porcelain"]), "");
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.git(&["status", "--porcelain"]).lines().count(), 301);
    assert_eq!(r.read(&names[1]), "after\n");
}

#[test]
fn discarding_a_deleted_file_spares_the_folder_in_its_place() {
    let r = Repo::new();
    r.write("a", "1\n");
    r.commit_all("one");
    std::fs::remove_file(Path::new(&r.path).join("a")).unwrap();
    r.write("a/new", "not saved anywhere\n");
    let e = git::patch::discard_files(&r.path, &["a".to_string()]).unwrap_err().to_string();
    assert!(e.contains("folder called a"), "{e}");
    assert_eq!(r.read("a/new"), "not saved anywhere\n");
    // Both together: fine, and Undo brings the new file back.
    git::patch::discard_files(&r.path, &["a".to_string(), "a/new".to_string()]).unwrap();
    assert_eq!((r.read("a").as_str(), r.git(&["status", "--porcelain"]).as_str()), ("1\n", ""));
    git::undo::undo(&r.path).unwrap();
    assert_eq!(r.read("a/new"), "not saved anywhere\n");
}

/// Files that aren't in Git yet, where a pick or a rebase wants to put its
/// own: they're named, nothing is overwritten, and nothing has moved.
#[test]
fn untracked_files_are_safe_from_picks_and_rebases() {
    let r = Repo::new();
    r.write("a.txt", "1\n");
    r.write("b.txt", "1\n");
    r.commit_all("one");
    r.git(&["checkout", "-q", "-b", "topic"]);
    r.write("b.txt", "topic\n");
    r.commit_all("changes b");
    let picked = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    r.write("a.txt", "topic\n");
    r.commit_all("changes a");
    r.write("later.txt", "topic\n");
    r.commit_all("adds later");
    r.git(&["checkout", "-q", "main"]);
    r.git(&["rm", "-q", "b.txt"]);
    r.write("a.txt", "main\n");
    r.commit_all("without b");
    // b.txt is gone here, and there's a new one of that name.
    r.write("b.txt", "mine\n");
    let refused = |e: git::Error, name: &str| assert!(e.to_string().contains("isn't in Git yet") && e.to_string().contains(name), "{e}");
    refused(git::commit::cherry_pick(&r.path, &picked).map(|_| ()).unwrap_err(), "b.txt");
    refused(git::rebase::apply_commits(&r.path, &[picked.clone(), picked], false).map(|_| ()).unwrap_err(), "b.txt");
    assert_eq!((r.read("b.txt").as_str(), r.git(&["branch", "--show-current"]).as_str(), r.git(&["status", "--porcelain"]).as_str()), ("mine\n", "main\n", "?? b.txt\n"));

    // In the middle of a rebase: the last step brings later.txt.
    std::fs::remove_file(Path::new(&r.path).join("b.txt")).unwrap();
    r.git(&["checkout", "-q", "topic"]);
    assert_eq!(git::rebase::rebase(&r.path, "main").unwrap().result, "conflicts");
    assert_eq!(git::rebase::skip_rebase(&r.path).unwrap().result, "conflicts");
    r.write("later.txt", "mine\n");
    git::patch::resolve_conflict(&r.path, "a.txt", "theirs").unwrap();
    refused(git::rebase::continue_rebase(&r.path).map(|_| ()).unwrap_err(), "later.txt");
    assert_eq!(r.read("later.txt"), "mine\n");
    // Out of the way, and it goes on.
    std::fs::rename(Path::new(&r.path).join("later.txt"), Path::new(&r.path).join("kept.txt")).unwrap();
    assert_eq!(git::rebase::continue_rebase(&r.path).unwrap().result, "rebased");
    assert_eq!((r.read("later.txt").as_str(), r.read("kept.txt").as_str(), r.read("a.txt").as_str()), ("topic\n", "mine\n", "topic\n"));
    assert_eq!(r.subjects()[..3], ["adds later", "changes a", "without b"]);
}

/// Everything about a repository that undoing and redoing bring back.
fn everything(r: &Repo) -> String {
    let mut all = r.read(".git/HEAD");
    for args in [&["for-each-ref", "--format=%(refname) %(objectname) %(symref)"][..], &["ls-files", "-s"], &["status", "--porcelain", "-uall"]] {
        all += &format!("== {}\n{}", args[0], r.git(args));
    }
    // The stash list, without when each was put in it.
    let stashes = std::fs::read_to_string(Path::new(&r.path).join(".git/logs/refs/stash")).unwrap_or_default();
    all.extend(stashes.lines().map(|l| format!("{} {}\n", &l[41..81], l.split_once('\t').map_or("", |(_, m)| m))));
    // Settings, in whatever order their sections are.
    let mut config: Vec<String> = vec![];
    for l in r.read(".git/config").lines() {
        match l.starts_with('[') {
            true => config.push(l.into()),
            false => *config.last_mut().unwrap() += l,
        }
    }
    // (A heading with nothing under it is no setting.)
    config.retain(|c| c.contains(" = "));
    config.sort();
    all += &config.join("\n");
    for f in r.git(&["ls-files", "-co", "--exclude-standard", "-z"]).split('\0').filter(|f| !f.is_empty()) {
        let p = Path::new(&r.path).join(f);
        let what = match p.symlink_metadata() {
            Ok(m) if m.file_type().is_symlink() => format!("link to {:?}", std::fs::read_link(&p).unwrap()),
            Ok(_) => {
                #[cfg(unix)]
                let mode = std::os::unix::fs::PermissionsExt::mode(&p.metadata().unwrap().permissions()) & 0o111;
                #[cfg(not(unix))]
                let mode = 0;
                format!("{mode:o} {:?}", String::from_utf8_lossy(&std::fs::read(&p).unwrap()))
            }
            Err(_) => "gone".into(),
        };
        all += &format!("\n{f}: {what}");
    }
    all
}

#[test]
fn everything_undone_can_be_redone() {
    type Op = Box<dyn Fn(&Repo)>;
    /// main: a, b, c and one commit on top; "topic" with a commit of its own;
    /// a remote with "topic", a tag, two stashes, and changes to files.
    fn fixture(dirty: bool) -> (Repo, tempfile::TempDir) {
        let r = Repo::new();
        r.write("a.txt", &lines(20));
        r.write("b.txt", "b\n");
        r.write("dir/c [x].txt", "c\n");
        r.write("gone.txt", "soon\n");
        r.commit_all("one");
        r.git(&["checkout", "-q", "-b", "topic"]);
        r.write("topic.txt", "topic\n");
        r.commit_all("topic");
        r.git(&["checkout", "-q", "main"]);
        r.write("b.txt", "b2\n");
        r.commit_all("two");
        r.git(&["tag", "-a", "v1", "-m", "first"]);
        let remote = tempfile::tempdir().unwrap();
        Command::new("git").args(["init", "-q", "--bare"]).arg(remote.path()).status().unwrap();
        r.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
        r.git(&["push", "-q", "-u", "origin", "topic"]);
        r.git(&["config", "branch.topic.description", "with \"quotes\" and \\"]);
        r.git(&["branch", "other", "main"]);
        git::stack::set_parent(&r.path, "topic", Some("other")).unwrap();
        for n in ["first", "second"] {
            r.write("b.txt", &format!("{n}\n"));
            r.write(&format!("{n} new.txt"), n);
            git::stash::save(&r.path, Some(n), true, false, true).unwrap();
        }
        if dirty {
            r.write("a.txt", &lines(20).replace("line 3\n", "line three\n").replace("line 18\n", ""));
            r.write("staged.txt", "staged\n");
            r.git(&["add", "staged.txt"]);
            r.write("new/deep.txt", "not in git\n");
            std::fs::remove_file(Path::new(&r.path).join("gone.txt")).unwrap();
        }
        (r, remote)
    }
    fn strings(p: &[&str]) -> Vec<String> {
        p.iter().map(|s| s.to_string()).collect()
    }
    fn head(r: &Repo, rev: &str) -> String {
        r.git(&["rev-parse", rev]).trim().to_string()
    }
    // What to do, whether it starts with changes, and doing it.
    let ops: Vec<(&str, bool, Op)> = vec![
        ("stage a file", true, Box::new(|r| git::patch::stage_files(&r.path, &strings(&["a.txt"])).unwrap())),
        ("stage all", true, Box::new(|r| git::patch::stage_all(&r.path).unwrap())),
        ("unstage", true, Box::new(|r| git::patch::unstage_files(&r.path, &strings(&["staged.txt"])).unwrap())),
        ("discard", true, Box::new(|r| git::patch::discard_files(&r.path, &strings(&["a.txt", "new/deep.txt", "gone.txt"])).unwrap())),
        ("ignore", true, Box::new(|r| assert!(git::files::ignore(&r.path, "*.log").unwrap()))),
        ("restore a file", false, Box::new(|r| git::files::restore_file(&r.path, "HEAD~1", "b.txt").unwrap())),
        ("commit", true, Box::new(|r| drop(git::commit::commit(&r.path, "three", false, true).unwrap()))),
        ("amend", true, Box::new(|r| drop(git::commit::commit(&r.path, "two, better", true, true).unwrap()))),
        ("cherry-pick", false, Box::new(|r| drop(git::commit::cherry_pick(&r.path, &head(r, "topic")).unwrap()))),
        ("revert", false, Box::new(|r| drop(git::commit::revert(&r.path, &head(r, "main")).unwrap()))),
        ("reset hard", false, Box::new(|r| git::commit::reset(&r.path, &head(r, "main~1"), "hard").unwrap())),
        ("reset hard, with changes", true, Box::new(|r| git::commit::reset(&r.path, &head(r, "main~1"), "hard").unwrap())),
        ("reset hard to where it is", true, Box::new(|r| git::commit::reset(&r.path, &head(r, "HEAD"), "hard").unwrap())),
        ("reset mixed", true, Box::new(|r| git::commit::reset(&r.path, &head(r, "main~1"), "mixed").unwrap())),
        ("reset soft", true, Box::new(|r| git::commit::reset(&r.path, &head(r, "main~1"), "soft").unwrap())),
        ("merge", false, Box::new(|r| drop(git::merge::merge(&r.path, "topic", true).unwrap()))),
        ("rebase", false, Box::new(|r| drop(git::rebase::rebase(&r.path, "topic").unwrap()))),
        ("check out", false, Box::new(|r| git::branches::checkout_branch(&r.path, "topic").unwrap())),
        ("check out a commit", true, Box::new(|r| git::branches::checkout_commit(&r.path, &head(r, "main~1")).unwrap())),
        ("new branch", true, Box::new(|r| git::branches::create_branch(&r.path, "fresh", None, false).unwrap())),
        ("delete a branch", true, Box::new(|r| git::branches::delete_branch(&r.path, "topic", true).unwrap())),
        ("delete branches", true, Box::new(|r| assert_eq!(git::branches::delete_branches(&r.path, &strings(&["topic", "other"]), true).unwrap(), 2))),
        ("rename", false, Box::new(|r| git::branches::rename_branch(&r.path, "other", "else/where").unwrap())),
        ("track", false, Box::new(|r| git::branches::set_upstream(&r.path, "main", Some("origin/topic")).unwrap())),
        ("track nothing", false, Box::new(|r| git::branches::set_upstream(&r.path, "topic", None).unwrap())),
        ("tag", false, Box::new(|r| git::branches::create_tag(&r.path, "v2", "HEAD", Some("second")).unwrap())),
        ("delete a tag", false, Box::new(|r| git::branches::delete_tag(&r.path, "v1").unwrap())),
        ("add a remote", false, Box::new(|r| git::branches::add_remote(&r.path, "fork", "https://example.com/x.git").unwrap())),
        ("remove a remote", false, Box::new(|r| git::branches::remove_remote(&r.path, "origin").unwrap())),
        ("stash", true, Box::new(|r| git::stash::save(&r.path, Some("all of it"), true, false, false).unwrap())),
        ("stash, not new files", true, Box::new(|r| git::stash::save(&r.path, None, false, false, false).unwrap())),
        ("stash, keep staged", true, Box::new(|r| git::stash::save(&r.path, None, true, true, false).unwrap())),
        ("stash some", true, Box::new(|r| git::stash::save_paths(&r.path, None, true, false, false, &strings(&["a.txt", "new"])).unwrap())),
        ("apply a stash", false, Box::new(|r| git::stash::apply(&r.path, 1).unwrap())),
        ("pop a stash", false, Box::new(|r| git::stash::pop(&r.path, 0, false).unwrap())),
        ("apply onto changes", true, Box::new(|r| git::stash::apply(&r.path, 0).unwrap())),
        ("pop onto changes", true, Box::new(|r| git::stash::pop(&r.path, 0, false).unwrap())),
        ("drop a stash", false, Box::new(|r| git::stash::drop(&r.path, 0).unwrap())),
        ("drop stashes", false, Box::new(|r| {
            let all = git::stash::list(&r.path).unwrap().into_iter().map(|s| s.oid).collect::<Vec<_>>();
            git::stash::drop_many(&r.path, &all).unwrap();
        })),
    ];
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
            match e.file_type().unwrap().is_dir() {
                true => copy(&e.path(), &to.join(e.file_name())),
                false => drop(std::fs::copy(e.path(), to.join(e.file_name())).unwrap()),
            }
        }
    }
    let made = [fixture(false), fixture(true)];
    for (name, dirty, op) in ops {
        let dir = tempfile::tempdir().unwrap();
        copy(Path::new(&made[dirty as usize].0.path), dir.path());
        let r = Repo { path: dir.path().to_string_lossy().into_owned(), _dir: dir };
        assert!(git::undo::undone(&r.path).unwrap().is_none());
        op(&r);
        let done = everything(&r);
        let label = git::undo::undo(&r.path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let undone = everything(&r);
        assert_ne!(done, undone, "{name}");
        assert_eq!(git::undo::undone(&r.path).unwrap().map(|e| e.label), Some(label.clone()), "{name}");
        assert_eq!(git::undo::redo(&r.path).unwrap_or_else(|e| panic!("{name}: {e}")), label);
        assert_eq!(everything(&r), done, "{name}, redone");
        assert!(git::undo::undone(&r.path).unwrap().is_none());
        assert_eq!(git::undo::undo(&r.path).unwrap_or_else(|e| panic!("{name}, again: {e}")), label);
        assert_eq!(everything(&r), undone, "{name}, undone again");
    }
}

#[test]
fn redo_goes_forward_one_step_at_a_time() {
    let r = Repo::new();
    r.write("a.txt", "one\n");
    r.commit_all("one");
    let mut states = vec![everything(&r)];
    r.write("a.txt", "two\n");
    git::patch::stage_all(&r.path).unwrap();
    git::commit::commit(&r.path, "two", false, true).unwrap();
    git::branches::create_branch(&r.path, "next", None, true).unwrap();
    git::branches::create_tag(&r.path, "t", "HEAD", None).unwrap();
    let end = everything(&r);
    let mut undone = vec![];
    while !git::undo::list(&r.path).unwrap().is_empty() {
        states.push(everything(&r));
        undone.push(git::undo::undo(&r.path).unwrap());
    }
    for label in undone.iter().rev() {
        assert_eq!(&git::undo::redo(&r.path).unwrap(), label);
        assert_eq!(Some(everything(&r)), states.pop());
    }
    assert_eq!(everything(&r), end);
    assert!(git::undo::redo(&r.path).unwrap_err().to_string().contains("Nothing to redo"));

    // Doing something else is a new course.
    git::undo::undo(&r.path).unwrap();
    git::branches::create_tag(&r.path, "other", "HEAD", None).unwrap();
    assert!(git::undo::undone(&r.path).unwrap().is_none());
    assert!(git::undo::redo(&r.path).is_err());
}

#[test]
fn redo_refuses_when_something_changed_since() {
    let r = Repo::new();
    r.write("a.txt", "one\n");
    r.commit_all("one");
    r.write("a.txt", "mine\n");
    git::patch::discard_files(&r.path, &["a.txt".to_string()]).unwrap();
    git::undo::undo(&r.path).unwrap();
    // Edited since: discarding again would lose that.
    r.write("a.txt", "mine, and more\n");
    assert!(git::undo::redo(&r.path).unwrap_err().to_string().contains("a.txt changed since"));
    assert_eq!(r.read("a.txt"), "mine, and more\n");

    // A commit made in a terminal.
    r.commit_all("two");
    git::undo::undo(&r.path).unwrap_err();
    git::branches::create_tag(&r.path, "t", "HEAD", None).unwrap();
    git::undo::undo(&r.path).unwrap();
    r.write("a.txt", "three\n");
    r.commit_all("three");
    assert!(git::undo::undone(&r.path).unwrap().is_none());
    assert!(git::undo::redo(&r.path).is_err());
    assert!(r.git(&["tag"]).is_empty());
}

#[test]
fn undoing_the_first_commit_can_be_redone() {
    let r = Repo::new();
    r.write("a.txt", "one\n");
    git::patch::stage_all(&r.path).unwrap();
    git::commit::commit(&r.path, "one", false, true).unwrap();
    let id = r.git(&["rev-parse", "HEAD"]);
    git::undo::undo(&r.path).unwrap();
    assert!(r.git(&["for-each-ref"]).is_empty());
    git::undo::redo(&r.path).unwrap();
    assert_eq!(r.git(&["rev-parse", "main"]), id);
    assert!(r.git(&["status", "--porcelain"]).is_empty());
}

#[test]
fn pushing_to_a_branch_of_another_name() {
    let r = Repo::new();
    let server = tempfile::tempdir().unwrap();
    Command::new("git").args(["init", "-q", "--bare", "-b", "main"]).arg(server.path()).status().unwrap();
    r.git(&["remote", "add", "origin", server.path().to_str().unwrap()]);
    r.write("a.txt", "one\n");
    r.commit_all("one");
    let push = |to: Option<&str>, force: bool, track: bool| git::remote::push_to(&r.path, None, Some("origin"), to, force, true, track, false, None, None).map_err(|e| e.to_string());
    let there = |name: &str| r.git(&["ls-remote", "origin", &format!("refs/heads/{name}")]).split_whitespace().next().map(str::to_string);
    let here = || Some(r.git(&["rev-parse", "HEAD"]).trim().to_string());
    let tracks = || git::status::status(&r.path).unwrap().upstream;

    // Once, without tracking it.
    assert_eq!(push(Some("release/1.0"), false, false).unwrap(), "origin/release/1.0");
    assert_eq!(there("release/1.0"), here());
    assert_eq!(tracks(), None);
    assert_eq!(there("main"), None);
    // And tracking it from then on: a plain push goes there too.
    push(Some("trunk"), false, true).unwrap();
    assert_eq!(tracks().as_deref(), Some("origin/trunk"));
    r.write("a.txt", "two\n");
    r.commit_all("two");
    assert_eq!(push(None, false, false).unwrap(), "origin/trunk");
    assert_eq!(there("trunk"), here());
    // The other one again: it still tracks trunk.
    push(Some("release/1.0"), false, false).unwrap();
    assert_eq!(tracks().as_deref(), Some("origin/trunk"));

    r.git(&["commit", "-q", "--amend", "-m", "two, again"]);
    assert!(push(Some("release/1.0"), false, false).unwrap_err().starts_with("REJECTED:"));
    push(Some("release/1.0"), true, false).unwrap();
    assert_eq!(there("release/1.0"), here());
    assert_ne!(there("trunk"), here());
    assert!(push(Some("not a..name"), false, false).unwrap_err().contains("isn't a valid branch name"));
}

#[test]
fn pushing_all_tags_leaves_the_remotes_own_alone() {
    let r = Repo::new();
    let server = tempfile::tempdir().unwrap();
    Command::new("git").args(["init", "-q", "--bare"]).arg(server.path()).status().unwrap();
    r.git(&["remote", "add", "origin", server.path().to_str().unwrap()]);
    r.write("a.txt", "one\n");
    r.commit_all("one");
    git::remote::push_tags(&r.path, "origin", None, None).unwrap();
    r.git(&["tag", "v1"]);
    r.git(&["tag", "-a", "v2", "-m", "second"]);
    git::remote::push_tags(&r.path, "origin", None, None).unwrap();
    let there = || r.git(&["ls-remote", "--tags", "--refs", "origin"]);
    let first = there();
    assert_eq!(first.lines().count(), 2);
    git::remote::push_tags(&r.path, "origin", None, None).unwrap();

    // v1 is something else here now; v3 is new.
    r.write("a.txt", "two\n");
    r.commit_all("two");
    r.git(&["tag", "-f", "v1"]);
    r.git(&["tag", "v3"]);
    let e = git::remote::push_tags(&r.path, "origin", None, None).unwrap_err().to_string();
    assert!(e.contains("has a tag v1 already"), "{e}");
    let now = there();
    assert_eq!(now.lines().count(), 3);
    assert_eq!(now.lines().next(), first.lines().next(), "v1 is as it was");
}

#[test]
fn a_deleted_branch_comes_back_with_its_settings() {
    let r = Repo::new();
    r.write("a.txt", "one\n");
    r.commit_all("one");
    r.git(&["branch", "topic"]);
    r.git(&["remote", "add", "origin", "https://example.com/x.git"]);
    // It tracks a branch that's gone from the remote.
    r.git(&["config", "branch.topic.remote", "origin"]);
    r.git(&["config", "branch.topic.merge", "refs/heads/topic"]);
    r.git(&["config", "branch.topic.rebase", "true"]);
    let settings = || r.git(&["config", "--local", "--get-regexp", "^branch\\."]);
    let before = settings();
    git::branches::delete_branch(&r.path, "topic", true).unwrap();
    git::undo::undo(&r.path).unwrap();
    assert_eq!(settings(), before);
}

#[test]
fn undoing_a_stash_applied_over_changes_takes_out_just_its_changes() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.write("b.txt", "b\n");
    r.commit_all("one");
    r.write("a.txt", "stashed\n");
    r.write("new/deep/file.txt", "stashed\n");
    git::stash::save(&r.path, Some("s"), true, false, true).unwrap();
    r.write("b.txt", "mine\n");
    r.write("mine.txt", "mine\n");
    r.git(&["add", "mine.txt"]);
    let before = everything(&r);
    for pop in [false, true] {
        match pop {
            true => git::stash::pop(&r.path, 0, false).unwrap(),
            false => git::stash::apply(&r.path, 0).unwrap(),
        }
        assert_eq!(r.read("a.txt"), "stashed\n");
        // Work on another file goes on meanwhile.
        r.write("b.txt", "mine, and more\n");
        git::undo::undo(&r.path).unwrap();
        assert_eq!(r.read("b.txt"), "mine, and more\n");
        r.write("b.txt", "mine\n");
        assert_eq!(everything(&r), before);
        assert!(!Path::new(&r.path).join("new").exists());
    }

    // One that conflicts, the same: back to how it was, conflicts gone.
    r.write("a.txt", "other\n");
    r.git(&["commit", "-q", "-m", "two", "a.txt"]);
    let before = everything(&r);
    git::stash::pop(&r.path, 0, false).unwrap_err();
    assert!(r.read("a.txt").contains("<<<<<<<"));
    git::undo::undo(&r.path).unwrap();
    assert_eq!(everything(&r), before);
    // Resolved by hand since: that's not thrown away.
    git::stash::pop(&r.path, 0, false).unwrap_err();
    r.write("a.txt", "resolved\n");
    assert!(git::undo::undo(&r.path).unwrap_err().to_string().contains("a.txt changed since"));
    assert_eq!(r.read("a.txt"), "resolved\n");
}

#[test]
fn undoing_a_hard_reset_brings_uncommitted_changes_back() {
    let r = Repo::new();
    r.write("a.txt", "a\n");
    r.write("old.txt", "old\n");
    r.commit_all("one");
    std::fs::remove_file(Path::new(&r.path).join("old.txt")).unwrap();
    r.write("a.txt", "a2\n");
    r.commit_all("two");
    // Changed, staged and changed again, new and staged, deleted; and a file
    // that isn't in git where the first commit has one.
    r.write("a.txt", "staged\n");
    r.write("new.txt", "new\n");
    r.git(&["add", "-A"]);
    r.write("a.txt", "staged, and more\n");
    r.write("old.txt", "not in git\n");
    r.write("notes.txt", "not in git either\n");
    let before = everything(&r);
    let first = r.git(&["rev-parse", "HEAD~1"]).trim().to_string();
    git::commit::reset(&r.path, &first, "hard").unwrap();
    assert_eq!((r.read("a.txt"), r.read("old.txt")), ("a\n".into(), "old\n".into()));
    let after = everything(&r);
    git::undo::undo(&r.path).unwrap();
    assert_eq!(everything(&r), before);
    git::undo::redo(&r.path).unwrap();
    assert_eq!(everything(&r), after);
    // Work since then isn't thrown away for it.
    r.write("a.txt", "since\n");
    assert!(git::undo::undo(&r.path).unwrap_err().to_string().starts_with("Commit or stash your changes"));
    assert_eq!(r.read("a.txt"), "since\n");
}
