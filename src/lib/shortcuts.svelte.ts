// Keyboard shortcuts: one registry of commands with default key bindings,
// user overrides from settings, and a single keydown dispatcher.

import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as pickFolder } from "@tauri-apps/plugin-dialog";
import { api } from "./api";
import { IS_MAC, IS_WINDOWS, keyParts, keysFrom } from "./platform";
import * as act from "./actions";
import { finding } from "./find.svelte";
import { library } from "./library.svelte";
import { nav } from "./nav.svelte";
import { app, ZOOM_LEVELS, type View } from "./state.svelte";
import { tidy } from "./tidy.svelte";
import { dialog, menu, toasts } from "./ui.svelte";

export type Group = "General" | "Zoom and text" | "Tabs" | "Views" | "Repository" | "Working copy" | "Remote" | "Branches & history" | "Git-flow";

export interface Command {
  id: string;
  label: string;
  group: Group;
  keys: string[];
  /** Needs an open repository. */
  repo?: boolean;
  /** Also fires while typing in a text field. */
  inInputs?: boolean;
  run: () => void;
}

function view(v: View) {
  // A file's history covers the views: going to one closes it.
  app.fileHistoryPath = null;
  app.view = v;
  if (v === "history" && !app.log.length) app.loadLog();
}

/** A command about the branch you're on, when you are on one. */
const onBranch = (f: (branch: string) => unknown) => () => {
  if (app.headBranch) f(app.headBranch);
  else toasts.push("info", "You're not on a branch. Check one out first.");
};
/** One that needs another branch as well: Quick Actions asks which. */
const withBranch = (what: string) => onBranch(() => (app.quick = `${what} `));

