// The repository library: bookmarked repositories in groups, with live
// status summaries for the repository manager and tab bar.

import { listen } from "@tauri-apps/api/event";
import { pickPath } from "./dialogs";
import { EXAMPLE_PATH, typedPath } from "./platform";
import { api, type Bookmark, type Creds, type Group, type Library, type RepoSummary } from "./api";
import { dialog, toasts, type Toast } from "./ui.svelte";

function why(e: unknown) {
  const s = String(e);
  const hook = /^HOOK:([^:]+):([\s\S]*)$/.exec(s);
  if (hook) return `its ${hook[1]} hook stopped it.${hook[2] ? `\n${hook[2]}` : ""}`;
  return s.replace(/^AUTH_REQUIRED:/, "sign-in needed — ").replace(/^REJECTED:/, "rejected — ").replace(/^[A-Z][A-Z_]{3,}:/, "");
}

/**
 * Failures, for a message: one says what went wrong (its first line, cut
 * short); several are named, and Details has the rest.
 */
function brief(failed: string[]) {
  if (failed.length === 1) {
    const first = failed[0].split("\n")[0];
    return `${first.length > 110 ? `${first.slice(0, 108).trimEnd()}…` : first}`;
  }
  const names = failed.map((f) => f.split(": ")[0]);
  return names.length > 6 ? `${names.slice(0, 5).join(", ")} and ${names.length - 5} more.` : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}.`;
}

/** "Details" on a bulk result: every failure, in full, in a list you can read at leisure. */
function details(what: string, failed: string[]): Toast["action"] {
  if (!failed.length) return undefined;
  return {
    label: "Details",
    run: () =>
      void dialog.show({
        title: `${what} failed in ${failed.length} ${failed.length === 1 ? "repository" : "repositories"}`,
        body: "Each repository and what went wrong. Open one to try again with a sign-in, or once the problem is fixed.",
        items: failed.map((f) => {
          const [name, ...rest] = f.split(": ");
          return { text: name, detail: rest.join(": ") };
        }),
        confirm: "OK",
        cancel: null,
      }),
  };
}

class LibraryState {
  groups = $state<Group[]>([]);
  /** What went wrong in each repository the last time a fetch, pull or push there failed, until one works. */
  failures = $state<Record<string, string>>({});
  repos = $state<Bookmark[]>([]);
  // Raw: only ever replaced whole, never changed in place, so no need for deep proxies.
  summaries = $state.raw<Record<string, RepoSummary>>({});
  loading = $state(false);
  /** Path → what a bulk operation is doing to it right now. */
  working = $state<Record<string, string>>({});
  bulk = $state<string | null>(null);
  /** Stop was pressed: what's running ends, what's waiting isn't started. */
  stopping = $state(false);
  private loaded = false;
  private refreshing = false;
  /** The newest summary request for each path: an older answer arriving
   *  later (a slow full poll) mustn't overwrite a newer one. */
  private asked = new Map<string, number>();
  private asks = 0;

  async load() {
    const lib = await api.library();
    this.groups = lib.groups;
    this.repos = lib.repos;
    this.loaded = true;
  }

  async ensure() {
    if (!this.loaded) await this.load();
  }

  private async save() {
    const lib: Library = { groups: $state.snapshot(this.groups), repos: $state.snapshot(this.repos) };
    try {
      await api.saveLibrary(lib);
    } catch (e) {
      toasts.push("error", `Couldn't save the repository list: ${e}`);
    }
  }

  async refreshSummaries(paths?: string[]) {
    if (this.refreshing && !paths) return;
    const list = paths ?? this.repos.map((r) => r.path);
    if (!list.length) return;
    if (!paths) this.refreshing = true;
    this.loading = true;
    const ask = ++this.asks;
    for (const p of list) this.asked.set(p, ask);
    try {
      const sums = await api.summaries(list);
      // Only the ones that changed: an unchanged poll then redraws nothing
      // (the tab bar and the repository list both read these).
      const fresh = sums.filter((s) => this.asked.get(s.path) === ask && JSON.stringify(s) !== JSON.stringify(this.summaries[s.path]));
      if (fresh.length) {
        const next = { ...this.summaries };
        for (const s of fresh) next[s.path] = s;
        this.summaries = next;
      }
    } catch {
      // Summaries are best-effort; the manager just shows less detail.
    } finally {
      this.loading = false;
      if (!paths) this.refreshing = false;
    }
  }

  /** Called after a repository is opened: the backend has already bookmarked it. */
  async noteOpened(path: string) {
    const was = this.repos.find((r) => r.path === path);
    if (was) {
      was.opened = Math.floor(Date.now() / 1000);
    } else {
      await this.load();
    }
  }

  async addFolders() {
    const dir = await pickPath({ directory: true, multiple: true, title: "Add repositories" });
    const dirs = Array.isArray(dir) ? dir : typeof dir === "string" ? [dir] : [];
    const added: string[] = [];
    for (const d of dirs) {
      try {
        const info = await api.openRepo(d);
        added.push(info.path);
      } catch (e) {
        toasts.push("error", String(e));
      }
    }
    if (added.length) {
      await this.load();
      await this.refreshSummaries(added);
      toasts.push("success", added.length === 1 ? "Added 1 repository." : `Added ${added.length} repositories.`);
    }
  }

  async scanFolder() {
    const dir = await pickPath({ directory: true, title: "Find repositories in a folder" });
    if (typeof dir !== "string" || this.waitForBulk()) return;
    this.bulk = "Looking for repositories…";
    let found: string[] = [];
    try {
      found = await api.scanFolder(dir, 4);
    } catch (e) {
      toasts.push("error", String(e));
      return;
    } finally {
      this.bulk = null;
    }
    const known = new Set(this.repos.map((r) => r.path));
    const fresh = found.filter((p) => !known.has(p));
    if (!fresh.length) {
      toasts.push("info", found.length ? "All repositories in that folder are already in your list." : `No Git repositories were found in ${dir}.`);
      return;
    }
    const folderName = dir.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || dir;
    const r = await dialog.show({
      title: `Found ${fresh.length} ${fresh.length === 1 ? "repository" : "repositories"}`,
      body: fresh.slice(0, 12).map((p) => p.replace(dir.replace(/\/+$/, "") + "/", "")).join("\n") + (fresh.length > 12 ? `\n…and ${fresh.length - 12} more` : ""),
      fields: [{ key: "group", label: `Put them in a group named “${folderName}”`, type: "checkbox", checked: fresh.length > 1 }],
      confirm: `Add ${fresh.length}`,
    });
    if (r.button !== "confirm") return;
    let group: string | null = null;
    if (r.values.group) {
      group = this.groups.find((g) => g.name === folderName)?.id ?? null;
      if (!group) {
        group = this.newGroupId();
        this.groups.push({ id: group, name: folderName, collapsed: false });
        await this.save();
      }
    }
    const lib = await api.addManyToLibrary(fresh, group);
    this.groups = lib.groups;
    this.repos = lib.repos;
    toasts.push("success", `Added ${fresh.length} ${fresh.length === 1 ? "repository" : "repositories"}.`);
    await this.refreshSummaries(fresh);
  }

  /** Returns the cloned repository's path, or null. */
  async clone(): Promise<string | null> {
    if (this.waitForBulk()) return null;
    const r = await dialog.show({
      title: "Clone a repository",
      fields: [
        { key: "url", label: "Repository URL", placeholder: "https://github.com/owner/project.git" },
        { key: "dest", label: "Save to folder", placeholder: EXAMPLE_PATH, hint: "Leave empty to choose a parent folder next." },
        { key: "submodules", label: "Clone its submodules too", type: "checkbox", checked: true },
      ],
      confirm: "Clone",
      validate: (v) => {
        if (!String(v.url ?? "").trim()) return "Enter the repository URL.";
        const to = String(v.dest ?? "").trim();
        return !to || typedPath(to) ? null : `Enter the folder's full path, like ${EXAMPLE_PATH}.`;
      },
    });
    if (r.button !== "confirm") return null;
    const url = String(r.values.url).trim();
    let dest = typedPath(String(r.values.dest ?? "")) ?? "";
    if (!dest) {
      const parent = await pickPath({ directory: true, title: "Choose where to clone into" });
      if (typeof parent !== "string" || this.waitForBulk()) return null;
      const name = url.replace(/\/+$/, "").split(/[/:]/).pop()!.replace(/\.git$/, "");
      dest = `${parent.replace(/\/+$/, "")}/${name}`;
    }
    const what = `Cloning ${url.replace(/\/+$/, "").split(/[/:]/).pop()?.replace(/\.git$/, "")}…`;
    this.bulk = what;
    this.cloning = dest;
    const quiet = await listen<{ repo: string; text: string }>("git-progress", (e) => {
      if (e.payload.repo === dest && this.bulk) this.bulk = `${what} ${e.payload.text}`;
    }).catch(() => () => {});
    let creds: Creds | undefined;
    try {
      for (;;) {
        try {
          const info = await api.cloneRepo(url, dest, !!r.values.submodules, creds);
          await this.load();
          return info.path;
        } catch (e) {
          const err = String(e);
          if (err.startsWith("CANCELLED:")) return null;
          if (!err.startsWith("AUTH_REQUIRED:")) throw e;
          const c = await dialog.show({
            title: creds ? "Those credentials didn't work" : "Sign in to clone",
            body: "For GitHub and GitLab, use a personal access token as the password.",
            fields: [
              { key: "username", label: "Username" },
              { key: "password", label: "Password or token", type: "password" },
            ],
            confirm: "Sign in",
          });
          if (c.button !== "confirm") return null;
          creds = { username: String(c.values.username), password: String(c.values.password) };
        }
      }
    } catch (e) {
      toasts.push("error", String(e));
      return null;
    } finally {
      quiet();
      this.cloning = null;
      this.bulk = null;
    }
  }
  /** The folder being cloned into. */
  private cloning: string | null = null;

  /** Stop the clone, or the fetch, pull or push of several repositories. */
  async stop() {
    this.stopping = true;
    const paths = this.cloning ? [this.cloning] : Object.keys(this.working);
    await Promise.all(paths.map((p) => api.stopTransfer(p).catch(() => false)));
  }

  async create(): Promise<string | null> {
    const dir = await pickPath({ directory: true, title: "Choose a folder for the new repository" });
    if (typeof dir !== "string") return null;
    try {
      const info = await api.initRepo(dir);
      await this.load();
      return info.path;
    } catch (e) {
      toasts.push("error", String(e));
      return null;
    }
  }

  clearFailure(path: string) {
    if (!(path in this.failures)) return;
    const f = { ...this.failures };
    delete f[path];
    this.failures = f;
  }

  /** One bulk operation at a time: two would mix up their progress and spinners. */
  private waitForBulk() {
    if (!this.bulk) return false;
    toasts.push("info", `Wait for “${this.bulk.replace(/….*$/, "")}” to finish first.`);
    return true;
  }

  /** Fetch every repository (or the given ones) a few at a time. */
  async fetchAll(paths?: string[]) {
    if (this.waitForBulk()) return;
    const list = (paths ?? this.repos.map((r) => r.path)).filter((p) => this.summaries[p]?.ok !== false);
    if (!list.length) return;
    this.bulk = `Fetching ${list.length} ${list.length === 1 ? "repository" : "repositories"}…`;
    const failed: string[] = [];
    // Repositories where the fetch brought something in, with how many commits.
    const news: { name: string; commits: number; branches: number }[] = [];
    let noRemote = 0;
    let done = 0;
    let stopped = 0;
    this.stopping = false;
    const queue = [...list];
    const worker = async () => {
      for (let p = queue.shift(); p; p = queue.shift()) {
        if (this.stopping) {
          stopped++;
          continue;
        }
        this.working = { ...this.working, [p]: "Fetching" };
        try {
          const n = await api.fetch(p, null, true);
          this.clearFailure(p);
          if (n.length) news.push({ name: this.name(p), commits: n.reduce((t, b) => t + b.commits, 0), branches: n.length });
        } catch (e) {
          // No remotes is not a failure worth reporting in bulk.
          if (String(e).includes("no remotes")) noRemote++;
          else if (String(e).startsWith("CANCELLED:")) stopped++;
          else {
            failed.push(`${this.name(p)}: ${why(e)}`);
            this.failures = { ...this.failures, [p]: `Fetch failed: ${why(e)}` };
          }
        } finally {
          const w = { ...this.working };
          delete w[p];
          this.working = w;
          done++;
          this.bulk = `Fetching… ${done} of ${list.length}`;
          this.refreshSummaries([p]);
        }
      }
    };
    try {
      await Promise.all(Array.from({ length: Math.min(4, list.length) }, worker));
    } finally {
      this.bulk = null;
    }
    const fetched = list.length - failed.length - noRemote - stopped;
    const plural = (n: number) => `${n} ${n === 1 ? "repository" : "repositories"}`;
    const skipped = noRemote ? ` ${plural(noRemote)} without a remote ${noRemote === 1 ? "was" : "were"} skipped.` : "";
    // Like Tower: say where there's something new, on any branch.
    news.sort((a, b) => b.commits - a.commits);
    const what = (x: (typeof news)[number]) => (x.commits ? `${x.name} (${x.commits} new commit${x.commits === 1 ? "" : "s"})` : `${x.name} (new branches)`);
    const fresh = !news.length ? " Nothing new." : ` New in ${news.slice(0, 4).map(what).join(", ")}${news.length > 4 ? `, and ${news.length - 4} more` : ""}.`;
    if (stopped && !failed.length) {
      toasts.push("info", `Stopped. Fetched ${fetched} of ${list.length - noRemote}.${fetched ? fresh : ""}`);
    } else if (failed.length) {
      toasts.push("error", `Fetched ${fetched} of ${list.length - noRemote}.${fetched ? fresh : ""}${skipped} ${failed.length === 1 ? "This one failed:\n" : `${failed.length} failed: `}${brief(failed)}`, details("Fetch", failed));
    } else {
      toasts.push("success", `Fetched ${plural(fetched)}.${fresh}${skipped}`, undefined, news.length ? 8000 : undefined);
    }
  }

  /**
   * Run `work` on each repository, four at a time, showing a spinner on each
   * and the count in the toolbar. Returns the failures, as "name: why".
   */
  private async eachRepo(list: string[], doing: string, work: (path: string) => Promise<void>): Promise<string[]> {
    this.bulk = `${doing} ${list.length} ${list.length === 1 ? "repository" : "repositories"}…`;
    const failed: string[] = [];
    let done = 0;
    this.stopping = false;
    const queue = [...list];
    const worker = async () => {
      for (let p = queue.shift(); p && !this.stopping; p = queue.shift()) {
        this.working = { ...this.working, [p]: doing };
        try {
          await work(p);
          this.clearFailure(p);
        } catch (e) {
          if (String(e).startsWith("CANCELLED:")) continue;
          failed.push(`${this.name(p)}: ${why(e)}`);
          this.failures = { ...this.failures, [p]: `${doing === "Pulling" ? "Pull" : doing === "Pushing" ? "Push" : doing} failed: ${why(e)}` };
        } finally {
          const w = { ...this.working };
          delete w[p];
          this.working = w;
          done++;
          this.bulk = `${doing}… ${done} of ${list.length}`;
          this.refreshSummaries([p]);
        }
      }
    };
    try {
      await Promise.all(Array.from({ length: Math.min(4, list.length) }, worker));
    } finally {
      this.bulk = null;
    }
    return failed;
  }

  private failedText(failed: string[]) {
    return failed.length ? `\n${failed.length === 1 ? "This one failed:\n" : `${failed.length} failed: `}${brief(failed)}` : "";
  }

  /** Which of these can pull or push: on a branch with an upstream, and not busy in a tab. */
  private tracking(paths: string[], busy: Record<string, string>) {
    return paths.filter((p) => {
      const s = this.summaries[p];
      return s?.ok && !s.detached && !!s.upstream && !busy[p];
    });
  }

  /** Pull each repository's current branch from its upstream, several at a time. */
  async pullAll(paths: string[], opts: { rebase: boolean; autostash: boolean; busy: Record<string, string> }) {
    if (this.waitForBulk()) return;
    const list = this.tracking(paths, opts.busy);
    if (!list.length) return toasts.push("info", "None of these is on a branch with an upstream to pull from.");
    const pulled: string[] = [];
    const stopped: string[] = [];
    let current = 0;
    const failed = await this.eachRepo(list, "Pulling", async (p) => {
      const r = await api.pull(p, opts.rebase, undefined, { autostash: opts.autostash });
      if (r.result === "conflicts") stopped.push(this.name(p));
      else if (r.stash === "conflicted") stopped.push(`${this.name(p)} (putting your changes back)`);
      else if (r.result === "up-to-date") current++;
      else pulled.push(this.name(p));
    });
    const parts = [
      pulled.length ? `Pulled into ${pulled.length === 1 ? pulled[0] : `${pulled.length} repositories (${pulled.slice(0, 4).join(", ")}${pulled.length > 4 ? ", …" : ""})`}.` : "Nothing new to pull.",
      current && pulled.length ? `${current} already up to date.` : "",
      this.stopping ? "Stopped before the rest." : "",
      stopped.length ? `Stopped on conflicts in ${stopped.join(", ")}: open ${stopped.length === 1 ? "it" : "them"} to resolve.` : "",
    ].filter(Boolean);
    toasts.push(failed.length || stopped.length ? "error" : "success", parts.join(" ") + this.failedText(failed), details("Pull", failed));
  }

  /** Push each repository's current branch to its upstream, where it has commits to push. */
  async pushAll(paths: string[], opts: { busy: Record<string, string> }) {
    if (this.waitForBulk()) return;
    // Taken now: checking what's ahead takes a moment.
    this.bulk = "Pushing…";
    try {
      await this.refreshSummaries(paths);
    } finally {
      this.bulk = null;
    }
    const list = this.tracking(paths, opts.busy).filter((p) => (this.summaries[p]?.ahead ?? 0) > 0);
    if (!list.length) return toasts.push("info", "Nothing to push: none of these has commits its upstream doesn't.");
    const pushed: string[] = [];
    const failed = await this.eachRepo(list, "Pushing", async (p) => {
      await api.push(p, {});
      pushed.push(this.name(p));
    });
    const ok = pushed.length ? `Pushed ${pushed.length === 1 ? pushed[0] : `${pushed.length} repositories (${pushed.slice(0, 4).join(", ")}${pushed.length > 4 ? ", …" : ""})`}.` : "Nothing was pushed.";
    toasts.push(failed.length ? "error" : "success", `${ok}${this.stopping ? " Stopped before the rest." : ""}${this.failedText(failed)}`, details("Push", failed));
  }

  name(path: string) {
    return this.repos.find((r) => r.path === path)?.name ?? path.split("/").pop() ?? path;
  }

  private newGroupId() {
    return `g${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
  }

  async newGroup(withPaths: string[] = []) {
    const name = await dialog.prompt("New group", "Name", { confirm: "Create group", placeholder: "Work, Side projects, Clients…", validate: (v) => (v ? null : "Enter a name.") });
    if (!name) return;
    const id = this.newGroupId();
    this.groups.push({ id, name, collapsed: false });
    for (const r of this.repos) if (withPaths.includes(r.path)) r.group = id;
    await this.save();
  }

  async renameGroup(id: string) {
    const g = this.groups.find((x) => x.id === id);
    if (!g) return;
    const name = await dialog.prompt("Rename group", "Name", { value: g.name, confirm: "Rename", validate: (v) => (v ? null : "Enter a name.") });
    if (!name) return;
    g.name = name;
    await this.save();
  }

  async deleteGroup(id: string) {
    const g = this.groups.find((x) => x.id === id);
    if (!g) return;
    const n = this.repos.filter((r) => r.group === id).length;
    if (n && !(await dialog.confirm(`Delete “${g.name}”?`, `Its ${n} ${n === 1 ? "repository moves" : "repositories move"} to Ungrouped. Nothing is deleted from disk.`, "Delete group"))) return;
    for (const r of this.repos) if (r.group === id) r.group = null;
    this.groups = this.groups.filter((x) => x.id !== id);
    await this.save();
  }

  async toggleGroup(id: string) {
    const g = this.groups.find((x) => x.id === id);
    if (!g) return;
    g.collapsed = !g.collapsed;
    await this.save();
  }

  async moveGroup(id: string, beforeId: string | null) {
    const g = this.groups.find((x) => x.id === id);
    if (!g || id === beforeId) return;
    const rest = this.groups.filter((x) => x.id !== id);
    const at = beforeId ? rest.findIndex((x) => x.id === beforeId) : rest.length;
    rest.splice(at < 0 ? rest.length : at, 0, g);
    this.groups = rest;
    await this.save();
  }

  async moveTo(paths: string[], group: string | null) {
    let moved = 0;
    for (const r of this.repos) {
      if (paths.includes(r.path) && r.group !== group) {
        r.group = group;
        moved++;
      }
    }
    if (moved) await this.save();
  }

  async rename(path: string) {
    const r = this.repos.find((x) => x.path === path);
    if (!r) return;
    const name = await dialog.prompt("Rename in list", "Display name", {
      value: r.name, confirm: "Rename", body: "Only changes how it's shown in Arbor. The folder isn't renamed.",
      validate: (v) => (v ? null : "Enter a name."),
    });
    if (!name) return;
    r.name = name;
    await this.save();
  }

  async remove(paths: string[]) {
    this.repos = this.repos.filter((r) => !paths.includes(r.path));
    await this.save();
    toasts.push("info", paths.length === 1 ? "Removed from the list. The folder is untouched." : `Removed ${paths.length} repositories from the list. The folders are untouched.`);
  }

  async locate(path: string): Promise<string | null> {
    const dir = await pickPath({ directory: true, title: "Where is this repository now?" });
    if (typeof dir !== "string") return null;
    try {
      const info = await api.openRepo(dir);
      const old = this.repos.find((r) => r.path === path);
      // openRepo bookmarked the new location; carry over name and group.
      await this.load();
      const fresh = this.repos.find((r) => r.path === info.path);
      if (old && fresh && old.path !== fresh.path) {
        fresh.group = old.group;
        this.repos = this.repos.filter((r) => r.path !== path);
        await this.save();
      }
      await this.refreshSummaries([info.path]);
      return info.path;
    } catch (e) {
      toasts.push("error", String(e));
      return null;
    }
  }
}

export const library = new LibraryState();
