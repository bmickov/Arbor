<script lang="ts">
  import { listen } from "@tauri-apps/api/event";
  import * as act from "./lib/actions";
  import { api, type OpenRequest } from "./lib/api";
  import { IS_MAC, IS_WINDOWS } from "./lib/platform";
  import { library } from "./lib/library.svelte";
  import { nav } from "./lib/nav.svelte";
  import { app } from "./lib/state.svelte";
  import { handleKey } from "./lib/shortcuts.svelte";
  import { dialog, menu } from "./lib/ui.svelte";
  import BranchSwitcher from "./components/BranchSwitcher.svelte";
  import Lazy, { warmUp } from "./components/Lazy.svelte";
  import QuickActions from "./components/QuickActions.svelte";
  import BisectBar from "./components/BisectBar.svelte";
  import Dialog from "./components/Dialog.svelte";
  import DragGhost from "./components/DragGhost.svelte";
  import History from "./components/History.svelte";
  import Menu from "./components/Menu.svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import StashView from "./components/StashView.svelte";
  import Toasts from "./components/Toasts.svelte";
  import Toolbar from "./components/Toolbar.svelte";
  import RepoManager from "./components/RepoManager.svelte";
  import TabBar from "./components/TabBar.svelte";
  import WorkingCopy from "./components/WorkingCopy.svelte";
  import { updates } from "./lib/updates.svelte";


  // Load the library, then reopen last session's tabs (plus any folder
  // given on the command line).
  $effect(() => {
    (async () => {
      await library.ensure().catch(() => {});
      const asked = await api.startupRequest().catch(() => null);
      await app.restoreTabs(asked?.path ?? null);
      if (asked) await act.showRequest(asked);
      // `arbor` run again while this one is open asks it to show things.
      await listen<OpenRequest>("open-request", (e) => act.openRequest(e.payload));
      // Then, while nothing's happening, load the screens left out of startup.
      setTimeout(() => ("requestIdleCallback" in window ? requestIdleCallback(() => warmUp()) : warmUp()), 1500);
    })();
  });

  // Linux/BSD: make sure the dock and app menu know Arbor's name and icon
  // (adds a launcher when run from an AppImage; see Preferences → General).
  $effect(() => {
    if (IS_MAC || IS_WINDOWS) return;
    const on = app.settings.desktopEntry;
    api.desktopEntry(on).catch((e) => console.warn(e));
  });

  // Fetch open repositories in the background ("fetch automatically" preference).
  $effect(() => {
    if (!app.settings.autoFetchMinutes) return;
    const first = setTimeout(() => app.autoFetch(), 5000);
    const t = setInterval(() => app.autoFetch(), 30000);
    return () => {
      clearTimeout(first);
      clearInterval(t);
    };
  });

  // New versions: on startup (once the window has settled) and once a day
  // after, unless turned off in Preferences → Updates.
  $effect(() => {
    if (!app.settings.autoUpdate) return;
    const first = setTimeout(() => updates.auto(true), 8000);
    const t = setInterval(() => updates.auto(), 60 * 60 * 1000);
    return () => {
      clearTimeout(first);
      clearInterval(t);
    };
  });

  // Keep the status dots on background tabs reasonably fresh, also while
  // Arbor is only on screen (not focused): the dots are what you glance at.
  $effect(() => {
    const t = setInterval(() => {
      const bg = app.tabs.filter((_, i) => i !== app.active).map((t) => t.path);
      if (bg.length && !document.hidden && app.active >= 0) library.refreshSummaries(bg);
    }, 30000);
    return () => clearInterval(t);
  });

  // Pick up changes made in an editor or terminal.
  $effect(() => {
    const onFocus = () => {
      app.workdirMayHaveChanged = true;
      app.refresh();
    };
    window.addEventListener("focus", onFocus);
    // Every 4 seconds, or less often where a refresh is slow (huge working
    // trees): never more than 1/20 of the time spent refreshing. While Arbor
    // is on screen but you work elsewhere (an editor or terminal beside it),
    // half as often, so what you save or commit there shows up by itself.
    // In between, a glance finds what's most likely to change. Neither while
    // it's hidden.
    const t = setInterval(() => {
      if (document.hidden || app.busy || dialog.spec || menu.items.length) return;
      const every = Math.max(4000, app.refreshCost * 20) * (document.hasFocus() ? 1 : 2);
      if (Date.now() - app.refreshedAt >= every - 250) app.refresh();
      else app.glance();
    }, 1000);
    return () => {
      window.removeEventListener("focus", onFocus);
      clearInterval(t);
    };
  });

  // Save the session shortly after anything in it changes, and on quit.
  $effect(() => {
    JSON.stringify(app.session()); // read everything in the session so changes re-run this
    void app.settings.restoreSession;
    const t = setTimeout(() => app.saveSession(), 400);
    return () => clearTimeout(t);
  });
  $effect(() => {
    const save = () => app.saveSession();
    window.addEventListener("pagehide", save);
    window.addEventListener("beforeunload", save);
    return () => {
      window.removeEventListener("pagehide", save);
      window.removeEventListener("beforeunload", save);
    };
  });

  // Back and Forward: write down where you go, and take a mouse's side buttons.
  $effect(() => nav.note());
  function mouseNav(e: MouseEvent) {
    if (e.button !== 3 && e.button !== 4) return;
    e.preventDefault();
    if (app.repo && !dialog.spec && !app.prefs) e.button === 3 ? nav.back() : nav.forward();
  }

  function resizeSide(e: PointerEvent) {
    const move = (ev: PointerEvent) => (app.layout.sideW = Math.min(420, Math.max(180, ev.clientX)));
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", () => window.removeEventListener("pointermove", move), { once: true });
  }
