//! Opening a diff or a conflict in an external tool (Meld, VS Code, Beyond
//! Compare, KDiff3, …), or in whatever git's own difftool/mergetool settings
//! name. The two (or three) versions are written to temporary files; the
//! working-tree file is passed as itself, so edits made in the tool stick.

use super::{err, open, Error, Result};
use crate::platform::quiet_command;
use git2::Repository;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;

struct Preset {
    id: &'static str,
    name: &'static str,
    /// Programs to look for, first found wins.
    bins: &'static [&'static str],
    diff: &'static str,
    merge: &'static str,
}

const PRESETS: &[Preset] = &[
    Preset { id: "meld", name: "Meld", bins: &["meld"], diff: "$LOCAL $REMOTE", merge: "$LOCAL $BASE $REMOTE --output=$MERGED" },
    Preset { id: "vscode", name: "Visual Studio Code", bins: &["code", "codium", "code-oss"], diff: "--new-window --wait --diff $LOCAL $REMOTE", merge: "--new-window --wait --merge $LOCAL $REMOTE $BASE $MERGED" },
    Preset { id: "kdiff3", name: "KDiff3", bins: &["kdiff3"], diff: "$LOCAL $REMOTE", merge: "$BASE $LOCAL $REMOTE -o $MERGED" },
    Preset { id: "bc", name: "Beyond Compare", bins: &["bcompare", "bcomp", "BCompare"], diff: "$LOCAL $REMOTE", merge: "$LOCAL $REMOTE $BASE $MERGED" },
    Preset { id: "p4merge", name: "P4Merge", bins: &["p4merge"], diff: "$LOCAL $REMOTE", merge: "$BASE $LOCAL $REMOTE $MERGED" },
    Preset { id: "kaleidoscope", name: "Kaleidoscope", bins: &["ksdiff"], diff: "--partial-changeset --wait $LOCAL $REMOTE", merge: "--merge --wait --output $MERGED --base $BASE -- $LOCAL $REMOTE" },
    Preset { id: "winmerge", name: "WinMerge", bins: &["WinMergeU", "winmergeu"], diff: "/e /u /wl $LOCAL $REMOTE", merge: "/e /u /wl /wr /am /o $MERGED $LOCAL $BASE $REMOTE" },
    Preset { id: "kompare", name: "Kompare", bins: &["kompare"], diff: "$LOCAL $REMOTE", merge: "" },
];

/// Code editors: how to open a file at a line. A folder opens as a project.
struct Editor {
    id: &'static str,
    name: &'static str,
    bins: &'static [&'static str],
    /// Its name in /Applications, for a Mac without its command-line helper.
    app: &'static str,
    at_line: &'static str,
}