export const COMMANDS: Command[] = [
  // General
  { id: "quick", label: "Quick actions: search commands, branches, commits, files…", group: "General", keys: ["Ctrl+Shift+P", "Ctrl+K"], inInputs: true, run: () => (app.quick = !app.quick) },
  { id: "prefs", label: "Open preferences", group: "General", keys: ["Ctrl+,"], inInputs: true, run: () => (app.prefs = "general") },
  { id: "shortcuts", label: "Show keyboard shortcuts", group: "General", keys: ["Ctrl+/", "F1"], inInputs: true, run: () => (app.prefs = "keyboard") },
  { id: "repos", label: "Show all repositories", group: "General", keys: ["Ctrl+T"], inInputs: true, run: () => app.switchTo(-1) },
  { id: "open", label: "Open a repository…", group: "General", keys: ["Ctrl+O"], run: async () => {
    const d = await pickFolder({ directory: true, title: "Open a repository" });
    if (typeof d === "string") app.open(d);
  } },
  { id: "sidebar", label: "Show or hide the sidebar", group: "General", keys: ["Ctrl+\\"], repo: true, run: () => (app.layout.sidebarHidden = !app.layout.sidebarHidden) },
  { id: "refresh", label: "Refresh", group: "General", keys: ["Ctrl+R", "F5"], repo: true, inInputs: true, run: () => app.refresh(true) },
  { id: "undo", label: "Undo the last operation", group: "General", keys: ["Ctrl+Z"], repo: true, run: () => app.undo() },
  { id: "redo", label: "Redo what was undone", group: "General", keys: ["Ctrl+Shift+Z", "Ctrl+Y"], repo: true, run: () => app.redo() },
  { id: "fullscreen", label: "Full screen", group: "General", keys: ["F11"], inInputs: true, run: async () => {
    const w = getCurrentWindow();
    await w.setFullscreen(!(await w.isFullscreen()));
  } },
  { id: "updates", label: "Check for updates", group: "General", keys: [], inInputs: true, run: () => {
    app.prefs = "updates";
    import("./updates.svelte").then((u) => u.updates.check(true));
  } },
  { id: "quit", label: "Quit Arbor", group: "General", keys: ["Ctrl+Q"], inInputs: true, run: () => app.quit() },

  // Zoom: the whole interface, in a browser's steps. Text sizes are set in
  // Preferences (and code's with Ctrl+Alt+= / Ctrl+Alt+-).
  { id: "ui.bigger", label: "Zoom in", group: "Zoom and text", keys: ["Ctrl+=", "Ctrl+Shift+="], inInputs: true, run: () => zoomBy(1) },
  { id: "ui.smaller", label: "Zoom out", group: "Zoom and text", keys: ["Ctrl+-"], inInputs: true, run: () => zoomBy(-1) },
  { id: "ui.reset", label: "Actual size", group: "Zoom and text", keys: ["Ctrl+0"], inInputs: true, run: () => {
    app.setZoom(100);
    showZoom();
  } },
  { id: "code.bigger", label: "Larger code text", group: "Zoom and text", keys: ["Ctrl+Alt+="], inInputs: true, run: () => app.setCodeSize(app.settings.codeSize + 1) },
  { id: "code.smaller", label: "Smaller code text", group: "Zoom and text", keys: ["Ctrl+Alt+-"], inInputs: true, run: () => app.setCodeSize(app.settings.codeSize - 1) },

  // Tabs
  { id: "tab.close", label: "Close tab", group: "Tabs", keys: ["Ctrl+W"], inInputs: true, run: () => app.active >= 0 && app.closeTab(app.active) },
  { id: "tab.next", label: "Next tab", group: "Tabs", keys: ["Ctrl+Tab", "Ctrl+PageDown"], inInputs: true, run: () => app.cycleTab(1) },
  { id: "tab.prev", label: "Previous tab", group: "Tabs", keys: ["Ctrl+Shift+Tab", "Ctrl+PageUp"], inInputs: true, run: () => app.cycleTab(-1) },
  { id: "tab.reopen", label: "Reopen closed tab", group: "Tabs", keys: ["Ctrl+Shift+T"], inInputs: true, run: () => app.reopenClosedTab() },
  { id: "tab.left", label: "Move tab left", group: "Tabs", keys: ["Ctrl+Shift+PageUp"], inInputs: true, run: () => app.shiftTab(-1) },
  { id: "tab.right", label: "Move tab right", group: "Tabs", keys: ["Ctrl+Shift+PageDown"], inInputs: true, run: () => app.shiftTab(1) },

  // Views
  { id: "nav.back", label: "Back to where you were", group: "Views", keys: ["Alt+Left", "Ctrl+["], repo: true, run: () => nav.back() },
  { id: "nav.forward", label: "Forward", group: "Views", keys: ["Alt+Right", "Ctrl+]"], repo: true, run: () => nav.forward() },
  { id: "view.changes", label: "Show changes", group: "Views", keys: ["Ctrl+1"], repo: true, inInputs: true, run: () => view("changes") },
  { id: "view.history", label: "Show history", group: "Views", keys: ["Ctrl+2"], repo: true, inInputs: true, run: () => view("history") },
  { id: "view.stashes", label: "Show stashes", group: "Views", keys: ["Ctrl+3"], repo: true, inInputs: true, run: () => view("stashes") },
  { id: "view.review", label: "Show Branches Review", group: "Views", keys: ["Ctrl+4"], repo: true, inInputs: true, run: () => view("review") },
  { id: "view.reflog", label: "Show the reflog (recover lost commits)", group: "Views", keys: ["Ctrl+5"], repo: true, inInputs: true, run: () => view("reflog") },
  { id: "find", label: "Find in the diff or file shown", group: "Views", keys: ["Ctrl+Alt+F"], repo: true, inInputs: true, run: () => {
    if (!finding.any()) toasts.push("info", "Open a file or its changes first.");
  } },
  { id: "find.next", label: "Next match", group: "Views", keys: ["F3"], repo: true, inInputs: true, run: () => finding.step(1) },
  { id: "find.prev", label: "Previous match", group: "Views", keys: ["Shift+F3"], repo: true, inInputs: true, run: () => finding.step(-1) },
  { id: "diff.split", label: "Side-by-side diffs in history", group: "Views", keys: ["Ctrl+Shift+D"], repo: true, run: () => {
    app.settings.splitDiff = !app.settings.splitDiff;
    app.saveSettings();
  } },

  // Repository
  { id: "repo.clone", label: "Clone a repository…", group: "Repository", keys: ["Ctrl+Shift+O"], run: async () => {
    const p = await library.clone();
    if (p) app.open(p);
  } },
  { id: "repo.editor", label: "Open in your editor", group: "Repository", keys: ["Ctrl+Alt+E"], repo: true, run: () => act.openInEditor() },
  { id: "repo.files", label: "Show in file manager", group: "Repository", keys: ["Ctrl+Shift+E"], repo: true, run: () => act.openOutside(app.path) },
  { id: "patch.apply", label: "Apply a patch file…", group: "Repository", keys: [], repo: true, run: () => act.applyPatch() },
  { id: "undo.history", label: "Undo history…", group: "Repository", keys: [], repo: true, run: () => {
    const b = document.querySelector<HTMLElement>("[data-undo]");
    const r = b?.getBoundingClientRect();
    act.undoMenu(new MouseEvent("contextmenu", { clientX: r ? r.left : 200, clientY: r ? r.bottom + 4 : 80 }));
  } },
  { id: "repo.settings", label: "Repository settings…", group: "Repository", keys: [], repo: true, run: () => (app.repoSettings = true) },
  { id: "worktree.new", label: "New worktree…", group: "Repository", keys: [], repo: true, run: () => act.addWorktree() },
  { id: "submodules.update", label: "Update submodules", group: "Repository", keys: [], repo: true, run: () => act.updateSubmodules([], "submodules") },
  { id: "patch.save", label: "Save uncommitted changes as a patch…", group: "Repository", keys: [], repo: true, run: () => act.saveChangesPatch() },
  { id: "repo.terminal", label: "Open terminal here", group: "Repository", keys: ["Ctrl+Shift+`"], repo: true, run: () => act.openTerminal(app.path) },

  // Working copy
  { id: "commit", label: "Commit", group: "Working copy", keys: ["Ctrl+Enter"], repo: true, inInputs: true, run: () => {
    view("changes");
    app.commitRequest = Date.now();
  } },
  { id: "commit.push", label: "Commit and push", group: "Working copy", keys: ["Ctrl+Shift+Enter"], repo: true, inInputs: true, run: () => {
    view("changes");
    app.commitPushRequest = Date.now();
  } },
  { id: "commit.focus", label: "Write commit message", group: "Working copy", keys: ["Ctrl+M"], repo: true, inInputs: true, run: () => {
    view("changes");
    app.focusComposer = Date.now();
  } },
  { id: "commit.write", label: "Write the commit message with AI", group: "Working copy", keys: [], repo: true, inInputs: true, run: () => {
    if (!app.settings.agent) return void (app.prefs = "commits");
    view("changes");
    app.writeRequest = Date.now();
  } },
  { id: "commit.amend", label: "Amend the last commit", group: "Working copy", keys: [], repo: true, inInputs: true, run: () => {
    view("changes");
    app.amendRequest = Date.now();
  } },
  { id: "stage.all", label: "Stage all changes", group: "Working copy", keys: ["Ctrl+Shift+A"], repo: true, run: () => act.stageAll() },
  { id: "unstage.all", label: "Unstage all changes", group: "Working copy", keys: ["Ctrl+Shift+U"], repo: true, run: () => app.act("Unstaging", () => api.unstageAll(app.path)) },
  { id: "stash", label: "Stash changes…", group: "Working copy", keys: ["Ctrl+Shift+S"], repo: true, run: () => act.stashChanges() },
  { id: "stash.snapshot", label: "Save a snapshot of your changes…", group: "Working copy", keys: [], repo: true, run: () => act.snapshot() },
  { id: "stash.pop", label: "Apply and remove latest stash", group: "Working copy", keys: ["Ctrl+Alt+S"], repo: true, run: () => {
    if (app.stashes.length) act.applyStash(app.stashes[0].oid, true);
  } },

  // Remote
  { id: "fetch", label: "Fetch (all repositories when on the list)", group: "Remote", keys: ["Ctrl+Shift+F"], run: () => (app.repo ? act.fetchAll() : library.fetchAll()) },
  { id: "pull", label: "Pull", group: "Remote", keys: ["Ctrl+Shift+Down"], repo: true, run: () => act.pull() },
  { id: "pullFrom", label: "Pull from another branch…", group: "Remote", keys: ["Ctrl+Shift+L"], repo: true, run: () => (app.pullDialog = { from: "" }) },
  { id: "push", label: "Push", group: "Remote", keys: ["Ctrl+Shift+Up"], repo: true, run: () => act.push() },
  { id: "pushTo", label: "Push to another branch…", group: "Remote", keys: [], repo: true, run: onBranch(act.pushElsewhere) },
  { id: "sync", label: "Sync (pull, then push)", group: "Remote", keys: ["Ctrl+Shift+Y"], repo: true, run: () => act.sync() },
  { id: "request.new", label: "Create a pull request…", group: "Remote", keys: [], repo: true, run: onBranch(act.createPullRequest) },
  { id: "request.checkout", label: "Check out a pull request by number…", group: "Remote", keys: [], repo: true, run: () => act.checkoutRequest() },
  { id: "remote.new", label: "Add a remote…", group: "Remote", keys: [], repo: true, run: () => act.addRemote() },
  { id: "branch.track", label: "Choose the remote branch this one tracks…", group: "Remote", keys: [], repo: true, run: onBranch(act.setUpstream) },

  // Branches & history
  { id: "branch.switch", label: "Switch branch…", group: "Branches & history", keys: ["Ctrl+P"], repo: true, inInputs: true, run: () => (app.switcher = true) },
  { id: "branch.new", label: "New branch…", group: "Branches & history", keys: ["Ctrl+B"], repo: true, run: () => act.newBranch() },
  { id: "branch.merge", label: "Merge a branch into this one…", group: "Branches & history", keys: ["Ctrl+Shift+M"], repo: true, run: withBranch("merge") },
  { id: "branch.squash", label: "Squash merge a branch into this one…", group: "Branches & history", keys: [], repo: true, run: withBranch("squash") },
  { id: "branch.rebase", label: "Rebase this branch onto another…", group: "Branches & history", keys: [], repo: true, run: withBranch("rebase") },
  { id: "branch.rename", label: "Rename this branch…", group: "Branches & history", keys: [], repo: true, run: onBranch(act.renameBranch) },
  { id: "branch.tidy", label: "Archive merged and stale branches…", group: "Branches & history", keys: [], repo: true, run: () => tidy.choose() },
  { id: "branch.delete", label: "Delete a branch…", group: "Branches & history", keys: [], repo: true, run: () => (app.quick = "delete ") },
  { id: "tag.new", label: "New tag…", group: "Branches & history", keys: [], repo: true, run: () => {
    // On the commit selected in History, or the one you're on.
    const at = (app.view === "history" && app.selectedCommit) || app.status?.head;
    if (at) act.newTag(at, at === app.status?.head && app.headBranch ? `the latest commit of ${app.headBranch}` : at.slice(0, 7));
    else toasts.push("info", "There's nothing to tag before the first commit.");
  } },
  { id: "compare", label: "Compare branches…", group: "Branches & history", keys: [], repo: true, run: () => {
    // Start with something to look at: the branch worked on most recently, or this one's upstream.
    const other = (app.refs?.local ?? []).filter((b) => !b.isHead).sort((a, b) => b.time - a.time)[0]?.name ?? app.status?.upstream;
    if (other) return act.compareWith(other);
    app.compare = { base: app.headBranch ?? "HEAD", target: "" };
    app.view = "compare";
  } },
  { id: "browse", label: "Browse files at the current commit", group: "Branches & history", keys: [], repo: true, run: () => act.browseAt(app.status?.head ?? "HEAD", app.headBranch ?? "HEAD") },
  { id: "history.search", label: "Find commits (in Changes: files, on the list: repositories, in a diff you clicked: its text)", group: "Branches & history", keys: ["Ctrl+F"], inInputs: true, run: () => {
    if (!app.repo) {
      app.focusRepoFilter = Date.now();
      return;
    }
    if (finding.here()) return;
    if (app.view === "changes" && !app.fileHistoryPath) {
      app.focusFilter = Date.now();
      return;
    }
    view("history");
    app.focusSearch = Date.now();
  } },
  { id: "commit.copyId", label: "Copy the selected commit's ID", group: "Branches & history", keys: ["Ctrl+Shift+C"], repo: true, run: () => {
    const id = app.view === "history" ? app.selectedCommit : null;
    if (!id) return toasts.push("info", "Select a commit in History first.");
    navigator.clipboard.writeText(id).then(() => toasts.push("info", `Copied ${id.slice(0, 7)}.`));
  } },

  // Git-flow
  { id: "flow.feature", label: "Git-flow: start a feature…", group: "Git-flow", keys: [], repo: true, run: () => act.flowStart("feature") },
  { id: "flow.release", label: "Git-flow: start a release…", group: "Git-flow", keys: [], repo: true, run: () => act.flowStart("release") },
  { id: "flow.hotfix", label: "Git-flow: start a hotfix…", group: "Git-flow", keys: [], repo: true, run: () => act.flowStart("hotfix") },
  { id: "flow.finish", label: "Git-flow: finish this branch…", group: "Git-flow", keys: [], repo: true, run: onBranch(act.flowFinish) },
];