</script>

<svelte:window onkeydown={handleKey} onmouseup={mouseNav} />
<!-- The UI has its own menus; suppress the browser's. -->
<svelte:document oncontextmenu={(e) => { if (!(e.target as HTMLElement).closest("input, textarea")) e.preventDefault(); }} />

<div class="window">
  <TabBar />
  {#if app.repo}
    <div class="shell" class:noside={app.layout.sidebarHidden} style:--side-w="{app.layout.sideW}px">
      <div class="top"><Toolbar /></div>
      {#if !app.layout.sidebarHidden}
        <!-- One per repository: a filter, selection or scroll position in one isn't another's. -->
        <aside>{#key app.repo.path}<Sidebar />{/key}</aside>
        <div class="resize" role="separator" aria-orientation="vertical" title="Drag to resize · double-click to reset" onpointerdown={resizeSide} ondblclick={() => (app.layout.sideW = 240)}></div>
      {/if}
      <main>
        <BisectBar />
        <div class="view">
        <!-- Remount per tab so each view restores that tab's scroll and selection. -->
        {#key app.repo.path}
          {#if app.view === "changes"}
            <WorkingCopy />
          {:else if app.view === "history"}
            <History />
          {:else if app.view === "review"}
            <Lazy name="review" />
          {:else if app.view === "reflog"}
            <Lazy name="reflog" />
          {:else if app.view === "compare"}
            <Lazy name="compare" />
          {:else if app.view === "browse"}
            <Lazy name="browse" />
          {:else}
            <StashView />
          {/if}
        {/key}
        </div>
      </main>
    </div>
    {#if app.fileHistoryPath}
      <!-- One per repository and file: nothing of another file's history or blame lingers. -->
      {#key `${app.repo.path}\n${app.fileHistoryPath}`}
        <Lazy name="fileHistory" path={app.fileHistoryPath} onclose={() => (app.fileHistoryPath = null)} />
      {/key}
    {/if}
  {:else}
    <div class="home"><RepoManager /></div>
  {/if}
</div>

{#if app.prefs}<Lazy name="prefs" />{/if}
{#if app.switcher && app.repo}<BranchSwitcher />{/if}
{#if app.pullDialog && app.repo}<Lazy name="pull" onclose={() => (app.pullDialog = null)} />{/if}
{#if app.quick}<QuickActions />{/if}
{#if app.repoSettings && app.repo}<Lazy name="repoSettings" onclose={() => (app.repoSettings = false)} />{/if}
<Menu />
<Dialog />
<Toasts />
<DragGhost />

<style>
  .window { display: flex; flex-direction: column; height: 100%; }
  .home { flex: 1; min-height: 0; }
  .shell {
    display: grid; flex: 1; min-height: 0;
    /* The sidebar gives way in a small window: at most about a fifth of
       its width, and never under 180px (its minimum when dragged). */
    grid-template-columns: clamp(180px, min(var(--side-w), 22vw), var(--side-w)) 1px 1fr;
    grid-template-rows: auto 1fr;
    grid-template-areas: "top top top" "side resize main";
  }
  .shell.noside { grid-template-columns: 0 0 1fr; }
  .top { grid-area: top; }
  aside { grid-area: side; min-height: 0; overflow: hidden; }
  .resize { grid-area: resize; background: var(--line); cursor: col-resize; position: relative; }
  .resize::after { content: ""; position: absolute; inset: 0 -3px; }
  main { grid-area: main; min-width: 0; min-height: 0; overflow: hidden; display: flex; flex-direction: column; }
  .view { flex: 1; min-height: 0; position: relative; }
</style>
