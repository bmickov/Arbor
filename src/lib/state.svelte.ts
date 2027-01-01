// Application state and the operations the UI triggers. Components read
// `app.*` and call the methods here; every mutating call goes through
// `app.run`, which handles busy state, errors, auth prompts and refreshes.

import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { currentMonitor, getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { saveWindowState, StateFlags } from "@tauri-apps/plugin-window-state";
import { SvelteSet } from "svelte/reactivity";
import {
  api, type BranchNews, type CommitRow, type Creds, type DiffSettings, type Refs, type RepoInfo,
  type LfsInfo, type SigningSettings, type StashEntry, type UndoEntry, type WorkingStatus,
} from "./api";
import { library } from "./library.svelte";
import { newsDetail, newsText } from "./news";
import { IS_MAC, IS_WINDOWS } from "./platform";
import { placeFrom, successor, type Place } from "./place";
import { applyTheme, type ThemeId } from "./themes";
import { dialog, toasts, type Toast } from "./ui.svelte";
import { escapeHtml } from "./worddiff";

export type View = "changes" | "history" | "stashes" | "review" | "reflog" | "compare" | "browse";

/** What a tab was showing. Saved across restarts when session restore is on. */
export interface TabUI {
  view: View;
  scope: string;
  selectedCommit: string | null;
  /** The stash's commit id. */
  selectedStash: string | null;
  selectedFile: { path: string; area: "staged" | "unstaged" | "conflicted" } | null;
  historyQuery: string;
  /** Which commits the History list is scrolled to (null: the top). See place.ts. */
  historyPlace?: Place | null;
  /** The same, as older versions saved it. */
  historyAnchor?: { oid: string; offset: number } | null;
  logLimit: number;
  fileHistoryPath: string | null;
  fileHistoryTab?: "history" | "blame";
  /** The two branches being compared (Compare view). */
  compare?: { base: string; target: string } | null;
  /** The commit, branch or tag whose files are shown (Browse view). */
  browse?: { rev: string; label: string } | null;
  /** History filters (empty strings are off). */
  historyFilter?: HistoryFilter | null;
}

export interface HistoryFilter {
  author: string;
  /** "" any time, a number of days back, or "custom" (since/until). */
  when: string;
  since: string;
  until: string;
  path: string;
  contains: string;
}
export const NO_FILTER: HistoryFilter = { author: "", when: "", since: "", until: "", path: "", contains: "" };

/** Data loaded for a tab, kept in memory so switching tabs is instant. */
interface TabData {
  repo: RepoInfo;
  status: WorkingStatus | null;
  refs: Refs | null;
  stashes: StashEntry[];
  undoTop: UndoEntry | null;
  redoTop: UndoEntry | null;
  log: CommitRow[];
  logMore: boolean;
  logScope: string;
  scopePlaces: Map<string, { place: Place | null; selected: string | null }>;
  lastSig: string;
  /** What the log and the refs-dependent views were loaded for (see refresh). */
  logSig?: string;
  refsSig?: string;
}

/** Holds a background tab's data. A class instance, so Svelte's deep
 * reactivity leaves it (and thousands of rows inside) unproxied. */
class Loaded {
  constructor(readonly d: TabData) {}
}

type TabState = TabUI & { data?: Loaded };

export interface Tab {
  path: string;
  name: string;
  /** Saved state while the tab is in the background. */
  saved: TabState | null;
}

/** See `App.run`. */
/** What `run` and `act` do: `fn` gets a sign-in once one was asked for, the
 *  repository's path, and whether to skip hooks (after one said no). */
type Work<T> = (creds?: Creds, path?: string, skipHooks?: boolean) => Promise<T>;

interface RunOptions<T> {
  success?: string | ((r: T) => string | null);
  /** Don't show the error: the caller does. */
  quiet?: boolean;
  /** It talks to a server: show a Stop button. */
  stop?: boolean;
  path?: string;
  stay?: boolean;
}

/** Panel sizes and expanded sections, saved with the session. */
export interface Layout {
  sideW: number;
  listW: number;
  sidebarHidden: boolean;
  sections: { branches: boolean; remotes: boolean; tags: boolean; worktrees: boolean; submodules: boolean; pinned: boolean; archived?: boolean; lfs: boolean };
  remotes: Record<string, boolean>;
  /** Branch folders in the sidebar that are open (true) or closed (false), by key. */
  folders: Record<string, boolean>;
  /** Sizes of resizable panels in px, by panel id (missing: default). */
  sizes: Record<string, number>;
}
const DEFAULT_LAYOUT: Layout = {
  sideW: 240, listW: 55, sidebarHidden: false,
  sections: { branches: true, remotes: true, tags: false, worktrees: true, submodules: true, pinned: true, lfs: true }, remotes: {}, folders: {}, sizes: {},
};

interface Session {
  version: 1;
  active: number;
  tabs: { path: string; ui: TabUI | null }[];
  layout: Layout;
}

const SESSION_KEY = "arbor.session";
const TABS_KEY = "arbor.tabs";

const SETTINGS_KEY = "arbor.settings";
export interface Settings {
  context: number;
  /** Diffs show the whole file around the changes, not just `context` lines. */
  fullFile: boolean;
  ignoreWhitespace: boolean;
  /** Mark spaces and tabs in diffs. */
  showBlanks: boolean;
  pullRebase: boolean;
  /** Put uncommitted changes aside before pulling and back afterwards. */
  pullAutostash: boolean;
  splitDiff: boolean;
  theme: ThemeId;
  uiFont: "atkinson" | "system";
  /** Interface text size in px (default 13). */
  uiSize: number;
  /** Zoom of the whole interface, in percent (100: none). */
  zoom: number;
  codeFont: "commit" | "system";
  /** Code and diff text size in px (default 12). */
  codeSize: number;
  /** Changing the interface size changes the code size by the same amount. */
  codeFollowsUi: boolean;
  /** Colour code by language in diffs and the file viewer. */
  syntax: boolean;
  /** Tell me when background fetches find new commits. */
  notify: boolean;
  /** Linux/BSD: keep Arbor's own launcher and icon in the applications menu (for AppImages). */
  desktopEntry: boolean;
  /** Highlight the changed words within changed lines. */
  wordDiff: boolean;
  /** How changed images are compared: side, swipe, onion or difference. */
  imageMode: string;
  /** Show changed files as a folder tree instead of a flat list. */
  fileTree: boolean;
  /** Issue keys in commit messages that become links: a regex and a URL ($0 = the match, $1… = groups). */
  issueLinks: { pattern: string; url: string }[];
  /** External diff and merge tools: "" none, "git" (git's own settings), a preset id, or "custom". */
  /** The code editor files and repositories open in ("": the desktop's default app). */
  editor: string;
  editorCommand: string;
  /** What writes commit messages when asked: a coding agent ("claude"),
   *  "custom" (agentCommand), or "" for nothing. */
  agent: string;
  agentCommand: string;
  agentStyle: string;
  agentInstructions: string;
  diffTool: string;
  mergeTool: string;
  /** Custom commands, with $LOCAL $REMOTE (and $BASE $MERGED for merging). */
  diffCommand: string;
  mergeCommand: string;
  /** Branches pinned to the top of the sidebar, per repository path. */
  pinned: Record<string, string[]>;
  /** Branches put away under Archived, and ones not to put away automatically (you brought them back). */
  archived: Record<string, string[]>;
  spared: Record<string, string[]>;
  /** Mark merged and stale branches in the sidebar, and archive them without asking. */
  markQuiet: boolean;
  autoArchive: boolean;
  /** Days without a commit after which a branch is stale. */
  staleDays: number;
  /** Ask before showing diffs with more changed lines than this; 0 never asks. */
  largeDiffLines: number;
  /** Fetch open repositories in the background every N minutes; 0 is off. */
  autoFetchMinutes: number;
  /** Saved commit message templates (first line is the summary). */
  commitTemplates: { name: string; text: string }[];
  /** Author identities to switch between per repository. */
  profiles: { name: string; email: string }[];
  /** Custom key bindings by command id; missing ids use the defaults. */
  shortcuts: Record<string, string[]>;
  /** Reopen tabs, views, selections, layout and window size on startup. */
  restoreSession: boolean;
  /** Ask GitHub for a new release on startup and once a day. */
  autoUpdate: boolean;
  /** A release not to mention again ("Skip this version"). */
  skipVersion: string;
}
export const DEFAULT_SETTINGS: Settings = {
  context: 3, fullFile: false, ignoreWhitespace: false, showBlanks: false, pullRebase: false, pullAutostash: true, splitDiff: false,
  theme: "system", uiFont: "atkinson", uiSize: 13, zoom: 100, codeFont: "commit", codeSize: 12, shortcuts: {},
  restoreSession: true, codeFollowsUi: true, largeDiffLines: 10000, autoFetchMinutes: 10, syntax: true, wordDiff: true, notify: true, desktopEntry: true, imageMode: "side", fileTree: false, issueLinks: [],
  editor: "", editorCommand: "", agent: "", agentCommand: "", agentStyle: "repo", agentInstructions: "", diffTool: "", mergeTool: "", diffCommand: "", mergeCommand: "", pinned: {},
  archived: {}, spared: {}, markQuiet: true, autoArchive: false, staleDays: 90,
  commitTemplates: [], profiles: [], autoUpdate: true, skipVersion: "",
};
export const UI_SIZES = { min: 10, max: 20, default: 13 };
export const CODE_SIZES = { min: 9, max: 22, default: 12 };

function loadSettings(): Settings {
  try {
    return { ...DEFAULT_SETTINGS, ...JSON.parse(localStorage.getItem(SETTINGS_KEY) || "{}") };
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
}

const UI_FONTS = {
  atkinson: '"Atkinson Hyperlegible Next", system-ui, sans-serif',
  system: 'system-ui, "Ubuntu Sans", Ubuntu, Cantarell, "Noto Sans", sans-serif',
};
const CODE_FONTS = {
  commit: '"Commit Mono", ui-monospace, "DejaVu Sans Mono", monospace',
  system: '"Ubuntu Sans Mono", "Ubuntu Mono", ui-monospace, "DejaVu Sans Mono", monospace',
};

/**
 * Zoom levels, in percent: a browser's. Zoom scales the whole interface
 * (spacing, icons, rows and text together); the text sizes are separate
 * settings, as in a browser or VS Code, and zooming leaves them alone.
 */
export const ZOOM_LEVELS = [67, 75, 80, 90, 100, 110, 125, 150, 175, 200];

let zoomed = 1;

/** The smallest window the layout is made for, at the default size. */
const MIN_W = 900, MIN_H = 560;

/**
 * Zoomed in, the same window holds a smaller page: at the largest size a
 * 900-pixel window would leave the layout under 600 pixels, where names and
 * tabs get squeezed. So the window's smallest size grows with the zoom (and
 * the window with it, if it's smaller), as far as the screen allows.
 */
async function keepRoomForLayout(zoom: number) {
  try {
    const win = getCurrentWindow();
    const screen = await currentMonitor();
    const fit = screen ? screen.workArea.size.toLogical(screen.scaleFactor) : { width: Infinity, height: Infinity };
    await win.setMinSize(new LogicalSize(Math.min(MIN_W * Math.max(1, zoom), fit.width), Math.min(MIN_H * Math.max(1, zoom), fit.height)));
  } catch (e) {
    console.warn(`Couldn't set the window's smallest size: ${e}`);
  }
}

/**
 * One pixel of the screen, in CSS pixels, for shapes that must be a whole
 * number of them (.pip in styles.css). Zooming changes it, and so does moving
 * to another screen; both resize the page.
 */
function measurePixel() {
  document.documentElement.style.setProperty("--px", `${1 / devicePixelRatio}px`);
}
measurePixel();
window.addEventListener("resize", measurePixel);

/** Apply theme, fonts and sizes to the document. */
export function applyAppearance(s: Settings) {
  applyTheme(s.theme);
  const root = document.documentElement.style;
  const zoom = (s.zoom || 100) / 100;
  root.setProperty("--fs", `${s.uiSize / UI_SIZES.default}px`);
  root.setProperty("--cs", `${s.codeSize / CODE_SIZES.default}px`);
  if (zoom !== zoomed) {
    zoomed = zoom;
    getCurrentWebview().setZoom(zoom).catch((e) => console.warn(`Couldn't zoom: ${e}`));
    keepRoomForLayout(zoom);
  }
  root.setProperty("--font-ui", UI_FONTS[s.uiFont] ?? UI_FONTS.atkinson);
  root.setProperty("--font-mono", CODE_FONTS[s.codeFont] ?? CODE_FONTS.commit);
}

class App {
  // Replaced whole, never changed in place: no deep proxies needed.
  repo = $state.raw<RepoInfo | null>(null);
  status = $state.raw<WorkingStatus | null>(null);
  refs = $state.raw<Refs | null>(null);
  stashes = $state.raw<StashEntry[]>([]);
  undoTop = $state<UndoEntry | null>(null);
  redoTop = $state<UndoEntry | null>(null);

  view = $state<View>("changes");
  scope = $state("all");
  log = $state.raw<CommitRow[]>([]);
  logMore = $state(false);
  logLimit = $state(2000);
  logLoading = $state(false);
  selectedCommit = $state<string | null>(null);
  /** When Arbor last moved the selection by itself (ms): not a place you went to. */
  selfMoved = 0;
  selectedStash = $state<string | null>(null);
  /** Path selected in the working copy, and which list it is in. */
  selectedFile = $state<{ path: string; area: "staged" | "unstaged" | "conflicted" } | null>(null);
  /** File whose history/blame panel is open. */
  get fileHistoryPath(): string | null {
    return this.historyFile;
  }
  set fileHistoryPath(path: string | null) {
    this.historyFile = path;
    // The next file opens on its history, whatever this one was left on.
    if (path === null) this.fileHistoryTab = "history";
  }
  private historyFile = $state<string | null>(null);
  /** Which side of it is showing: the file's versions, or blame. */
  fileHistoryTab = $state<"history" | "blame">("history");
  /** The commit File history should start on (it was opened from that commit). */
  fileHistoryAt: string | null = null;
  /** The filter Branches Review should open with (set just before showing it). */
  reviewFilter: "gone" | null = null;
  /** Per repository, the branches already known to have lost their remote branch. */
  private goneSeen = new Map<string, Set<string>>();
  compare = $state<{ base: string; target: string } | null>(null);
  browse = $state<{ rev: string; label: string } | null>(null);
  historyQuery = $state("");
  historyFilter = $state<HistoryFilter>({ ...NO_FILTER });
  /** Where the History list is scrolled: always up to date, so a tab left
   *  mid-scroll comes back where it was. Not reactive, as it changes on every
   *  frame of a scroll; `historyMoved` ticks once a scroll pauses, to save it. */
  historyPlace: Place | null = null;
  historyMoved = $state(0);
  /** What `log` was loaded for: another branch's history starts afresh. */
  logScope = $state("all");
  /** HEAD and the refs as of the last history load (see refresh). */
  private logSig = "";
  /** Goes up when HEAD, a branch or a tag moves (not when files change):
   * for views built from commits, which needn't reload as you edit. */
  refsVersion = $state(0);
  private refsSig = "";
  /** A commit the History list should scroll into view (it's selected too). */
  revealOid = $state<string | null>(null);
  layout = $state<Layout>(structuredClone(DEFAULT_LAYOUT));
  /** A resizable panel's size, or its default. */
  size(id: string, def: number): number {
    return this.layout.sizes[id] ?? def;
  }

  /** Preferences window: closed, or open at a section. */
  prefs = $state<null | "general" | "appearance" | "diffs" | "commits" | "keyboard" | "updates">(null);
  /** The Pull dialog, open with what to pull from first (a remote branch), or "" for the upstream. */
  pullDialog = $state<{ from: string; rebase?: boolean } | null>(null);
  /** Branch switcher (Ctrl+P) visibility. */
  switcher = $state(false);
  /** A commit message for the composer to pick up (from an applied email patch). */
  prefillMessage = $state<{ subject: string; body: string; at: number } | null>(null);
  /** Quick Actions (Ctrl+Shift+P) are showing, or what's typed there to begin with ("merge "). */
  quick = $state<boolean | string>(false);
  /** Times (ms) of requests from shortcuts, picked up by the views even if
   *  they mount just after: commit, focus the commit summary, focus search. */
  commitRequest = $state(0);
  /** Commit, then push (Ctrl+Shift+Enter). */
  commitPushRequest = $state(0);
  /** The command to have the message written was given. */
  writeRequest = $state(0);
  /** … to change the last commit. */
  amendRequest = $state(0);
  focusComposer = $state(0);
  focusSearch = $state(0);
  /** Filter the files in Changes. */
  focusFilter = $state(0);
  /** Set to focus the repository list's filter box. */
  focusRepoFilter = $state(0);
  /** When each repository was last fetched (ms), by path. */
  lastFetched = $state<Record<string, number>>({});
  /** The Repository settings dialog is open. */
  repoSettings = $state(false);
  /** Git LFS in the active repository. */
  lfs = $state<LfsInfo | null>(null);
  async loadLfs() {
    const p = this.path;
    if (!p) return void (this.lfs = null);
    try {
      const l = await api.lfsInfo(p);
      if (this.path === p) this.lfs = l;
    } catch {
      this.lfs = null;
    }
  }
  /** Commit signing as configured for the active repository. */
  signing = $state<SigningSettings | null>(null);
  async loadSigning() {
    const p = this.path;
    if (!p) return void (this.signing = null);
    try {
      const s = await api.signingSettings(p);
      if (this.path === p) this.signing = s;
    } catch {
      this.signing = null;
    }
  }
  /** Repositories whose background fetch failed (e.g. needs a password); skipped until restart. */
  private autoFetchOff = new Set<string>();
  private autoFetching = false;
  /** Recently closed tabs, newest last, for "Reopen closed tab". */
  closedTabs: { path: string; name: string; ui: TabUI | null }[] = [];

  /** What each repository is busy with, by path. One operation at a time
   *  per repository, but several repositories can fetch, pull or push at
   *  once: start one, switch tabs, start another. */
  busyIn = $state<Record<string, string>>({});
  progressIn = $state<Record<string, string>>({});
  /** The open repository's running operation, if any. */
  get busy(): string | null {
    return this.busyIn[this.path] ?? null;
  }
  get progress(): string {
    return this.progressIn[this.path] ?? "";
  }
  /** Operations the Stop button can end: talking to a server, which can take long. */
  private stoppableIn = $state<Record<string, boolean>>({});
  get stoppable(): boolean {
    return !IS_WINDOWS && !!this.stoppableIn[this.path];
  }
  private setBusy(path: string, label: string | null, stop = false) {
    const b = { ...this.busyIn };
    const p = { ...this.progressIn };
    if (label) b[path] = label;
    else delete b[path];
    delete p[path];
    this.busyIn = b;
    this.progressIn = p;
    this.stoppableIn[path] = !!label && stop;
  }
  private setProgress(path: string, text: string) {
    if (this.busyIn[path] && this.progressIn[path] !== text) this.progressIn = { ...this.progressIn, [path]: text };
  }
  /** Bumped after each refresh so open diffs reload. */
  version = $state(0);
  settings = $state<Settings>(loadSettings());

  /** Open repositories; `active` is -1 when the repository manager is showing. */
  tabs = $state<Tab[]>([]);
  active = $state(-1);

  /** Refreshes running now, by repository, and the one to follow each. */
  private refreshes = new Map<string, { done: Promise<void>; again: Promise<void> | null; log: boolean; withLog: boolean }>();
  private lastSig = "";
  /** How long the last refresh took (ms) and when it finished: background
   *  refreshes space themselves out on repositories where they're slow. */
  refreshCost = 0;
  refreshedAt = 0;
  /** What the last look (glance) saw, and at what. */
  private glanced = { at: "", saw: "" };
  private glancing = false;
  /** The last background refresh error shown, so a lasting problem (a
   *  deleted folder…) is reported once, not every few seconds. */
  refreshError = $state("");
  /** Set when the window regains focus: file contents may differ even if status doesn't. */
  workdirMayHaveChanged = false;
  /** Repositories with something running that you asked for and that may move
   *  HEAD (a commit, a checkout, a merge): the history then shows where it went. */
  private headOps = new Set<string>();
  /** Counts history loads, so one that was overtaken is dropped. */
  private logSeq = 0;
  /** Where the history of "all" and "head" was when another branch's was shown. */
  private scopePlaces = new Map<string, { place: Place | null; selected: string | null }>();

  constructor() {
    listen<{ repo: string; text: string }>("git-progress", (e) => this.setProgress(e.payload.repo, e.payload.text)).catch(() => {});
  }

  get diffSettings(): DiffSettings {
    // The whole file is as many lines of context as any file could have.
    const context = this.settings.fullFile ? 1_000_000 : this.settings.context;
    return { context, ignoreWhitespace: this.settings.ignoreWhitespace, maxLines: this.settings.largeDiffLines };
  }

  /** Large diffs the user chose to show this session ("repo|commit or area|path"). */
  largeDiffs = new SvelteSet<string>();

  /** Diff settings for one file: no line cap once its large diff was shown. */
  diffSettingsFor(key: string): DiffSettings {
    const s = this.diffSettings;
    return this.largeDiffs.has(key) ? { ...s, maxLines: 0 } : s;
  }

  saveSettings() {
    try {
      localStorage.setItem(SETTINGS_KEY, JSON.stringify(this.settings));
    } catch {}
    applyAppearance(this.settings);
    // No reload needed: diffs re-fetch on their own when a setting they use
    // (context, whitespace, large-diff limit) changes, and text-size changes
    // are pure CSS — reloading would refetch big diffs on every Ctrl+=.
  }

  /** One zoom level in (1) or out (-1), as Ctrl+= and Ctrl+- do in a browser. */
  zoomBy(step: number) {
    const now = this.settings.zoom || 100;
    const next = step > 0 ? ZOOM_LEVELS.find((z) => z > now) : [...ZOOM_LEVELS].reverse().find((z) => z < now);
    this.setZoom(next ?? now);
  }

  setZoom(percent: number) {
    this.settings.zoom = Math.min(ZOOM_LEVELS.at(-1)!, Math.max(ZOOM_LEVELS[0], Math.round(percent)));
    this.saveSettings();
  }

  setUiSize(n: number) {
    const before = this.settings.uiSize;
    this.settings.uiSize = Math.min(UI_SIZES.max, Math.max(UI_SIZES.min, Math.round(n)));
    // Code keeps its offset from the interface size (12 vs 13 by default),
    // so it grows and shrinks with the interface text.
    if (this.settings.codeFollowsUi) {
      const d = this.settings.uiSize - before;
      this.settings.codeSize = Math.min(CODE_SIZES.max, Math.max(CODE_SIZES.min, this.settings.codeSize + d));
    }
    this.saveSettings();
  }

  setCodeSize(n: number) {
    this.settings.codeSize = Math.min(CODE_SIZES.max, Math.max(CODE_SIZES.min, Math.round(n)));
    this.saveSettings();
  }

  get path(): string {
    return this.repo?.path ?? "";
  }

  /** Open several repositories in tabs, in order, and show the first. */
  async openAll(paths: string[]) {
    for (const [i, p] of paths.entries()) await this.open(p, { background: i > 0, after: paths[i - 1] });
  }

  /** Open a repository in a tab (switching to it if it's already open).
   *  `after`: next to this one's tab, rather than the current one. */
  async open(path: string, opts: { background?: boolean; ui?: TabUI | null; after?: string } = {}) {
    let info: RepoInfo;
    try {
      info = await api.openRepo(path);
    } catch (e) {
      toasts.push("error", String(e));
      return;
    }
    library.noteOpened(info.path);
    const existing = this.tabs.findIndex((t) => t.path === info.path);
    if (existing >= 0) {
      if (!opts.background) this.switchTo(existing);
      return;
    }
    const name = library.repos.find((r) => r.path === info.path)?.name ?? info.name;
    // Open next to the current tab, like a browser.
    const beside = this.tabs.findIndex((t) => t.path === opts.after);
    const at = beside >= 0 ? beside + 1 : this.active >= 0 ? this.active + 1 : this.tabs.length;
    this.tabs.splice(at, 0, { path: info.path, name, saved: opts.ui ? { ...opts.ui } : null });
    if (this.active >= at) this.active++;
    this.persistTabs();
    if (!opts.background) this.switchTo(at, info);
  }

  /** Just the view-and-selection part of a tab's saved state. */
  private pickUI(t: TabState): TabUI {
    const { view, scope, selectedCommit, selectedStash, selectedFile, historyQuery, historyPlace, logLimit, fileHistoryPath, fileHistoryTab, compare, browse, historyFilter } = t;
    return { view, scope, selectedCommit, selectedStash, selectedFile, historyQuery, historyPlace, logLimit, fileHistoryPath, fileHistoryTab, compare, browse, historyFilter };
  }

  private uiSnapshot(): TabUI {
    void this.historyMoved;
    return {
      view: this.view, scope: this.scope, selectedCommit: this.selectedCommit, selectedStash: this.selectedStash,
      selectedFile: this.selectedFile, historyQuery: this.historyQuery, historyPlace: this.historyPlace,
      logLimit: this.logLimit, fileHistoryPath: this.fileHistoryPath, fileHistoryTab: this.fileHistoryTab,
      compare: this.compare ? { ...this.compare } : null, browse: this.browse ? { ...this.browse } : null,
      historyFilter: { ...this.historyFilter },
    };
  }

  private snapshot(): TabState | null {
    if (!this.repo) return null;
    return {
      ...this.uiSnapshot(),
      data: new Loaded({
        repo: this.repo, status: this.status, refs: this.refs, stashes: this.stashes, undoTop: this.undoTop, redoTop: this.redoTop,
        log: this.log, logMore: this.logMore, logScope: this.logScope, scopePlaces: this.scopePlaces, lastSig: this.lastSig, logSig: this.logSig, refsSig: this.refsSig,
      }),
    };
  }

  private restore(t: TabState | null, info: RepoInfo) {
    const d = t?.data?.d;
    this.repo = d?.repo ?? info;
    this.status = d?.status ?? null;
    this.refs = d?.refs ?? null;
    this.stashes = d?.stashes ?? [];
    this.undoTop = d?.undoTop ?? null;
    this.redoTop = d?.redoTop ?? null;
    this.view = t?.view ?? "changes";
    this.scope = t?.scope ?? "all";
    this.log = d?.log ?? [];
    this.logMore = d?.logMore ?? false;
    this.logScope = d?.logScope ?? this.scope;
    // A long history loaded to show an old commit isn't loaded again on the
    // next start (every refresh that touches a branch would reload it all).
    this.logLimit = d ? (t?.logLimit ?? 2000) : Math.min(t?.logLimit ?? 2000, 10000);
    this.selectedCommit = t?.selectedCommit ?? null;
    // Sessions from older versions kept its place in the list.
    this.selectedStash = typeof t?.selectedStash === "string" ? t.selectedStash : null;
    this.selectedFile = t?.selectedFile ?? null;
    this.lastSig = d?.lastSig ?? "";
    // Coming back to a tab: its history is reloaded only if a branch or
    // HEAD moved meanwhile.
    this.logSig = d?.logSig ?? "";
    this.refsSig = d?.refsSig ?? "";
    this.historyQuery = t?.historyQuery ?? "";
    this.historyPlace = t?.historyPlace ?? placeFrom(t?.historyAnchor);
    this.revealOid = null;
    this.fileHistoryPath = t?.fileHistoryPath ?? null;
    this.fileHistoryTab = t?.fileHistoryTab ?? "history";
    this.compare = t?.compare ?? null;
    this.browse = t?.browse ?? null;
    this.historyFilter = { ...NO_FILTER, ...(t?.historyFilter ?? {}) };
    this.scopePlaces = d?.scopePlaces ?? new Map();
    // A view that needs something it no longer has falls back to history.
    if ((this.view === "compare" && !this.compare) || (this.view === "browse" && !this.browse)) this.view = "history";
  }

  /** Make tab `i` active (-1 shows the repository manager). */
  switchTo(i: number, info?: RepoInfo) {
    if (i === this.active && this.repo) return;
    // Dialogs about the repository you're leaving don't carry over: Save in
    // its settings would otherwise write to the next one.
    this.pullDialog = null;
    this.repoSettings = false;
    if (this.active >= 0 && this.tabs[this.active]) this.tabs[this.active].saved = this.snapshot();
    this.active = i;
    this.persistTabs();
    if (i < 0 || !this.tabs[i]) {
      this.repo = null;
      this.status = null;
      this.refs = null;
      document.title = "Repositories — Arbor";
      library.refreshSummaries();
      return;
    }
    this.refreshError = "";
    const tab = this.tabs[i];
    this.restore(tab.saved, info ?? { path: tab.path, name: tab.name });
    tab.saved = null;
    document.title = `${tab.name} — Arbor`;
    this.workdirMayHaveChanged = true;
    this.refresh(!this.log.length);
  }

  closeTab(i: number) {
    const t = this.tabs[i];
    if (!t) return;
    if (this.busyIn[t.path]) {
      toasts.push("info", `Wait for “${this.busyIn[t.path]}” to finish before closing this tab.`);
      return;
    }
    const wasActive = i === this.active;
    // Remember it (with its view and selection) for "Reopen closed tab".
    const ui = wasActive && this.repo ? this.uiSnapshot() : t.saved ? this.pickUI(t.saved) : null;
    this.closedTabs = [...this.closedTabs.filter((c) => c.path !== t.path), { path: t.path, name: t.name, ui }].slice(-10);
    if (wasActive) {
      // Don't save the closing tab's state.
      this.active = -1;
      this.repo = null;
    }
    this.tabs.splice(i, 1);
    if (!wasActive) {
      if (this.active > i) this.active--;
      this.persistTabs();
      return;
    }
    const next = this.tabs.length ? Math.min(i, this.tabs.length - 1) : -1;
    this.switchTo(next);
  }

  /** `mine`: a fetch or pull you asked for worked, so the automatic one can again too. */
  noteFetched(path: string, mine = false) {
    this.lastFetched[path] = Date.now();
    if (mine) this.autoFetchOff.delete(path);
  }

  /** Stop the fetch, pull, push or clone under way (what the Stop button does). */
  async stopTransfer(path = this.path) {
    const stopped = await api.stopTransfer(path).catch(() => false);
    if (!stopped) toasts.push("info", "There's nothing left to stop: it's just finishing.");
  }

  /**
   * Background fetch, run every half minute: fetches each open repository
   * whose last fetch is older than the "fetch automatically" interval. It's
   * silent: no busy state, no sign-in prompts. A repository that needs a
   * sign-in is left alone until Arbor restarts; one that failed for another
   * reason (offline, say) is tried again an interval later.
   */
  async autoFetch() {
    const every = this.settings.autoFetchMinutes * 60_000;
    if (!every || this.autoFetching || !navigator.onLine) return;
    const now = Date.now();
    const paths = [this.path, ...this.tabs.map((t) => t.path)].filter((p, i, a) => p && a.indexOf(p) === i);
    const due = paths.filter((p) => !this.autoFetchOff.has(p) && now - (this.lastFetched[p] ?? 0) >= every);
    if (!due.length) return;
    this.autoFetching = true;
    try {
      for (const p of due) {
        if (this.busyIn[p] || library.working[p]) continue;
        try {
          const news = await api.fetch(p, null, true, undefined, true);
          this.noteFetched(p);
          library.clearFailure(p);
          if (p === this.path) await this.refresh();
          else await library.refreshSummaries([p]);
          if (news.length) this.announce(p, news);
        } catch (e) {
          // Needs a password or a key's passphrase, or has nothing to fetch
          // from: leave it until a fetch you start works (or Arbor
          // restarts). Anything else (offline for a moment, a server
          // hiccup, just woken from sleep): try again next interval.
          const err = String(e);
          if (/^AUTH_REQUIRED|no remotes|SSH key|server's key/.test(err)) this.autoFetchOff.add(p);
          else this.noteFetched(p);
        }
      }
    } finally {
      this.autoFetching = false;
    }
  }

  /** Reopen the most recently closed tab, as it was. */
  async reopenClosedTab() {
    const c = this.closedTabs.pop();
    if (!c) {
      toasts.push("info", "No closed tabs to reopen.");
      return;
    }
    await this.open(c.path, { ui: c.ui });
  }

  /** Move the current tab one place left (-1) or right (1). */
  shiftTab(dir: 1 | -1) {
    const i = this.active;
    const to = i + dir;
    if (i < 0 || to < 0 || to >= this.tabs.length) return;
    this.moveTab(i, dir > 0 ? i + 2 : i - 1);
  }

  /** Save the session and window size, then exit. Asks first if an operation is still running. */
  async quit() {
    const running = Object.entries(this.busyIn);
    if (running.length) {
      const what = running.map(([p, label]) => (running.length > 1 || p !== this.path ? `${library.name(p)}: “${label}”` : `“${label}”`));
      const ok = await dialog.confirm(
        "Quit while Arbor is busy?",
        `${what.join(", ")} ${running.length === 1 ? "hasn't" : "haven't"} finished yet. Quitting now may stop ${running.length === 1 ? "it" : "them"} halfway.`,
        "Quit anyway",
        true,
      );
      if (!ok) return;
    }
    this.saveSession();
    await saveWindowState(StateFlags.ALL).catch(() => {});
    await api.quit();
  }

  moveTab(from: number, to: number) {
    if (from === to || !this.tabs[from]) return;
    const activePath = this.tabs[this.active]?.path;
    const [t] = this.tabs.splice(from, 1);
    this.tabs.splice(to > from ? to - 1 : to, 0, t);
    if (activePath) this.active = this.tabs.findIndex((x) => x.path === activePath);
    this.persistTabs();
  }

  cycleTab(dir: 1 | -1) {
    const n = this.tabs.length;
    if (!n) return;
    // The manager sits before the first tab in the cycle.
    const pos = (this.active + 1 + dir + n + 1) % (n + 1);
    this.switchTo(pos - 1);
  }

  /** Keep a tab's label in sync after renaming it in the library. */
  renameTab(path: string, name: string) {
    const t = this.tabs.find((x) => x.path === path);
    if (t) t.name = name;
    if (this.repo?.path === path) document.title = `${name} — Arbor`;
  }

  /** Everything needed to pick up where the user left off. */
  session(): Session {
    const pick = (t: TabState | null): TabUI | null => (t ? this.pickUI(t) : null);
    return {
      version: 1,
      active: this.active,
      tabs: this.tabs.map((t, i) => ({ path: t.path, ui: i === this.active && this.repo ? this.uiSnapshot() : pick(t.saved) })),
      layout: $state.snapshot(this.layout),
    };
  }

  /** False until startup has restored the last session. Saving before then
   *  would overwrite the saved tabs with the empty startup state, and lose
   *  them when restoring is slow (many repositories, a slow disk). */
  private sessionRestored = false;

  saveSession() {
    if (!this.sessionRestored) return;
    try {
      if (this.settings.restoreSession) localStorage.setItem(SESSION_KEY, JSON.stringify(this.session()));
      else localStorage.removeItem(SESSION_KEY);
    } catch {}
  }

  forgetSession() {
    try {
      for (const k of [SESSION_KEY, TABS_KEY, "arbor.last"]) localStorage.removeItem(k);
    } catch {}
  }

  private persistTabs() {
    this.saveSession();
  }

  private loadSession(): Session | null {
    try {
      const s = JSON.parse(localStorage.getItem(SESSION_KEY) || "null") as Session | null;
      if (s?.version === 1) return s;
      // Older versions saved only the open tabs, or a single repository.
      const tabs = JSON.parse(localStorage.getItem(TABS_KEY) || "null") as { paths: string[]; active: number } | null;
      const last = localStorage.getItem("arbor.last");
      const paths = tabs?.paths?.length ? tabs.paths : last ? [last] : [];
      return { version: 1, active: tabs?.active ?? 0, tabs: paths.map((path) => ({ path, ui: null })), layout: structuredClone(DEFAULT_LAYOUT) };
    } catch {
      return null;
    }
  }

  /**
   * On startup: reopen last session's tabs and layout (when session restore
   * is on), then a folder given on the command line.
   */
  async restoreTabs(extra: string | null) {
    try {
      await this.restoreTabsInner(extra);
    } finally {
      this.sessionRestored = true;
      this.saveSession();
    }
  }

  private async restoreTabsInner(extra: string | null) {
    const session = this.settings.restoreSession ? this.loadSession() : null;
    let active = -1;
    if (!this.settings.restoreSession) this.forgetSession();
    try {
      localStorage.removeItem(TABS_KEY);
      localStorage.removeItem("arbor.last");
    } catch {}
    if (session) {
      this.layout = { ...structuredClone(DEFAULT_LAYOUT), ...session.layout, sections: { ...DEFAULT_LAYOUT.sections, ...session.layout?.sections }, folders: { ...session.layout?.folders }, sizes: { ...session.layout?.sizes } };
      // (A tab whose folder is gone is dropped quietly.)
      const found = await Promise.all(session.tabs.map((t) => api.openRepo(t.path, true).catch(() => null)));
      for (const [i, info] of found.entries()) {
        if (!info || this.tabs.some((x) => x.path === info.path)) continue;
        const name = library.repos.find((r) => r.path === info.path)?.name ?? info.name;
        const ui = session.tabs[i].ui;
        this.tabs.push({ path: info.path, name, saved: ui ? { ...ui } : null });
        // The one you were in, or the one before it when that one is gone.
        if (i <= session.active) active = this.tabs.length - 1;
      }
      if (session.active >= 0 && active < 0 && this.tabs.length) active = 0;
    }
    if (extra) {
      await this.open(extra);
      return;
    }
    this.switchTo(active);
  }

  /**
   * Read the open repository's state again (and, `withLog`, its history).
   * Resolves once what's shown is no older than this call: a refresh that's
   * already running may have looked before your change, so another follows
   * it, shared by everyone who asked meanwhile.
   */
  refresh(withLog = false): Promise<void> {
    const p = this.path;
    if (!p) return Promise.resolve();
    const now = this.refreshes.get(p);
    if (now) {
      now.log ||= withLog;
      return (now.again ??= now.done.then(() => (this.path === p ? this.refresh(now.log) : undefined)));
    }
    const run = { done: Promise.resolve(), again: null as Promise<void> | null, log: false, withLog };
    this.refreshes.set(p, run);
    return (run.done = this.refreshOnce(p, withLog).finally(() => this.refreshes.delete(p)));
  }

  /** What a glance looks at: the repository, and the changed file being shown. */
  private inView(): [string, string | null] {
    return [this.path!, this.view === "changes" ? this.selectedFile?.path ?? null : null];
  }

  /**
   * Between refreshes, a look at the few files that tell of a commit, a
   * checkout or a fetch made elsewhere, and at the file being shown. So what
   * you do in a terminal or save in an editor shows within a second.
   */
  async glance() {
    if (!this.path || this.glancing || this.refreshes.has(this.path)) return;
    const at = this.inView(), key = JSON.stringify(at);
    this.glancing = true;
    try {
      const saw = await api.glance(...at);
      if (this.path !== at[0] || this.refreshes.has(at[0])) return;
      if (this.glanced.at !== key) this.glanced = { at: key, saw };
      // Where refreshing is slow (huge working trees), not one after another.
      else if (this.glanced.saw !== saw && Date.now() - this.refreshedAt > this.refreshCost * 8) await this.refresh();
    } catch {
      // The next refresh says what's wrong.
    } finally {
      this.glancing = false;
    }
  }

  private async refreshOnce(p: string, withLog: boolean) {
    const started = performance.now();
    // A refresh you ask for also picks up signing settings changed elsewhere.
    if (withLog) this.loadSigning();
    try {
      const at = this.inView();
      const saw = await api.glance(...at).catch(() => "");
      const [status, refs, stashes, [undo, redo]] = await Promise.all([
        api.status(p), api.refs(p), api.stashes(p), api.undoTop(p),
      ]);
      if (p !== this.path) return;
      this.glanced = { at: JSON.stringify(at), saw };
      // Skip all UI work when a background refresh finds nothing new.
      const sig = JSON.stringify([status, refs, stashes, undo, redo]);
      const changed = sig !== this.lastSig;
      this.lastSig = sig;
      if (!changed && !withLog && !this.workdirMayHaveChanged) return;
      this.workdirMayHaveChanged = false;
      const before = this.status;
      const headMoved = !!before && !!status.head && before.head !== status.head;
      const followed = !this.selectedCommit || this.selectedCommit === before?.head;
      const onScreen = this.historyShows(before?.head ?? null);
      this.status = status;
      this.refs = refs;
      this.noteGone(p, refs);
      this.stashes = stashes;
      this.undoTop = undo;
      this.redoTop = redo;
      if (this.selectedStash !== null && !stashes.some((s) => s.oid === this.selectedStash)) this.selectedStash = null;
      // The history only changes with HEAD and the refs: editing files (the
      // usual reason for a change here) leaves it alone, so don't reload it.
      const logSig = JSON.stringify([status.head, status.branch, refs]);
      const refsSig = JSON.stringify([logSig, status.state, stashes.length]);
      if (withLog || refsSig !== this.refsSig) {
        this.refsSig = refsSig;
        this.refsVersion++;
      }
      const logStale = withLog || logSig !== this.logSig || (this.view === "history" && !this.log.length);
      if (logStale && (withLog || this.view === "history" || this.log.length > 0)) {
        await this.loadLog();
        if (p !== this.path) return;
        this.logSig = logSig;
      }
      if (headMoved) this.followHead(status, { switched: before.branch !== status.branch, followed, onScreen, asked: this.headOps.has(p) });
      this.version++;
      this.refreshError = "";
    } catch (e) {
      if (p !== this.path) return;
      const msg = String(e);
      if (withLog || msg !== this.refreshError) toasts.push("error", msg);
      this.refreshError = msg;
    } finally {
      this.refreshCost = performance.now() - started;
      this.refreshedAt = Date.now();
    }
  }

  /** Whether the History list has a commit on screen (or would, on opening it). */
  private historyShows(oid: string | null): boolean {
    const seen = this.historyPlace?.oids ?? this.log.slice(0, 30).map((r) => r.oid);
    return !oid || seen.includes(oid);
  }

  /**
   * HEAD moved. Something you did here (a commit, a checkout, a merge) shows
   * where it went. What happens on its own (a commit in a terminal, commits
   * pulled in) only moves the selection along when it was on HEAD: the list
   * stays where you're reading, unless HEAD was on screen already.
   */
  private followHead(status: WorkingStatus, was: { switched: boolean; followed: boolean; onScreen: boolean; asked: boolean }) {
    const head = status.head;
    if (!head || !this.log.some((r) => r.oid === head)) return; // Another branch's history, without it.
    if (was.asked ? was.switched || was.followed : was.followed && was.onScreen) this.reveal(head);
    else if (was.followed) {
      this.selfMoved = Date.now();
      this.selectedCommit = head;
    }
  }

  /** A fetch or pull that finds remote branches deleted (a merged pull request,
   *  say) says so once, with a way to clean up the local branches left behind. */
  private noteGone(path: string, refs: Refs) {
    const gone = new Set(refs.local.filter((b) => b.upstreamGone).map((b) => b.name));
    const seen = this.goneSeen.get(path);
    this.goneSeen.set(path, gone);
    if (!seen) return; // First look at this repository: nothing is news yet.
    const fresh = [...gone].filter((n) => !seen.has(n));
    if (!fresh.length) return;
    toasts.push(
      "info",
      fresh.length === 1 ? `The remote branch for ${fresh[0]} was deleted.` : `The remote branches for ${fresh.length} of your branches were deleted.`,
      { label: "Review", run: () => ((this.reviewFilter = "gone"), (this.view = "review")) },
    );
  }

  /**
   * Show the history of another branch, from its newest commit, or of "all"
   * branches or "head", back where it was when you left it for a branch's.
   */
  async setScope(scope: string) {
    let was: { place: Place | null; selected: string | null } | undefined;
    if (scope !== this.scope) {
      this.scopePlaces.set(this.scope, { place: this.historyPlace, selected: this.selectedCommit });
      if (scope === "all" || scope === "head") was = this.scopePlaces.get(scope);
      this.scope = scope;
      this.logLimit = 2000;
    }
    const path = this.path;
    await this.loadLog({ place: was?.place });
    if (this.scope !== scope || this.path !== path) return;
    this.selfMoved = Date.now();
    if (was?.selected && this.log.some((r) => r.oid === was.selected)) {
      this.selectedCommit = was.selected;
      return;
    }
    // Select the branch's newest commit (for all branches, the current one).
    const head = this.status?.head;
    const pick = scope === "all" || scope === "head" ? (this.log.find((r) => r.oid === head) ?? this.log[0]) : this.log[0];
    if (pick) this.reveal(pick.oid);
  }

  /** Select a commit and have the History list scroll to it. */
  reveal(oid: string) {
    this.selectedCommit = oid;
    this.revealOid = oid;
  }

  /**
   * Load the history. `keep`: leave the selection alone even if it isn't
   * among the commits loaded. `place`: where to scroll another branch's
   * history to (its top, by default).
   */
  async loadLog(opts: { keep?: boolean; place?: Place | null } = {}): Promise<void> {
    if (!this.repo) return;
    const path = this.path;
    const scope = this.scope;
    const seq = ++this.logSeq;
    // Overtaken: another tab, another branch or more commits were asked for
    // meanwhile, and whichever answer comes last mustn't win.
    const stale = () => seq !== this.logSeq || path !== this.path;
    this.logLoading = true;
    try {
      let l = await api.log(path, scope, this.logLimit);
      if (stale()) return;
      const same = scope === this.logScope && this.log.length > 0;
      // So many commits came in that the ones on screen are now past the end
      // of what's loaded: load as far as them.
      const seen = same && l.more ? this.historyPlace?.oids : undefined;
      if (seen?.length && !l.rows.some((r) => r.oid === seen[0] || r.oid === seen.at(-1))) {
        const depth = await api.logDepth(path, scope, seen[0]).catch(() => null);
        if (stale()) return;
        if (depth && depth > this.logLimit) {
          this.logLimit = Math.ceil((depth + 200) / 1000) * 1000;
          l = await api.log(path, scope, this.logLimit);
          if (stale()) return;
        }
      }
      const before = same ? this.log : [];
      if (scope !== this.logScope) this.historyPlace = opts.place ?? null;
      this.log = l.rows;
      this.logMore = l.more;
      this.logScope = scope;
      const sel = this.selectedCommit;
      if (!opts.keep && sel && !l.rows.some((r) => r.oid === sel)) {
        // The selected commit was rewritten or removed: go on to what became
        // of it. (One that wasn't listed before either, found by searching
        // the whole history, stays selected.)
        this.selfMoved = Date.now();
        if (before.some((r) => r.oid === sel)) this.selectedCommit = successor(before, l.rows, sel)?.oid ?? null;
        else if (!before.length) this.selectedCommit = (l.rows.find((r) => r.oid === this.status?.head) ?? l.rows[0])?.oid ?? null;
      }
    } catch (e) {
      if (stale()) return;
      // A deleted branch scope falls back to all branches.
      if (this.scope !== "all") {
        this.scope = "all";
        return this.loadLog(opts);
      }
      toasts.push("error", String(e));
    } finally {
      if (seq === this.logSeq) this.logLoading = false;
    }
  }

  /** The history is about to be shown: load it, unless that's under way. */
  ensureLog() {
    if (!this.path || this.log.length || this.logLoading || this.refreshes.get(this.path)?.withLog) return;
    this.loadLog();
  }

  async loadMoreLog() {
    this.logLimit += Math.max(3000, Math.round(this.logLimit / 2));
    await this.loadLog();
  }

  /**
   * Run a repository operation. `fn` receives credentials when the remote
   * asked for them on an earlier attempt. It runs in the open repository,
   * or in `path` (the next step of an operation started there, after you
   * switched tabs). `stay`: if it moves HEAD (a pull), the History list stays
   * where you were reading rather than going there.
   */
  async run<T>(label: string, fn: Work<T>, opts: RunOptions<T> = {}): Promise<T | undefined> {
    const path = opts.path ?? (this.repo ? this.path : "");
    if (!path) return;
    const already = this.busyIn[path] ?? library.working[path];
    if (already) {
      toasts.push("info", `Wait for “${already}” to finish first.`);
      return;
    }
    this.setBusy(path, label, opts.stop);
    if (!opts.stay) this.headOps.add(path);
    let creds: Creds | undefined;
    let skipHooks = false;
    let stashed = false;
    try {
      for (let attempt = 0; ; attempt++) {
        try {
          const r = await fn(creds, path, skipHooks);
          const msg = typeof opts.success === "function" ? opts.success(r) : opts.success;
          if (msg) toasts.push("success", this.where(path, msg));
          return r;
        } catch (e) {
          const err = String(e);
          if (isDirtyError(err) && !stashed && attempt < 3) {
            const ok = await dialog.confirm(
              "You have uncommitted changes",
              "Arbor can stash them, finish this, then put them back.",
              "Stash and continue",
            );
            if (!ok) return;
            await api.stashSave(path, `Arbor: before ${label.toLowerCase()}`, false, false, true);
            stashed = true;
            continue;
          }
          // Stopped with the Stop button, or by closing ssh's question.
          if (err.startsWith("CANCELLED:")) {
            toasts.push("info", this.where(path, `${label}: stopped.`));
            return;
          }
          if (err.startsWith("HOOK:") && !skipHooks) {
            if (!(await hookSaidNo(this.where(path, ""), err))) return;
            skipHooks = true;
            continue;
          }
          if (err.startsWith("AUTH_REQUIRED:") && attempt < 3) {
            const c = await askCredentials(err.slice("AUTH_REQUIRED:".length), attempt > 0);
            if (!c) return;
            creds = c;
            continue;
          }
          throw e;
        }
      }
    } catch (e) {
      if (!opts.quiet) toasts.push("error", this.where(path, plainError(e)));
      throw e;
    } finally {
      if (stashed) {
        // Stopped on conflicts (a merge, a paused rebase or cherry-pick):
        // the changes can't go back yet, and trying only fails with
        // libgit2's words. They wait in the stash list.
        const now = await api.status(path).catch(() => null);
        if (now && (now.conflicted.length || now.pausedRebase || now.state !== "clean")) {
          toasts.push("info", this.where(path, "Your uncommitted changes are waiting in the stash list. Apply them once this is finished."),
            this.path === path ? { label: "Show stashes", run: () => (this.view = "stashes") } : undefined, 12000);
        } else {
          try {
            await api.stashPopLatest(path);
          } catch (e) {
            // Putting the changes back conflicted: the conflicts are in Changes.
            toasts.push("error", String(e), this.path === path ? { label: "Show changes", run: () => (this.view = "changes") } : undefined);
          }
        }
      }
      // libgit2 writes LFS pointers, not file contents: let git-lfs put them
      // in place. Asked every time, since a checkout can bring LFS in (the
      // backend only reads .gitattributes when the repository doesn't use it).
      this.stoppableIn[path] = false;
      if (!/^fetch/i.test(label)) {
        this.setProgress(path, "LFS files");
        await api.lfsCheckout(path).catch(() => {});
        if (this.path === path) await this.loadLfs();
      }
      this.setBusy(path, null);
      this.workdirMayHaveChanged = true;
      library.refreshSummaries([path]);
      if (this.path === path) await this.refresh();
      this.headOps.delete(path);
    }
  }

  /** Like run, but swallows the rethrown error (the toast already showed it). */
  async act<T>(label: string, fn: Work<T>, opts: RunOptions<T> = {}) {
    try {
      return await this.run(label, fn, opts);
    } catch {
      return undefined;
    }
  }

  /** A message about another repository than the one on screen says which. */
  where(path: string, msg: string) {
    if (path === this.path) return msg;
    const name = library.repos.find((r) => r.path === path)?.name ?? path.split(/[\\/]/).pop();
    return `${name}: ${msg}`;
  }

  /** What to offer with news of a fetch: Pull when the checked-out branch's
   *  upstream moved, otherwise a look at the new commits. */
  newsAction(path: string, news: BranchNews[]): Toast["action"] {
    if (path !== this.path) return { label: "Open", run: () => this.open(path) };
    const upstream = this.status?.upstream;
    if (upstream && news.some((b) => b.name === upstream && b.commits)) return { label: "Pull", run: () => import("./actions").then((a) => a.pull()) };
    return {
      label: "Show",
      run: async () => {
        this.view = "history";
        await this.setScope(news.length === 1 ? news[0].name : "all");
      },
    };
  }

  /** Background fetch news, like Tower's: new commits on any branch, in any open repository. */
  private async announce(path: string, news: BranchNews[]) {
    if (!this.settings.notify) return;
    const name = library.repos.find((r) => r.path === path)?.name ?? path.split(/[\\/]/).pop();
    const title = newsText(news) ?? "";
    const body = `${name}: ${newsDetail(news)}`;
    if (document.hasFocus()) {
      toasts.push("info", this.where(path, `${title}.`), this.newsAction(path, news), 9000);
      return;
    }
    try {
      const n = await import("@tauri-apps/plugin-notification");
      let ok = await n.isPermissionGranted();
      if (!ok) ok = (await n.requestPermission()) === "granted";
      // Linux desktops read markup in it, and a branch can be called "<b>x".
      if (ok) n.sendNotification({ title, body: IS_MAC || IS_WINDOWS ? body : escapeHtml(body) });
    } catch {
      // Notifications aren't available on this desktop.
    }
  }

  async undo() {
    if (!this.repo || this.busy) return;
    if (!this.undoTop) {
      toasts.push("info", "Nothing to undo.");
      return;
    }
    const path = this.path;
    const label = await this.act("Undo", (_c, at) => api.undo(at!));
    if (label === undefined) return;
    const again = this.path === path && this.redoTop ? { label: "Redo", run: () => this.redo() } : undefined;
    toasts.push("success", this.where(path, `Undid: ${label}`), again, undefined, "undo");
  }

  async redo() {
    if (!this.repo || this.busy) return;
    if (!this.redoTop) {
      toasts.push("info", "Nothing to redo.");
      return;
    }
    const path = this.path;
    const label = await this.act("Redo", (_c, at) => api.redo(at!));
    if (label !== undefined) toasts.push("success", this.where(path, `Redid: ${label}`), undefined, undefined, "undo");
  }

  get headBranch(): string | null {
    return this.status?.branch ?? null;
  }
}

function isDirtyError(err: string) {
  return /^(Commit or stash your changes|Your changes to (a file|some files) would be overwritten)/.test(err);
}

/** An error to show: without the code the backend marks some with ("REJECTED:…"). */
export const plainError = (e: unknown) => String(e).replace(/^[A-Z][A-Z_]{3,}:/, "");

/** A hook refused a commit or push: show what it printed. True to go ahead without hooks. */
async function hookSaidNo(where: string, err: string): Promise<boolean> {
  const [, name, output] = /^HOOK:([^:]*):([\s\S]*)$/.exec(err) ?? [, "", err];
  const what = name === "pre-push" ? "push" : "commit";
  const r = await dialog.show({
    title: `${where}The ${name} hook stopped the ${what}`,
    body: output ? undefined : "It didn't say why.",
    output: output || undefined,
    confirm: "OK",
    cancel: null,
    extra: [{ id: "anyway", label: what === "push" ? "Push without hooks" : "Commit without hooks" }],
  });
  return r.button === "anyway";
}

async function askCredentials(reason: string, retry: boolean): Promise<Creds | null> {
  const r = await dialog.show({
    title: retry ? "Those credentials didn't work" : "Sign in to the remote",
    body: ["The remote needs a username and password. For GitHub and GitLab, use a personal access token as the password.", reason].filter(Boolean).join("\n\n"),
    fields: [
      { key: "username", label: "Username" },
      { key: "password", label: "Password or token", type: "password" },
    ],
    confirm: "Sign in",
  });
  if (r.button !== "confirm") return null;
  return { username: String(r.values.username ?? ""), password: String(r.values.password ?? "") };
}

export const app = new App();