/** Zoom with the keyboard, saying how far, as a browser does. */
function zoomBy(step: number) {
  app.zoomBy(step);
  showZoom();
}

function showZoom() {
  const z = app.settings.zoom;
  const edge = z >= ZOOM_LEVELS.at(-1)! ? " (the largest)" : z <= ZOOM_LEVELS[0] ? " (the smallest)" : "";
  const reset = z === 100 ? undefined : { label: "Reset", run: () => { app.setZoom(100); showZoom(); } };
  toasts.push("info", `Zoom ${z}%${edge}`, reset, 2000, "zoom");
}

export const GROUPS: Group[] = ["General", "Zoom and text", "Tabs", "Views", "Repository", "Working copy", "Remote", "Branches & history", "Git-flow"];

/** Shortcuts that can't be rebound, listed for reference. */
export const FIXED: { label: string; keys: string }[] = [
  { label: "Go to tab 1–8, or the last tab", keys: "Alt+1 … Alt+9" },
  { label: "Move through files or commits", keys: "Up / Down" },
  { label: "Stage or unstage the focused file", keys: "Space" },
  { label: "Close a dialog or menu", keys: "Escape" },
];

export function bindings(id: string): string[] {
  const custom = app.settings.shortcuts[id];
  return custom ?? COMMANDS.find((c) => c.id === id)?.keys ?? [];
}

