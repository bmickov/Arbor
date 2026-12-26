// Branches you're done with: merged into the base branch, deleted on the
// remote ("gone"), or without a new commit for months ("stale"). The sidebar
// marks them, and they can be put away, as in Tower: archived branches leave
// the list, but are branches like any other, to check out, merge or bring
// back. Arbor does it by itself if you like.

import { api, type QuietBranches } from "./api";
import { clock } from "./clock.svelte";
import { relTime } from "./format";
import { app } from "./state.svelte";
import { dialog, toasts } from "./ui.svelte";

type Mark = "merged" | "gone" | "stale";

class Tidy {
  /** What the last look at each repository found. */
  private found = $state.raw<Record<string, QuietBranches>>({});
  private asked = 0;

  /** What merged branches are merged into. */
  readonly base = $derived(this.found[app.path]?.base ?? "");

  private old = (time: number) => clock.now / 1000 - time > app.settings.staleDays * 86400;
  private entry = (name: string) => this.found[app.path]?.branches.find((b) => b.name === name);

  /** Branches that are done with, by the look of them, and why. */
  readonly marks = $derived.by(() => {
    const out = new Map<string, Mark>();
    const gone = new Set((app.refs?.local ?? []).filter((b) => b.upstreamGone).map((b) => b.name));
    for (const b of this.found[app.path]?.branches ?? []) {
      if (b.merged) out.set(b.name, "merged");
      else if (gone.has(b.name)) out.set(b.name, "gone");
      else if (this.old(b.time)) out.set(b.name, "stale");
    }
    return out;
  });

  readonly archived = $derived(new Set(app.settings.archived[app.path] ?? []));

  /** Marked branches still in the list, apart from pinned ones. */
  readonly ready = $derived.by(() => {
    const pinned = app.settings.pinned[app.path] ?? [];
    return [...this.marks.keys()].filter((n) => !this.archived.has(n) && !pinned.includes(n) && n !== app.headBranch);
  });

  private put(key: "archived" | "spared", names: Iterable<string>) {
    const list = [...new Set(names)];
    if (list.length) app.settings[key][app.path] = list;
    else delete app.settings[key][app.path];
  }
  private spared = () => app.settings.spared[app.path] ?? [];

  archive(names: string[], say = `Archived ${names.length === 1 ? names[0] : `${names.length} branches`}.`) {
    const path = app.path, before = { archived: [...this.archived], spared: [...this.spared()] };
    this.put("archived", [...this.archived, ...names]);
    this.put("spared", this.spared().filter((n) => !names.includes(n)));
    app.saveSettings();
    toasts.push("info", say, {
      label: "Undo",
      run: () => {
        if (app.path !== path) return;
        // (Not put away again by itself a moment later.)
        this.put("archived", before.archived);
        this.put("spared", [...before.spared, ...names]);
        app.saveSettings();
      },
    });
  }

  /** Bring branches back. Ones you bring back aren't archived automatically again. */
  unarchive(names: string[], spare = true) {
    this.put("archived", [...this.archived].filter((n) => !names.includes(n)));
    if (spare) this.put("spared", [...this.spared(), ...names]);
    app.saveSettings();
  }

  /** Forget branches that are gone, and take the one you're on out of the archive. */
  keepUp() {
    const here = new Set(app.refs?.local.map((b) => b.name));
    if (!here.size) return;
    const head = app.headBranch;
    for (const key of ["archived", "spared"] as const) {
      const was = app.settings[key][app.path] ?? [];
      const now = was.filter((n) => here.has(n) && !(key === "archived" && n === head));
      if (now.length === was.length) continue;
      this.put(key, now);
      app.saveSettings();
    }
  }

  renamed(from: string, to: string) {
    for (const key of ["archived", "spared", "pinned"] as const) {
      const was = app.settings[key][app.path];
      if (was?.includes(from)) app.settings[key][app.path] = was.map((n) => (n === from ? to : n));
    }
    app.saveSettings();
  }

  /** Find out which branches are done with, when anything shows it (or `needed`). */
  async look(needed = false) {
    const path = app.path;
    if (!path || !(needed || app.settings.markQuiet || app.settings.autoArchive)) return;
    const my = ++this.asked;
    const r = await api.quietBranches(path).catch(() => null);
    if (!r || my !== this.asked) return;
    this.found = { ...this.found, [path]: r };
    if (!app.settings.autoArchive || app.path !== path) return;
    // (Gone from the remote isn't enough by itself: work may be left on it.)
    const names = this.ready.filter((n) => !this.spared().includes(n) && (this.marks.get(n) !== "gone" || this.old(this.entry(n)?.time ?? Infinity)));
    if (names.length) this.archive(names, names.length === 1 ? `Archived ${names[0]}: it's ${this.why(names[0])}.` : `Archived ${names.length} merged or stale branches.`);
  }

  /** Why a branch is marked, for people: "merged into main". */
  why(name: string): string {
    const b = this.entry(name), mark = this.marks.get(name);
    return !b || !mark ? "" : mark === "merged" ? `merged into ${this.base}` : mark === "gone" ? "deleted on the remote" : `stale, last commit ${relTime(b.time)}`;
  }

  /** Choose which of the marked branches to archive. */
  async choose() {
    await this.look(true);
    const names = this.ready;
    if (!names.length) return toasts.push("info", "No branch looks done with, apart from pinned and archived ones.");
    const r = await dialog.show({
      title: "Archive branches",
      body: "Archived branches move to the end of the sidebar's branches, out of your way. Nothing is deleted: check them out, merge them or bring them back from there.",
      items: names.map((n) => ({ key: n, text: n, note: this.why(n), checked: !this.spared().includes(n) })),
      confirm: "Archive",
      validate: (v) => (names.some((n) => v[n]) ? null : "Choose at least one branch."),
    });
    if (r.button === "confirm") this.archive(names.filter((n) => r.values[n]));
  }
}
export const tidy = new Tidy();
