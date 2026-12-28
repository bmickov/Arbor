<script lang="ts">
  import { keyText, shortPath } from "../lib/platform";
  import { open as pickFolder } from "@tauri-apps/plugin-dialog";
  import * as act from "../lib/actions";
  import { library } from "../lib/library.svelte";
  import { nav } from "../lib/nav.svelte";
  import { app } from "../lib/state.svelte";
  import { clock } from "../lib/clock.svelte";
  import { menu, type MenuItem } from "../lib/ui.svelte";
  import Icon from "./Icon.svelte";

  const st = $derived(app.status);
  // Buttons that can only fail are disabled, with the reason as their tooltip.
  const noRemote = $derived(!!app.refs && app.refs.remotes.length === 0);
  const unborn = $derived(!!st && !st.head);
  const midOperation = $derived(!!st && st.state !== "clean");
  // Right-click on Pull: the upstream either way, or any other remote branch.
  function pullMenu() {
    const up = st?.upstream;
    const other = app.settings.pullRebase ? { rebase: false, label: "with merge" } : { rebase: true, label: "with rebase" };
    return [
      { label: up ? `Pull from ${up}` : "Pull", hint: "Ctrl+Shift+Down", disabled: !up, action: () => act.pull() },
      { label: up ? `Pull from ${up} ${other.label}` : `Pull ${other.label}`, disabled: !up, action: () => act.pull({ rebase: other.rebase }) },
      { separator: true },
      { label: "Pull from another branch…", hint: "Ctrl+Shift+L", action: () => (app.pullDialog = { from: "" }) },
    ];
  }
  const stashItems = (): MenuItem[] => [
    { label: "Stash changes…", hint: "Ctrl+Shift+S", action: () => act.stashChanges() },
    { label: "Save a snapshot…", hint: "keeps your changes", action: () => act.snapshot() },
  ];
  /** The ▾ beside a button: its menu, under the pair of them. */
  async function dropdown(e: MouseEvent, items: MenuItem[] | null | Promise<MenuItem[] | null>, title: string | null = null) {
    const group = (e.currentTarget as HTMLElement).closest(".split") as HTMLElement;
    const list = await items;
    if (!list) return;
    const r = group.getBoundingClientRect();
    menu.under(r, list, title);
  }
  /** Right-click on Back or Forward: the places themselves. */
  function places(e: MouseEvent, dir: -1 | 1) {
    e.preventDefault();
    const items = nav.menu(dir);
    if (items.length) menu.under((e.currentTarget as HTMLElement).getBoundingClientRect(), items, dir < 0 ? "Back to" : "Forward to");
  }
  const nothingToStash = $derived(!!st && !st.staged.length && !st.unstaged.length);
  const remoteOff = $derived(!!app.busy || !st?.branch || noRemote || unborn);
  const stashOff = $derived(!!app.busy || unborn || midOperation || nothingToStash);
  const undoOff = $derived(!!app.busy || !app.undoTop);
  const undoMenuOff = $derived(!!app.busy || !(app.undoTop || app.redoTop));
  const NO_REMOTE = "This repository has no remotes yet. Add one with + next to Remotes in the sidebar.";
  const NO_COMMIT = "Make a first commit first.";

  function repoMenu(e: MouseEvent) {
    const recent = [...library.repos]
      .filter((r) => r.path !== app.path && r.opened)
      .sort((a, b) => b.opened - a.opened)
      .slice(0, 8);
    const items: MenuItem[] = [
      { label: "All repositories", hint: "Ctrl+T", action: () => app.switchTo(-1) },
      { label: "Open repository…", action: async () => {
        const d = await pickFolder({ directory: true });
        if (typeof d === "string") app.open(d);
      } },
      ...(recent.length ? [{ separator: true } as MenuItem] : []),
      ...recent.map((r) => ({ label: r.name, hint: shortPath(r.path), action: () => app.open(r.path) })),
      { separator: true },
      { label: act.openLabel("repository"), hint: "Ctrl+Alt+E", action: () => act.openInEditor() },
      { label: "Show in file manager", action: () => act.openOutside(app.path) },
      { label: "Open terminal here", action: () => act.openTerminal(app.path) },
      { label: "Add remote…", action: act.addRemote },
      { label: "Repository settings…", action: () => (app.repoSettings = true) },
      ...act.repoHostItems(),
      { separator: true },
      { label: "Apply patch…", action: act.applyPatch },
      { label: "Save changes as patch…", action: act.saveChangesPatch },
      { separator: true },
      { label: "Close tab", hint: "Ctrl+W", action: () => app.closeTab(app.active) },
    ];
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu.under(r, items);
  }

  function branchMenu(e: MouseEvent) {
    const locals = app.refs?.local ?? [];
    // Remote branches no local branch tracks yet: checking one out creates it, tracking the remote one.
    const tracked = new Set(locals.map((b) => b.upstream).filter(Boolean));
    const remote = (app.refs?.remotes ?? []).flatMap((r) => r.branches).filter((b) => !tracked.has(b.fullName));
    const MAX = 12;
    const items: MenuItem[] = [
      { label: "New branch…", hint: "Ctrl+B", action: () => act.newBranch() },
      { label: "Find a branch…", hint: "Ctrl+P", action: () => (app.switcher = true) },
      { separator: true },
      ...locals.slice(0, MAX).map((b) => ({ label: b.name, hint: b.isHead ? "current" : undefined, disabled: b.isHead, action: () => act.checkout(b.name) })),
      ...(locals.length > MAX ? [{ label: `${locals.length - MAX} more…`, action: () => (app.switcher = true) }] : []),
      ...(remote.length ? [{ separator: true } as MenuItem] : []),
      ...remote.slice(0, MAX).map((b) => ({ label: b.fullName, hint: "remote", action: () => act.checkoutRemote(b.fullName) })),
      ...(remote.length > MAX ? [{ label: `${remote.length - MAX} more remote branches…`, action: () => (app.switcher = true) }] : []),
    ];
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu.under(r, items, "Switch branch");
  }

  // "Fetched 3 min ago" for the Fetch button's tooltip, kept current by the clock.
  const fetchedAgo = $derived.by(() => {
    const t = app.lastFetched[app.path];
    if (!t) return "";
    const m = Math.round((clock.now - t) / 60000);
    return m < 1 ? " · fetched just now" : ` · fetched ${m} min ago`;
  });

  const undoTitle = $derived(app.undoTop ? `Undo “${app.undoTop.label}”${keyText(" (Ctrl+Z)")}` : "Nothing to undo");