// Tooltips and menus name the shortcuts Arbor comes with; they show yours.
keysFrom((combo) => {
  const c = COMMANDS.find((c) => app.settings.shortcuts[c.id] && c.keys.includes(combo));
  return c ? bindings(c.id)[0] ?? null : combo;
});

const CODE_KEYS: Record<string, string> = {
  Equal: "=", Minus: "-", Comma: ",", Period: ".", Slash: "/", Backslash: "\\", BracketLeft: "[", BracketRight: "]",
  Semicolon: ";", Quote: "'", Backquote: "`", Space: "Space", Enter: "Enter", NumpadEnter: "Enter", Tab: "Tab",
  Escape: "Escape", Backspace: "Backspace", Delete: "Delete", ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left",
  ArrowRight: "Right", PageUp: "PageUp", PageDown: "PageDown", Home: "Home", End: "End", Insert: "Insert",
  NumpadAdd: "=", NumpadSubtract: "-",
};

/** Normalise a key event into "Ctrl+Alt+Shift+Key", using physical keys for letters and digits. */
export function comboFromEvent(e: KeyboardEvent): string | null {
  if (["Control", "Shift", "Alt", "Meta", "AltGraph", "CapsLock"].includes(e.key)) return null;
  let key: string | undefined;
  if (/^Key[A-Z]$/.test(e.code)) key = e.code.slice(3);
  else if (/^Digit\d$/.test(e.code)) key = e.code.slice(5);
  else if (/^Numpad\d$/.test(e.code)) key = e.code.slice(6);
  else if (/^F\d{1,2}$/.test(e.key)) key = e.key;
  else key = CODE_KEYS[e.code] ?? (e.key === "ISO_Left_Tab" ? "Tab" : e.key.length === 1 ? e.key.toUpperCase() : e.key);
  if (!key) return null;
  const parts = [];
  if (e.ctrlKey || e.metaKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  parts.push(key);
  return parts.join("+");
}

const PRETTY: Record<string, string> = { Up: "↑", Down: "↓", Left: "←", Right: "→", Enter: "Enter", Backspace: "⌫" };
export function prettyKeys(combo: string): string[] {
  return keyParts(combo).map((k) => PRETTY[k] ?? k);
}

/** The command bound to `combo`, other than `except`. */
export function commandFor(combo: string, except?: string): Command | undefined {
  return COMMANDS.find((c) => c.id !== except && bindings(c.id).includes(combo));
}

export function setBinding(id: string, keys: string[]) {
  const def = COMMANDS.find((c) => c.id === id)?.keys ?? [];
  const next = { ...app.settings.shortcuts };
  if (keys.length === def.length && keys.every((k, i) => k === def[i])) delete next[id];
  else next[id] = keys;
  app.settings.shortcuts = next;
  app.saveSettings();
}

export function resetBindings() {
  app.settings.shortcuts = {};
  app.saveSettings();
}

/** Set while the Preferences window is recording a new binding. */
export const recording = $state({ active: false });

export function handleKey(e: KeyboardEvent) {
  if (recording.active || e.defaultPrevented) return;
  const combo = comboFromEvent(e);
  if (!combo) return;
  // Quit works from anywhere, even with a dialog or menu open.
  if (bindings("quit").includes(combo)) {
    e.preventDefault();
    app.quit();
    return;
  }
  const target = e.target as HTMLElement;
  // WebKitGTK leaves undoing what's typed in a text field to the app.
  if (!IS_MAC && !IS_WINDOWS && /^Ctrl\+(Shift\+)?Z$|^Ctrl\+Y$/.test(combo) && target.closest?.("input, textarea")) {
    e.preventDefault();
    document.execCommand(combo === "Ctrl+Z" ? "undo" : "redo");
    return;
  }
  if (dialog.spec || menu.items.length) return;
  const typing = !!target.closest?.("input, textarea, select, [contenteditable]");

  // Alt+1..9 jumps to a tab (fixed).
  const m = /^Alt\+(\d)$/.exec(combo);
  if (m && m[1] !== "0") {
    e.preventDefault();
    const n = Number(m[1]);
    if (app.tabs.length) app.switchTo(n === 9 ? app.tabs.length - 1 : Math.min(n - 1, app.tabs.length - 1));
    return;
  }

  const cmd = commandFor(combo);
  if (!cmd) return;
  if (typing && !cmd.inInputs) return;
  if (cmd.repo && !app.repo) return;
  // While a modal (preferences, switcher) is open, only its own keys apply.
  if ((app.prefs || app.switcher || app.quick || app.repoSettings || app.pullDialog) && !["prefs", "shortcuts", "fullscreen", "quick"].includes(cmd.id)) return;
  e.preventDefault();
  cmd.run();
}
