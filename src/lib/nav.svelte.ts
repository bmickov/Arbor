// Back and forward through what you've looked at, as in a browser: each
// repository has its own trail of views, branches, commits and files.

import { tick, untrack } from "svelte";
import * as act from "./actions";
import { basename } from "./format";
import { app, type View } from "./state.svelte";
import { visit, type Spot, type Trail } from "./trail";
import type { MenuItem } from "./ui.svelte";

class Nav {
  private trails = new Map<string, Trail>();
  // Bumped when a trail changes, for the buttons.
  private version = $state(0);
  private going = 0;
  private lastMove = 0;

  private get trail(): Trail | undefined {
    void this.version;
    return this.trails.get(app.path);
  }
  get canBack() {
    return (this.trail?.at ?? 0) > 0;
  }
  get canForward() {
    const t = this.trail;
    return !!t && t.at < t.spots.length - 1;
  }

  private here(): Spot {
    const file = app.fileHistoryPath;
    const s: Spot = { view: app.view };
    if (s.view === "history") Object.assign(s, { scope: app.scope, commit: app.selectedCommit });
    if (s.view === "stashes") s.stash = app.selectedStash;
    if (s.view === "compare" && app.compare) s.compare = { ...app.compare };
    if (s.view === "browse" && app.browse) s.browse = { rev: app.browse.rev, label: app.browse.label };
    if (file) Object.assign(s, { file, blame: app.fileHistoryTab === "blame" || undefined });
    return s;
  }

  /** Called in an effect: writes down where you are whenever that changes. */
  note() {
    if (!app.repo) return;
    const s = this.here();
    const path = app.path;
    untrack(() => {
      let t = this.trails.get(path);
      if (!t) this.trails.set(path, (t = { spots: [], at: -1 }));
      const now = Date.now();
      const quick = now - this.lastMove < 900 || now - app.selfMoved < 150;
      if (this.going) t.spots[t.at] = s;
      else if (visit(t, s, quick)) this.lastMove = now;
      this.version++;
    });
  }

  back = () => this.go(-1);
  forward = () => this.go(1);

  async go(by: number) {
    const path = app.path;
    const t = this.trails.get(path);
    const to = t?.spots[t.at + by];
    if (!t || !to) return;
    t.at += by;
    this.version++;
    this.going++;
    try {
      app.fileHistoryPath = to.file ?? null;
      app.fileHistoryTab = to.blame ? "blame" : "history";
      if (to.view === "history") {
        app.view = "history";
        if (app.scope !== to.scope) await app.setScope(to.scope ?? "all");
        if (app.path !== path) return;
        if (to.commit) await act.selectCommit(to.commit);
      } else {
        if (to.view === "stashes") app.selectedStash = to.stash ?? null;
        if (to.compare) app.compare = { ...to.compare };
        if (to.browse) app.browse = { ...to.browse };
        app.view = to.view as View;
      }
      await tick();
    } finally {
      this.going--;
    }
  }

  /** The places behind (or ahead), nearest first, for the buttons' menu. */
  menu(dir: -1 | 1): MenuItem[] {
    const t = this.trail;
    if (!t) return [];
    const items: MenuItem[] = [];
    for (let i = t.at + dir; i >= 0 && i < t.spots.length && items.length < 15; i += dir) {
      const by = i - t.at;
      items.push({ ...name(t.spots[i]), action: () => this.go(by) });
    }
    return items;
  }
}

const VIEWS: Record<View, string> = {
  changes: "Changes", history: "History", stashes: "Stashes", review: "Branches Review", reflog: "Reflog", compare: "Compare", browse: "Files",
};

function name(s: Spot): { label: string; hint?: string } {
  if (s.file) return { label: `History of ${basename(s.file)}` };
  if (s.view === "history" && s.commit) {
    const c = app.log.find((r) => r.oid === s.commit);
    return { label: c?.summary || s.commit.slice(0, 7), hint: s.scope === "all" ? "History" : s.scope };
  }
  if (s.view === "stashes" && s.stash) return { label: app.stashes.find((x) => x.oid === s.stash)?.message ?? "A stash", hint: "Stashes" };
  if (s.compare) return { label: `Compare ${s.compare.target}`, hint: `with ${s.compare.base}` };
  if (s.browse) return { label: `Files at ${s.browse.label}` };
  return { label: VIEWS[s.view as View] };
}

export const nav = new Nav();
