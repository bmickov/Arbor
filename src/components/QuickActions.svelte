<script lang="ts">
  // Quick Actions (Ctrl+Shift+P): one search box for commands, branches,
  // tags, commits, files and repositories, like Tower's Quick Actions.
  // "merge radar" does it in one go: what to do, then the branch to do it with.
  import { api } from "../lib/api";
  import * as act from "../lib/actions";
  import { relTime } from "../lib/format";
  import { library } from "../lib/library.svelte";
  import { score } from "../lib/match";
  import { keyLabel, shortPath } from "../lib/platform";
  import { bindings, COMMANDS, type Group } from "../lib/shortcuts.svelte";
  import { app } from "../lib/state.svelte";
  import Icon from "./Icon.svelte";
  import PathText from "./PathText.svelte";

  type Kind = "verb" | "command" | "branch" | "remote" | "tag" | "commit" | "file" | "repo";
  interface Item {
    kind: Kind;
    key: string;
    label: string;
    hint: string;
    icon: string;
    score: number;
    run: () => unknown;
    /** A heading of its own, rather than its kind's. */
    head?: string;
    /** Not done yet: which branch? */
    ask?: Verb;
  }

  /** Something to do with a branch. */
  interface Verb {
    /** The command it follows from, if there's one. */
    id?: string;
    words: string[];
    title: (head: string) => string;
    /** What Enter does. */
    enter: (head: string) => string;
    run: (branch: string, head: string, remote: boolean) => unknown;
    /** Offers remote branches too. */
    remotes?: boolean;
    /** Offers the branch you're on too. */
    here?: boolean;
    /** Does something to the branch you're on, so there has to be one. */
    onHead?: boolean;
  }
  const VERBS: Verb[] = [
    { id: "branch.merge", words: ["merge"], remotes: true, onHead: true, title: (h) => `Merge into ${h}`, enter: (h) => `to merge it into ${h}`, run: (b, h) => act.mergeInto(b, h) },
    { id: "branch.squash", words: ["squash merge", "squash"], remotes: true, onHead: true, title: (h) => `Squash merge into ${h}`, enter: (h) => `to squash it into ${h}`, run: (b, h) => act.squashInto(b, h) },
    { id: "branch.rebase", words: ["rebase"], remotes: true, onHead: true, title: (h) => `Rebase ${h} onto`, enter: (h) => `to rebase ${h} onto it`, run: (b, h) => act.rebaseOnto(h, b) },
    { id: "branch.delete", words: ["delete"], title: () => "Delete a branch", enter: () => "to delete it", run: (b) => act.deleteBranch(b) },
    { words: ["compare"], remotes: true, title: (h) => `Compare with ${h}`, enter: (h) => `to compare it with ${h}`, run: (b) => act.compareWith(b) },
    { words: ["check out", "checkout", "switch"], remotes: true, title: () => "Check out", enter: () => "to check it out", run: (b, _h, remote) => (remote ? act.checkoutRemote(b) : act.checkout(b)) },
    { words: ["push"], here: true, title: () => "Push", enter: () => "to push it", run: (b) => act.push(b) },
    { words: ["rename"], here: true, title: () => "Rename", enter: () => "to rename it", run: (b) => act.renameBranch(b) },
  ];

  const KIND_LABEL: Record<Exclude<Kind, "verb">, string> = {
    command: "Commands", branch: "Branches", remote: "Remote branches", tag: "Tags",
    commit: "Commits", file: "Files", repo: "Repositories",
  };
  // How many of each kind to show while searching, and their order.
  const LIMIT: Record<Exclude<Kind, "verb">, number> = { command: 8, branch: 8, remote: 5, tag: 5, commit: 8, file: 10, repo: 6 };
  const ORDER: Exclude<Kind, "verb">[] = ["command", "branch", "remote", "tag", "commit", "file", "repo"];

  let query = $state(typeof app.quick === "string" ? app.quick : "");
  let active = $state(0);
  let input = $state<HTMLInputElement>();
  let list = $state<HTMLDivElement>();
  let files = $state.raw<string[]>([]);

  $effect(() => {
    input?.focus();
  });

  const ENTER: Record<Exclude<Kind, "verb">, string> = {
    command: "to run", branch: "to check it out", remote: "to check it out", tag: "to show it", commit: "to show it", file: "to show its history", repo: "to open it",
  };

  // Before anything's typed: the commands you ran last, then all of them,
  // what you do to a repository before what you do to Arbor.
  const GROUP_ORDER: Group[] = ["Branches & history", "Working copy", "Remote", "Repository", "Git-flow", "Views", "General", "Tabs", "Zoom and text"];
  const RECENT_KEY = "arbor.recentCommands";
  const recent: string[] = (() => {
    try {
      const list = JSON.parse(localStorage.getItem(RECENT_KEY) || "[]");
      return Array.isArray(list) ? list.filter((id) => COMMANDS.some((c) => c.id === id)) : [];
    } catch {
      return [];
    }
  })();
  const order = (id: string, group: Group) => (recent.includes(id) ? recent.indexOf(id) : 10 + GROUP_ORDER.indexOf(group));

  // Files and commits are loaded when the palette opens.
  $effect(() => {
    const path = app.path;
    if (!path) return;
    api.trackedFiles(path).then((f) => (files = f)).catch(() => (files = []));
    if (!app.log.length) app.loadLog();
  });

  const close = () => (app.quick = false);

  // An icon that says what a command is about, rather than the same one for all.
  const ICONS: Record<string, string> = {
    prefs: "settings", shortcuts: "grid", repos: "group", open: "folder", sidebar: "split", refresh: "refresh", undo: "undo", "undo.history": "undo",
    "view.changes": "changes", "view.history": "history", "view.stashes": "stash", "view.review": "branch", "view.reflog": "undo",
    compare: "merge", browse: "folder", "diff.split": "split", "repo.clone": "plus", "repo.files": "file", "patch.apply": "file", "patch.save": "file",
    "repo.settings": "settings", "worktree.new": "folder", "submodules.update": "refresh", "repo.terminal": "terminal",
    "nav.back": "back", "nav.forward": "forward", updates: "sync", quit: "x", "repo.editor": "file",
    commit: "commit", "commit.push": "push", "commit.write": "sparkle", "commit.amend": "commit", "commit.focus": "commit", "commit.copyId": "commit", "stage.all": "plus", "unstage.all": "minus",
    stash: "stash", "stash.snapshot": "stash", "stash.pop": "stash",
    fetch: "fetch", pull: "pull", pullFrom: "pull", push: "push", sync: "sync",
    "request.new": "merge", "request.checkout": "merge", "remote.new": "remote", "branch.track": "remote",
    "branch.switch": "branch", "branch.new": "branch", "branch.merge": "merge", "branch.squash": "merge", "branch.rebase": "branch", "branch.rename": "branch",
    "branch.delete": "discard", "branch.tidy": "stash", "tag.new": "tag", "history.search": "search",
  };
  const commandIcon = (id: string, group: string) =>
    ICONS[id] ?? (group === "Zoom and text" ? "settings" : group === "Git-flow" ? "flow" : "grid");

  /** What there is to find besides commands, lower-cased once: on a big
   *  repository (thousands of files, tags and commits) doing that on every
   *  keystroke made typing lag. */
  /** A hint can wait until it's shown (dates take a while to format, and
   *  only a few dozen are shown). */
  type Candidate = Omit<Item, "score" | "hint"> & { hint: string | (() => string); texts: string[] };
  const candidates = $derived.by(() => {
    const out: Candidate[] = [];
    const add = (it: Omit<Candidate, "texts">, ...texts: string[]) => out.push({ ...it, texts: texts.map((t) => t.toLowerCase()) });
    if (app.repo) {
      for (const b of app.refs?.local ?? []) {
        add({
          kind: "branch", key: b.name, label: b.name, icon: "branch",
          hint: b.isHead ? "current branch" : () => `check out · ${relTime(b.time)}`,
          run: () => (b.isHead ? act.showHistory(b.name) : act.checkout(b.name)),
        }, b.name);
      }
      // Remote branches a local branch tracks are covered by that branch.
      const tracked = new Set((app.refs?.local ?? []).map((b) => b.upstream).filter(Boolean));
      for (const r of app.refs?.remotes ?? []) {
        for (const b of r.branches) {
          if (tracked.has(b.fullName)) continue;
          add({ kind: "remote", key: b.fullName, label: b.fullName, icon: "remote", hint: "check out as local branch", run: () => act.checkoutRemote(b.fullName) }, b.fullName);
        }
      }
      for (const t of app.refs?.tags ?? []) {
        add({ kind: "tag", key: t.name, label: t.name, icon: "tag", hint: "show in history", run: () => act.selectCommit(t.oid) }, t.name);
      }
      for (const c of app.log) {
        add({ kind: "commit", key: c.oid, label: c.summary || "(no message)", icon: "commit", hint: () => `${c.short} · ${c.author} · ${relTime(c.time)}`, run: () => act.selectCommit(c.oid) }, c.summary, c.author, c.oid);
      }
      for (const f of files) {
        // The path, then its file name.
        add({ kind: "file", key: f, label: f.slice(f.lastIndexOf("/") + 1), hint: f, icon: "file", run: () => (app.fileHistoryPath = f) }, f, f.slice(f.lastIndexOf("/") + 1));
      }
    }
    for (const r of library.repos) {
      if (r.path === app.path) continue;
      add({ kind: "repo", key: r.path, label: r.name, icon: "folder", hint: shortPath(r.path), run: () => app.open(r.path) }, r.name, r.path);
    }
    return out;
  });

  /** The verb what's typed starts with, and what follows: "rebase onto main" is rebase, "main". */
  const asked = $derived.by(() => {
    const q = query.trimStart().toLowerCase();
    for (const verb of app.repo ? VERBS : []) {
      const word = verb.words.find((w) => q.startsWith(`${w} `));
      if (word) return { verb, rest: q.slice(word.length).replace(/^(\s+(branch|into|onto|with|to)(?=\s|$))+/, "").trim() };
    }
    return null;
  });

  /** The branches to do it with, the ones worked on last first. */
  const answers = $derived.by((): Item[] => {
    const head = app.headBranch;
    if (!asked || (asked.verb.onHead && !head)) return [];
    const { verb, rest } = asked;
    const run = (name: string, remote: boolean) => () => verb.run(name, head ?? "HEAD", remote);
    const out: (Item & { time: number })[] = [];
    for (const b of app.refs?.local ?? []) {
      const s = b.isHead && !verb.here ? -1 : score(b.name.toLowerCase(), rest);
      if (s >= 0) out.push({ kind: "verb", key: b.name, label: b.name, icon: "branch", hint: b.isHead ? "current branch" : relTime(b.time), score: s, time: b.isHead ? Infinity : b.time, run: run(b.name, false) });
    }
    for (const b of verb.remotes ? (app.refs?.remotes ?? []).flatMap((r) => r.branches) : []) {
      const s = score(b.fullName.toLowerCase(), rest);
      if (s >= 0) out.push({ kind: "verb", key: b.fullName, label: b.fullName, icon: "remote", hint: "remote", score: s - 1, time: 0, run: run(b.fullName, true) });
    }
    return out.sort((a, b) => b.score - a.score || b.time - a.time).slice(0, rest ? 12 : 200);
  });

  const items = $derived.by(() => {
    if (asked && !asked.rest) return answers;
    const q = query.trim().toLowerCase();
    const all: (Omit<Item, "hint"> & { hint: Candidate["hint"] })[] = [];
    const hex = /^[0-9a-f]{4,40}$/.test(q);

    for (const c of COMMANDS) {
      if (c.id === "quick" || (c.repo && !app.repo)) continue;
      const k = bindings(c.id)[0];
      // Commands come first on an equal match: "compare" means the command, not CompareView.svelte.
      const s = Math.max(score(c.label.toLowerCase(), q), score(c.group.toLowerCase(), q));
      if (s >= 0) all.push({ kind: "command", key: c.id, label: c.label, hint: k ? keyLabel(k) : "", icon: commandIcon(c.id, c.group), run: c.run, ask: VERBS.find((v) => v.id === c.id), head: q ? undefined : recent.includes(c.id) ? "Recent" : c.group, score: q ? s + 200 : -order(c.id, c.group) });
    }
    for (const c of candidates) {
      // Commits and files only once something's typed (there are too many).
      if (!q && (c.kind === "commit" || c.kind === "file")) continue;
      const { texts, ...it } = c;
      let s: number;
      if (c.kind === "commit") {
        if (hex && texts[2].startsWith(q)) s = 2000;
        else s = Math.max(score(texts[0], q, true), score(texts[1], q));
      } else if (c.kind === "file") {
        // Matching the file name counts for more than matching its folder.
        const sb = score(texts[1], q);
        s = Math.max(sb < 0 ? -1 : sb + 50, score(texts[0], q, true));
      } else {
        // A repository's folder is a path too.
        s = Math.max(score(texts[0], q), texts[1] ? score(texts[1], q, true) : -1);
      }
      if (s >= 0) all.push({ ...it, score: s });
    }

    // Group by kind; within a kind, best match first.
    const out: Item[] = [];
    for (const k of ORDER) {
      const group = all.filter((i) => i.kind === k);
      group.sort((a, b) => b.score - a.score);
      const limit = q ? LIMIT[k] : k === "command" ? 100 : k === "repo" ? 6 : 0;
      out.push(...group.slice(0, limit).map((i) => ({ ...i, hint: typeof i.hint === "function" ? i.hint() : i.hint })));
    }
    // With a query, put the kind holding the single best match first.
    if (q && out.length) {
      const best = out.reduce((a, b) => (b.score > a.score ? b : a)).kind;
      return [...answers, ...out.filter((i) => i.kind === best), ...out.filter((i) => i.kind !== best)];
    }
    return [...answers, ...out];
  });

  $effect(() => {
    void query;
    active = 0;
  });

  /** What Enter does to the highlighted row. */
  const enter = $derived.by(() => {
    const it = items[active];
    if (!it) return "to run";
    if (it.kind === "verb") return asked?.verb.enter(app.headBranch ?? "HEAD") ?? "to run";
    return it.ask ? "to choose the branch" : it.kind === "branch" && it.key === app.headBranch ? "to show its history" : ENTER[it.kind];
  });

  function choose(it: Item | undefined) {
    if (!it) return;
    if (it.kind === "command") localStorage.setItem(RECENT_KEY, JSON.stringify([it.key, ...recent.filter((id) => id !== it.key)].slice(0, 5)));
    if (it.ask && (app.headBranch || !it.ask.onHead)) {
      query = `${it.ask.words[0]} `;
      input?.focus();
      return;
    }
    close();
    // Let the palette close before the action opens its own dialog or view.
    setTimeout(() => it.run(), 0);
  }

  function key(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "PageDown" || e.key === "PageUp") {
      e.preventDefault();
      const n = items.length;
      if (!n) return;
      const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : e.key === "PageDown" ? 8 : -8;
      active = e.key.startsWith("Page") ? Math.max(0, Math.min(n - 1, active + step)) : (active + step + n) % n;
      list?.querySelectorAll<HTMLElement>(".item")[active]?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter") {
      e.preventDefault();
      choose(items[active]);
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && close()}>
  <div class="palette" role="dialog" aria-modal="true" aria-label="Quick actions">
    <div class="field">
      <Icon name="search" size={15} />
      <input bind:this={input} bind:value={query} onkeydown={key} spellcheck="false"
        placeholder={app.repo ? "Search commands, branches, tags, commits, files…" : "Search commands and repositories…"}
        role="combobox" aria-expanded="true" aria-controls="qa-list" aria-activedescendant="qa-{active}" />
    </div>
    <div class="list" id="qa-list" role="listbox" bind:this={list}>
      {#each items as it, i (it.kind + it.key)}
        {#if i === 0 || items[i - 1].kind !== it.kind || items[i - 1].head !== it.head}
          <div class="group">{it.kind === "verb" ? asked?.verb.title(app.headBranch ?? "HEAD") : it.head ?? KIND_LABEL[it.kind]}</div>
        {/if}
        <button class="item" id="qa-{i}" class:on={i === active} role="option" aria-selected={i === active}
          onclick={() => choose(it)} onpointermove={() => (active = i)}>
          <Icon name={it.icon} size={14} />
          <span class="name">{it.label}</span>
          {#if it.kind === "file" || it.kind === "repo"}
            <span class="hint path"><PathText path={it.hint} /></span>
          {:else}
            <span class="hint" class:keys={it.kind === "command"}>{it.hint}</span>
          {/if}
        </button>
      {:else}
        <div class="none">{asked && !asked.rest ? "There's no other branch." : `Nothing matches “${query.trim()}”.`}</div>
      {/each}
    </div>
    <div class="foot"><span><span class="kbd">↑</span> <span class="kbd">↓</span> to choose</span><span><span class="kbd">Enter</span> {enter}</span><span><span class="kbd">Esc</span> to close</span></div>
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; z-index: 95; background: var(--backdrop); display: flex; justify-content: center; align-items: flex-start; padding-top: 10vh; }
  .palette {
    width: min(640px, calc(100vw - 32px)); background: var(--surface); border: 1px solid var(--line);
    border-radius: 12px; box-shadow: var(--shadow-pop); overflow: hidden; display: flex; flex-direction: column;
    animation: drop 0.12s ease-out;
  }
  @keyframes drop { from { translate: 0 -6px; opacity: 0; } }
  .field { display: flex; align-items: center; gap: 10px; padding: 0 14px; border-bottom: 1px solid var(--line); color: var(--ink-3); }
  .field input { border: 0; background: transparent; box-shadow: none; padding: 13px 0; font-size: calc(var(--fs) * 15); }
  .list { max-height: 56vh; overflow-y: auto; padding: 4px 6px 6px; }
  .group { padding: 8px 10px 3px; font-size: calc(var(--fs) * 12); font-weight: 700; color: var(--ink-3); }
  .item { display: flex; align-items: center; gap: 10px; width: 100%; padding: 6px 10px; border-radius: 7px; text-align: left; color: var(--ink-3); }
  .item.on { background: var(--sel); color: var(--ink-2); }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--ink); }
  .hint { font-size: calc(var(--fs) * 12); color: var(--ink-3); flex: none; max-width: 50%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .hint.path { display: flex; justify-content: flex-end; }
  .hint.keys { font-family: var(--font-mono); font-size: calc(var(--cs) * 11); }
  .none { padding: 16px; color: var(--ink-3); text-align: center; }
  .foot { display: flex; gap: 16px; padding: 7px 14px; border-top: 1px solid var(--line-soft); font-size: calc(var(--fs) * 11); color: var(--ink-3); }
</style>