const EDITORS: &[Editor] = &[
    Editor { id: "vscode", name: "Visual Studio Code", bins: &["code", "com.visualstudio.code"], app: "Visual Studio Code", at_line: "--goto $FILE:$LINE" },
    Editor { id: "vscodium", name: "VSCodium", bins: &["codium", "vscodium", "com.vscodium.codium"], app: "VSCodium", at_line: "--goto $FILE:$LINE" },
    Editor { id: "cursor", name: "Cursor", bins: &["cursor"], app: "Cursor", at_line: "--goto $FILE:$LINE" },
    Editor { id: "windsurf", name: "Windsurf", bins: &["windsurf"], app: "Windsurf", at_line: "--goto $FILE:$LINE" },
    Editor { id: "zed", name: "Zed", bins: &["zed", "zeditor", "zedit", "dev.zed.Zed"], app: "Zed", at_line: "$FILE:$LINE" },
    Editor { id: "sublime", name: "Sublime Text", bins: &["subl", "sublime_text", "com.sublimetext.three"], app: "Sublime Text", at_line: "$FILE:$LINE" },
    Editor { id: "idea", name: "IntelliJ IDEA", bins: &["idea", "idea.sh", "idea-ultimate", "idea-community", "intellij-idea-ultimate", "intellij-idea-community"], app: "IntelliJ IDEA", at_line: "--line $LINE $FILE" },
    Editor { id: "webstorm", name: "WebStorm", bins: &["webstorm", "webstorm.sh"], app: "WebStorm", at_line: "--line $LINE $FILE" },
    Editor { id: "pycharm", name: "PyCharm", bins: &["pycharm", "pycharm.sh", "pycharm-professional", "pycharm-community", "charm"], app: "PyCharm", at_line: "--line $LINE $FILE" },
    Editor { id: "rustrover", name: "RustRover", bins: &["rustrover", "rustrover.sh"], app: "RustRover", at_line: "--line $LINE $FILE" },
    Editor { id: "clion", name: "CLion", bins: &["clion", "clion.sh"], app: "CLion", at_line: "--line $LINE $FILE" },
    Editor { id: "goland", name: "GoLand", bins: &["goland", "goland.sh"], app: "GoLand", at_line: "--line $LINE $FILE" },
    Editor { id: "phpstorm", name: "PhpStorm", bins: &["phpstorm", "phpstorm.sh"], app: "PhpStorm", at_line: "--line $LINE $FILE" },
    Editor { id: "rider", name: "Rider", bins: &["rider", "rider.sh"], app: "Rider", at_line: "--line $LINE $FILE" },
    Editor { id: "kate", name: "Kate", bins: &["kate"], app: "Kate", at_line: "-l $LINE $FILE" },
    Editor { id: "gnome-text-editor", name: "GNOME Text Editor", bins: &["gnome-text-editor"], app: "", at_line: "+$LINE $FILE" },
    Editor { id: "gnome-builder", name: "GNOME Builder", bins: &["gnome-builder"], app: "", at_line: "$FILE" },
    Editor { id: "geany", name: "Geany", bins: &["geany"], app: "Geany", at_line: "--line $LINE $FILE" },
    Editor { id: "gedit", name: "gedit", bins: &["gedit"], app: "", at_line: "+$LINE $FILE" },
    Editor { id: "xed", name: "Xed", bins: &["xed"], app: "", at_line: "+$LINE $FILE" },
    Editor { id: "emacs", name: "Emacs", bins: &["emacs"], app: "Emacs", at_line: "+$LINE $FILE" },
    Editor { id: "gvim", name: "GVim", bins: &["gvim"], app: "", at_line: "+$LINE $FILE" },
    Editor { id: "notepad++", name: "Notepad++", bins: &["notepad++"], app: "", at_line: "-n$LINE $FILE" },
    Editor { id: "bbedit", name: "BBEdit", bins: &["bbedit"], app: "BBEdit", at_line: "+$LINE $FILE" },
];

/// A Mac app's bundle, if it's installed.
fn mac_app(name: &str) -> Option<PathBuf> {
    if !cfg!(target_os = "macos") || name.is_empty() {
        return None;
    }
    let home = dirs::home_dir().map(|h| h.join("Applications"));
    [Some(PathBuf::from("/Applications")), home].into_iter().flatten().map(|d| d.join(format!("{name}.app"))).find(|p| p.is_dir())
}

/// The editors that are installed.
pub fn editors() -> Vec<ToolInfo> {
    EDITORS
        .iter()
        .filter(|e| find(e.bins).is_some() || mac_app(e.app).is_some())
        .map(|e| ToolInfo { id: e.id.into(), name: e.name.into(), installed: true, merges: false })
        .collect()
}