</script>

<header class="bar">
  <div class="left">
    <div class="nav">
      <button onclick={nav.back} oncontextmenu={(e) => places(e, -1)} disabled={!nav.canBack} title={keyText("Back (Alt+Left)")} aria-label="Back"><Icon name="back" size={15} /></button>
      <button onclick={nav.forward} oncontextmenu={(e) => places(e, 1)} disabled={!nav.canForward} title={keyText("Forward (Alt+Right)")} aria-label="Forward"><Icon name="forward" size={15} /></button>
    </div>
    <button class="repo" onclick={repoMenu} title={app.path}>
      <span class="repo-name">{app.repo?.name}</span>
      <Icon name="down" size={12} />
    </button>
    <span class="slash">/</span>
    <button class="branch" onclick={branchMenu} title="Switch branch">
      <Icon name="branch" size={14} />
      {#if st?.detached}
        <span class="detached">detached at {st.head?.slice(0, 7)}</span>
      {:else}
        <span>{st?.branch ?? "…"}</span>
      {/if}
      <Icon name="down" size={12} />
    </button>
  </div>

  <div class="center">
    <button class="tool" onclick={() => act.fetchAll()} disabled={!!app.busy || noRemote} title={noRemote ? NO_REMOTE : `Fetch from all remotes${fetchedAgo}`}>
      <Icon name="fetch" /><span>Fetch</span>
    </button>
    <div class="split" class:off={remoteOff}>
      <button class="tool" onclick={() => act.pull()} disabled={remoteOff}
        title={noRemote ? NO_REMOTE : unborn ? NO_COMMIT : !st?.branch ? "Check out a branch to pull into it" : st?.upstream ? `Pull from ${st.upstream}` : "Choose a remote branch to pull from"}
        oncontextmenu={(e) => menu.fromEvent(e, pullMenu())}>
        <Icon name="pull" /><span>Pull</span>
        {#if st?.behind}<b class="count">{st.behind}</b>{/if}
      </button>
      <button class="more" onclick={(e) => dropdown(e, pullMenu())} disabled={remoteOff} aria-label="More ways to pull" title="Pull with the other mode, or from another branch"><Icon name="down" size={10} /></button>
    </div>
    <div class="split" class:off={remoteOff}>
      <button class="tool" onclick={() => act.push()} disabled={remoteOff} title={noRemote ? NO_REMOTE : unborn ? NO_COMMIT : st?.upstream ? `Push to ${st.upstream}` : "Push and track a new remote branch"}
        oncontextmenu={(e) => menu.fromEvent(e, act.pushItems())}>
        <Icon name="push" /><span>Push</span>
        {#if st?.ahead}<b class="count">{st.ahead}</b>{/if}
      </button>
      <button class="more" onclick={(e) => dropdown(e, act.pushItems())} disabled={remoteOff} aria-label="More ways to push" title="Push to another branch, force push, or push tags"><Icon name="down" size={10} /></button>
    </div>
    <button class="tool" onclick={act.sync} disabled={remoteOff} title={noRemote ? NO_REMOTE : unborn ? NO_COMMIT : keyText(st?.upstream ? `Pull from ${st.upstream}, then push (Ctrl+Shift+Y)` : "Push and track a new remote branch (Ctrl+Shift+Y)")}>
      <Icon name="sync" /><span>Sync</span>
    </button>
    <span class="gap"></span>
    <div class="split" class:off={stashOff}>
      <button class="tool" onclick={() => act.stashChanges()} disabled={stashOff}
        title={unborn ? NO_COMMIT : midOperation ? "Finish or abort the merge, rebase or cherry-pick in progress first." : nothingToStash ? "Nothing to stash: the working copy is clean" : "Stash your changes"}
        oncontextmenu={(e) => menu.fromEvent(e, stashItems())}>
        <Icon name="stash" /><span>Stash</span>
      </button>
      <button class="more" onclick={(e) => dropdown(e, stashItems())} disabled={stashOff} aria-label="More ways to stash" title="Stash, or save a snapshot that keeps your changes"><Icon name="down" size={10} /></button>
    </div>
    <button class="tool" onclick={(e) => act.flowMenu(e)} disabled={!!app.busy} title="Git-flow: start and finish features, releases and hotfixes">
      <Icon name="flow" /><span>Git-flow</span>
    </button>
    <div class="split" class:off={undoMenuOff}>
      <button class="tool" onclick={() => app.undo()} oncontextmenu={(e) => act.undoMenu(e)} data-undo disabled={undoOff} title={undoTitle}>
        <Icon name="undo" /><span>Undo</span>
      </button>
      <button class="more" onclick={(e) => dropdown(e, act.undoItems(), "Undo history")} disabled={undoMenuOff} aria-label="Undo history" title="Redo, or undo several actions at once"><Icon name="down" size={10} /></button>
    </div>
  </div>

  <div class="right">
    {#if app.busy}
      <span class="busy" role="status"><span class="spinner"></span><span class="what">{app.busy}{app.progress ? ` · ${app.progress}` : "…"}</span>
        {#if app.stoppable}<button class="stop" onclick={() => app.stopTransfer()} title="Stop" aria-label="Stop"><Icon name="x" size={12} /></button>{/if}
      </span>
    {/if}
    <button class="icon" onclick={() => app.refresh(true)} title={keyText("Refresh (Ctrl+R)")} aria-label="Refresh"><Icon name="refresh" /></button>
    <button class="icon" onclick={() => (app.prefs = "general")} title={keyText("Preferences (Ctrl+,)")} aria-label="Preferences"><Icon name="settings" /></button>
  </div>
</header>

<style>
  .bar {
    display: grid; grid-template-columns: 1fr auto 1fr; align-items: center; gap: 12px;
    height: 48px; padding: 0 10px; background: var(--bg); border-bottom: 1px solid var(--line);
  }
  .left { display: flex; align-items: center; gap: 2px; min-width: 0; }
  /* The buttons sit in the middle, but move over rather than cut the names
     short while there's room on their other side. */
  @media (min-width: 900px) { .left { min-width: max-content; } }
  .nav { display: flex; flex: none; margin: 0 4px 0 -2px; }
  .nav button { display: grid; place-items: center; width: 26px; height: 28px; border-radius: var(--radius); color: var(--ink-2); }
  .nav button:hover:not(:disabled) { background: var(--surface-3); color: var(--ink); }
  .nav button:disabled { opacity: 0.35; }
  .repo, .branch {
    display: inline-flex; align-items: center; gap: 6px; height: 30px; padding: 0 8px;
    border-radius: var(--radius); min-width: 0;
  }
  .repo:hover, .branch:hover { background: var(--surface-3); }
  .repo-name { max-width: clamp(110px, 12vw, 260px); font-weight: 700; font-size: calc(var(--fs) * 14); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .branch { color: var(--ink-2); font-weight: 600; }
  .branch span { max-width: clamp(110px, 15vw, 320px); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .detached { color: var(--warn); }
  .slash { color: var(--ink-3); }

  .center { display: flex; align-items: center; gap: 2px; }
  .gap { width: 14px; }
  .tool {
    position: relative; display: flex; flex-direction: column; align-items: center; gap: 1px;
    min-width: 52px; padding: 4px 8px 3px; border-radius: var(--radius); color: var(--ink-2);
  }
  .tool span { font-size: calc(var(--fs) * 11); font-weight: 600; }
  .tool:hover:not(:disabled) { background: var(--surface-3); color: var(--ink); }
  /* A button with a menu: the ▾ beside it opens the menu (right-click does too).
     Hovering either half lights both, with a hairline between them. */
  .split { position: relative; display: flex; align-items: stretch; border-radius: var(--radius); }
  /* Tight: the ▾ sits just past the label, on its line, where the count on
     the icon's corner can't cover it. */
  .split .tool { min-width: 0; padding: 4px 1px 3px 8px; border-radius: var(--radius) 0 0 var(--radius); }
  .more {
    display: grid; place-items: end center; width: 13px; padding: 0 2px calc(var(--fs) * 8 - 3px) 0; box-sizing: content-box;
    border-radius: 0 var(--radius) var(--radius) 0; color: var(--ink-3);
  }
  .split:not(.off):hover { background: var(--surface-3); }
  .more:hover:not(:disabled) { color: var(--ink); }
  .more:disabled { opacity: 0.45; }
  /* The count sits on the icon's top-right corner, cut out of it by a ring
     of the toolbar's colour, as badges do in Tower or Xcode. */
  .count {
    position: absolute; top: 0; left: calc(50% + 4px); min-width: 15px; height: 15px; padding: 0 4px; box-sizing: border-box;
    border-radius: 8px; font-size: 9.5px; font-weight: 700; line-height: 15px; text-align: center; font-variant-numeric: tabular-nums;
    background: var(--accent); color: var(--accent-ink); box-shadow: 0 0 0 2px var(--bg);
  }
  .tool:hover:not(:disabled) .count, .split:not(.off):hover .count { box-shadow: 0 0 0 2px var(--surface-3); }
  /* In a split button the icon centres on the main half, which is narrower. */
  .split .tool .count { left: calc(50% + 7px); }

  .right { display: flex; justify-content: flex-end; align-items: center; gap: 4px; min-width: 0; }
  .icon { display: grid; place-items: center; width: 30px; height: 30px; border-radius: var(--radius); color: var(--ink-2); }
  .icon:hover { background: var(--surface-3); color: var(--ink); }
  .busy {
    display: inline-flex; align-items: center; gap: 8px; color: var(--ink-2); font-size: calc(var(--fs) * 12);
    white-space: nowrap; min-width: 0; margin-right: 6px; font-variant-numeric: tabular-nums;
  }
  .what { overflow: hidden; text-overflow: ellipsis; }
  .stop { display: grid; place-items: center; flex: none; width: 20px; height: 20px; margin-left: -4px; border-radius: 5px; color: var(--ink-3); }
  .stop:hover { background: var(--surface-3); color: var(--ink); }
</style>