/// The command to open `path` in an editor: one of the above, or a custom
/// command line ("nvim-qt $FILE"; the file goes at the end if it isn't named).
fn editor_command(editor: &str, custom: &str, path: &Path, line: Option<u32>) -> Result<std::process::Command> {
    let is_file = path.is_file();
    let (program, template, app) = if editor == "custom" {
        let w = words(custom);
        let Some(first) = w.first() else { return err("Enter the command for your editor in Preferences → Diffs & Git.") };
        let mut rest = w[1..].to_vec();
        if !rest.iter().any(|a| a.contains("$FILE")) {
            rest.push("$FILE".into());
        }
        (PathBuf::from(first), rest, None)
    } else {
        let e = EDITORS.iter().find(|e| e.id == editor).ok_or_else(|| Error::Msg(format!("Unknown editor '{editor}'.")))?;
        // Only a file has lines; a folder is opened as it is.
        let t = if line.is_some() && is_file { words(e.at_line) } else { vec!["$FILE".to_string()] };
        match (find(e.bins), mac_app(e.app)) {
            (Some(bin), _) => (bin, t, None),
            (None, Some(app)) => ("open".into(), vec!["$FILE".to_string()], Some(app)),
            _ => return err(format!("{} isn't installed (looked for {}).", e.name, e.bins.join(", "))),
        }
    };
    let mut cmd = quiet_command(program);
    if let Some(app) = app {
        cmd.arg("-a").arg(app);
    }
    for a in template {
        cmd.arg(a.replace("$LINE", &line.unwrap_or(1).to_string()).replace("$FILE", &path.to_string_lossy()));
    }
    Ok(cmd)
}

/// Open a file (at a line) or a folder in the person's editor.
pub fn open_in_editor(editor: &str, custom: &str, path: &str, line: Option<u32>) -> Result<()> {
    let path = crate::platform::native_path(path);
    if !path.exists() {
        return err(format!("{} isn't there any more.", path.display()));
    }
    let mut cmd = editor_command(editor, custom, &path, line)?;
    if let Some(dir) = if path.is_dir() { Some(path.as_path()) } else { path.parent() } {
        cmd.current_dir(dir);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = crate::platform::detach(&mut cmd).spawn().map_err(|e| Error::Msg(format!("Couldn't start the editor: {e}")))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub merges: bool,
}

fn find(bins: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) { vec![".exe".into(), ".cmd".into(), String::new()] } else { vec![String::new()] };
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    if cfg!(target_os = "macos") {
        dirs.push("/usr/local/bin".into());
        dirs.push("/opt/homebrew/bin".into());
    } else if cfg!(target_os = "linux") {
        // Where Flatpak and JetBrains' Toolbox put their commands, which
        // aren't on every session's PATH.
        dirs.push("/var/lib/flatpak/exports/bin".into());
        if let Some(data) = dirs::data_dir() {
            dirs.push(data.join("flatpak/exports/bin"));
            dirs.push(data.join("JetBrains/Toolbox/scripts"));
        }
    }
    for b in bins {
        for d in &dirs {
            for e in &exts {
                let p = d.join(format!("{b}{e}"));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// The tools Arbor knows, and which are installed.
pub fn list() -> Vec<ToolInfo> {
    PRESETS
        .iter()
        .map(|p| ToolInfo { id: p.id.into(), name: p.name.into(), installed: find(p.bins).is_some(), merges: !p.merge.is_empty() })
        .collect()
}

/// Split a command line into words, keeping "quoted parts" together.
pub fn words(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has = false;
    for ch in s.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (None, '"') | (None, '\'') => {
                quote = Some(ch);
                has = true;
            }
            (None, c) if c.is_whitespace() => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            (_, c) => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

/// The program and arguments for a tool: a preset id, or a custom command
/// line using $LOCAL, $REMOTE, $BASE and $MERGED.
fn command(tool: &str, custom: &str, merge: bool, vars: &[(&str, &Path)]) -> Result<std::process::Command> {
    let (program, template): (PathBuf, String) = if tool == "custom" {
        let w = words(custom);
        let Some(first) = w.first() else { return err("Enter the command for your tool in Preferences → Diffs & Git.") };
        (PathBuf::from(first), w[1..].join("\u{1f}"))
    } else {
        let p = PRESETS.iter().find(|p| p.id == tool).ok_or_else(|| Error::Msg(format!("Unknown tool '{tool}'.")))?;
        let t = if merge { p.merge } else { p.diff };
        if t.is_empty() {
            return err(format!("{} can't resolve conflicts. Pick another merge tool in Preferences → Diffs & Git.", p.name));
        }
        let bin = find(p.bins).ok_or_else(|| Error::Msg(format!("{} isn't installed (looked for {}).", p.name, p.bins.join(", "))))?;
        (bin, words(t).join("\u{1f}"))
    };
    let mut cmd = quiet_command(program);
    for arg in template.split('\u{1f}').filter(|a| !a.is_empty()) {
        let mut a = arg.to_string();
        for (k, v) in vars {
            a = a.replace(k, &v.to_string_lossy());
        }
        cmd.arg(a);
    }
    Ok(cmd)
}

fn blob_at(repo: &Repository, spec: &str, path: &str) -> Option<Vec<u8>> {
    let tree = repo.revparse_single(spec).ok()?.peel_to_tree().ok()?;
    let e = tree.get_path(Path::new(path)).ok()?;
    Some(repo.find_blob(e.id()).ok()?.content().to_vec())
}

fn index_blob(repo: &Repository, path: &str, stage: i32) -> Option<Vec<u8>> {
    let idx = repo.index().ok()?;
    let e = idx.get_path(Path::new(path), stage)?;
    Some(repo.find_blob(e.id).ok()?.content().to_vec())
}

/// A temporary copy named like the original ("server.rs" → "server.LOCAL.rs").
fn temp_copy(dir: &Path, path: &str, label: &str, bytes: &[u8]) -> Result<PathBuf> {
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
    let file = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem}.{label}.{ext}"),
        _ => format!("{name}.{label}"),
    };
    let p = dir.join(file);
    std::fs::write(&p, bytes)?;
    Ok(p)
}

/// A new private folder for a tool's copies (made with a random name and
/// only its owner's access, so nobody else can plant or swap files there).
/// It's kept: the diff tool goes on reading it after Arbor returns.
fn temp_dir() -> Result<PathBuf> {
    Ok(tempfile::Builder::new().prefix("arbor-tool-").tempdir()?.keep())
}

/// Start a tool that goes on by itself.
fn start(cmd: &mut std::process::Command, what: &str) -> Result<()> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| Error::Msg(format!("Couldn't start {what}: {e}")))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// The file `path` was before a commit (or what's staged) renamed it, as it was then.
fn before_rename(repo: &Repository, path: &str, area: &str) -> Option<Vec<u8>> {
    let mut diff = if area == "staged" {
        repo.diff_tree_to_index(Some(&repo.head().ok()?.peel_to_tree().ok()?), None, None).ok()?
    } else {
        let c = repo.revparse_single(area).ok()?.peel_to_commit().ok()?;
        repo.diff_tree_to_tree(Some(&c.parent(0).ok()?.tree().ok()?), Some(&c.tree().ok()?), None).ok()?
    };
    diff.find_similar(None).ok()?;
    let was = diff.deltas().find(|d| d.status() == git2::Delta::Renamed && d.new_file().path() == Some(Path::new(path)))?.old_file().id();
    Some(repo.find_blob(was).ok()?.content().to_vec())
}

/// Open the change to `path` in a diff tool. `area`: "unstaged" (index ↔
/// working tree), "staged" (HEAD ↔ index), or a commit id (parent ↔ commit).
/// Returns right away; the tool runs on its own.
pub fn diff(repo_path: &str, path: &str, area: &str, tool: &str, custom: &str) -> Result<()> {
    let repo = open(repo_path)?;
    let root = repo.workdir().map(Path::to_path_buf).unwrap_or_default();
    if tool == "git" {
        let mut c = quiet_command("git");
        c.current_dir(&root).args(["difftool", "--no-prompt"]);
        match area {
            "unstaged" => {}
            "staged" => {
                c.arg("--cached");
            }
            commit => {
                super::oid(commit)?;
                c.arg(format!("{commit}^!"));
            }
        }
        return start(c.arg("--").arg(path), "git difftool");
    }
    let dir = temp_dir()?;
    let (local, mut remote) = match area {
        "unstaged" => {
            let old = index_blob(&repo, path, 0).or_else(|| blob_at(&repo, "HEAD", path)).unwrap_or_default();
            (temp_copy(&dir, path, "INDEX", &old)?, super::in_workdir(&root, path)?)
        }
        "staged" => {
            let old = blob_at(&repo, "HEAD", path).or_else(|| before_rename(&repo, path, area)).unwrap_or_default();
            let new = index_blob(&repo, path, 0).unwrap_or_default();
            (temp_copy(&dir, path, "HEAD", &old)?, temp_copy(&dir, path, "STAGED", &new)?)
        }
        commit => {
            let c = repo.revparse_single(commit)?.peel_to_commit()?;
            let short = super::short(c.id());
            let new = blob_at(&repo, commit, path).unwrap_or_default();
            let old = c.parent(0).ok().and_then(|p| blob_at(&repo, &p.id().to_string(), path)).or_else(|| before_rename(&repo, path, area)).unwrap_or_default();
            (temp_copy(&dir, path, &format!("{short}~"), &old)?, temp_copy(&dir, path, &short, &new)?)
        }
    };
    if !remote.exists() {
        // Deleted in the working tree: compare against an empty file.
        remote = temp_copy(&dir, path, "DELETED", b"")?;
    }
    let mut cmd = command(tool, custom, false, &[("$LOCAL", &local), ("$REMOTE", &remote)])?;
    start(cmd.current_dir(&root), "the diff tool")
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MergeResult {
    /// The file still has conflict markers (or the tool was closed without saving).
    pub markers_left: bool,
}

/// Resolve a conflicted file in a merge tool and wait for it to close.
pub fn merge(repo_path: &str, path: &str, tool: &str, custom: &str) -> Result<MergeResult> {
    let repo = open(repo_path)?;
    let root = repo.workdir().map(Path::to_path_buf).unwrap_or_default();
    let merged = super::in_workdir(&root, path)?;
    if tool == "git" {
        let st = quiet_command("git")
            .current_dir(&root)
            .args(["mergetool", "--no-prompt", "--"])
            .arg(path)
            .stdin(Stdio::null())
            .status()
            .map_err(|e| Error::Msg(format!("Couldn't run git mergetool: {e}")))?;
        let _ = st;
    } else {
        let dir = temp_dir()?;
        let base = temp_copy(&dir, path, "BASE", &index_blob(&repo, path, 1).unwrap_or_default())?;
        let local = temp_copy(&dir, path, "LOCAL", &index_blob(&repo, path, 2).unwrap_or_default())?;
        let remote = temp_copy(&dir, path, "REMOTE", &index_blob(&repo, path, 3).unwrap_or_default())?;
        let mut cmd = command(tool, custom, true, &[("$BASE", &base), ("$LOCAL", &local), ("$REMOTE", &remote), ("$MERGED", &merged)])?;
        cmd.current_dir(&root).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        cmd.status().map_err(|e| Error::Msg(format!("Couldn't start the merge tool: {e}")))?;
        let _ = std::fs::remove_dir_all(&dir);
    }
    let text = std::fs::read_to_string(&merged).unwrap_or_default();
    let markers_left = text.lines().any(|l| l.starts_with("<<<<<<<") || l.starts_with(">>>>>>>"));
    Ok(MergeResult { markers_left })
}

#[cfg(test)]
mod tests {
    use super::{editor_command, words};

    #[test]
    fn editors_open_at_a_line() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a b.rs");
        std::fs::write(&file, "x").unwrap();
        let args = |custom: &str, path: &std::path::Path| -> Vec<String> {
            let c = editor_command("custom", custom, path, Some(12)).unwrap();
            std::iter::once(c.get_program()).chain(c.get_args()).map(|a| a.to_string_lossy().into_owned()).collect()
        };
        let f = file.to_string_lossy().into_owned();
        assert_eq!(args("ed --at $LINE $FILE", &file), ["ed", "--at", "12", f.as_str()]);
        assert_eq!(args("ed", &file), ["ed", f.as_str()]);
        assert!(editor_command("custom", " ", &file, None).is_err());
        assert!(editor_command("nope", "", &file, None).is_err());
    }

    #[test]
    fn splits_command_lines() {
        assert_eq!(words(r#"code --wait "a b" $LOCAL"#), vec!["code", "--wait", "a b", "$LOCAL"]);
        assert_eq!(words("  x  "), vec!["x"]);
        assert_eq!(words(r#"'' y"#), vec!["", "y"]);
    }
}
