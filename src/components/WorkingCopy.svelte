<script lang="ts">
  import * as act from "../lib/actions";
  import { api, type FileDiff, type FileEntry, type Selection } from "../lib/api";
  import { basename, dirname } from "../lib/format";
  import { treeRows } from "../lib/filetree";
  import { keyText } from "../lib/platform";
  import { arrows, neighbour, pathFilter, range } from "../lib/rows";
  import { app, plainError } from "../lib/state.svelte";
  import { dialog, menu, toasts } from "../lib/ui.svelte";
  import { tick, untrack } from "svelte";
  import Composer from "./Composer.svelte";
  import ConflictView from "./ConflictView.svelte";
  import DiffView from "./DiffView.svelte";
  import DiffOptions from "./DiffOptions.svelte";
  import PathText from "./PathText.svelte";
  import FileList from "./FileList.svelte";
  import Icon from "./Icon.svelte";
  import Splitter from "./Splitter.svelte";

  type Area = "staged" | "unstaged" | "conflicted";
  const st = $derived(app.status);
  let selStaged = $state<Set<string>>(new Set());
  let selUnstaged = $state<Set<string>>(new Set());
  let diff = $state.raw<FileDiff | null>(null);
  // Which file the shown diff belongs to, so a slow (huge) diff shows as loading.
  let diffKey = $state("");
  let loading = $state(false);

  // Ctrl+F: only the files whose path has what you type.
  let filterOpen = $state(false);
  let filterText = $state("");
  let filterBox = $state<HTMLInputElement>();
  const wanted = $derived(filterOpen ? pathFilter(filterText) : null);
  const unstaged = $derived((wanted ? st?.unstaged.filter((f) => wanted(f.path)) : st?.unstaged) ?? []);
  const staged = $derived((wanted ? st?.staged.filter((f) => wanted(f.path)) : st?.staged) ?? []);
  const conflicted = $derived(st?.conflicted ?? []);
  const count = (shown: number, all: number | undefined) => (wanted ? `${shown} of ${all ?? 0}` : `${all ?? 0}`);
  let seenFilter = app.focusFilter;
  $effect(() => {
    if (app.focusFilter === seenFilter) return;
    seenFilter = app.focusFilter;
    openFilter();
  });
  function openFilter() {
    filterOpen = true;
    tick().then(() => filterBox?.select());
  }
  function closeFilter() {
    filterOpen = false;
    filterText = "";
  }

  /** The files of a list in the order they're shown. */
  function orderOf(files: FileEntry[]): string[] {
    if (!app.settings.fileTree) return files.map((f) => f.path);
    return treeRows(files, (f) => f.path, new Set()).flatMap((r) => (r.kind === "file" ? [r.item.path] : []));
  }

  // Keep the selection pointing at something sensible after every refresh.
  // A file that has left its list (staged, discarded, resolved) passes it on
  // to the next one there, so you can go through a list with the keyboard.
  let shownBefore: Record<Area, string[]> = { staged: [], unstaged: [], conflicted: [] };
  $effect(() => {
    const now = { staged: orderOf(staged), unstaged: orderOf(unstaged), conflicted: conflicted.map((f) => f.path) };
    if (st) untrack(() => settle(now));
  });
  function settle(now: Record<Area, string[]>) {
    const before = shownBefore;
    shownBefore = now;
    const has = { staged: new Set(now.staged), unstaged: new Set(now.unstaged), conflicted: new Set(now.conflicted) };
    const prune = (sel: Set<string>, area: Area) => ([...sel].every((p) => has[area].has(p)) ? sel : new Set([...sel].filter((p) => has[area].has(p))));
    selStaged = prune(selStaged, "staged");
    selUnstaged = prune(selUnstaged, "unstaged");
    const cur = app.selectedFile;
    if (cur && has[cur.area].has(cur.path)) return;
    const next = cur && neighbour(before[cur.area], cur.path, (p) => has[cur.area].has(p));
    const areas: Area[] = ["conflicted", "unstaged", "staged"];
    const moved = cur && areas.find((a) => has[a].has(cur.path));
    const first = areas.find((a) => now[a].length);
    const to = next ? { path: next, area: cur.area } : moved ? { path: cur.path, area: moved } : first ? { path: now[first][0], area: first } : null;
    app.selectedFile = to;
    if (!to) return;
    if (to.area === "staged") selStaged = new Set([to.path]);
    if (to.area === "unstaged") selUnstaged = new Set([to.path]);
    // The row that had the keyboard is gone: its successor gets it.
    if (inList) {
      tick().then(() => {
        if (document.activeElement && document.activeElement !== document.body) return;
        filesEl?.querySelector<HTMLElement>(`[data-area="${to.area}"] [data-path="${CSS.escape(to.path)}"]`)?.focus({ preventScroll: false });
      });
    }
  }
  // Whether the keyboard was last used in the lists.
  let filesEl = $state<HTMLElement>();
  let inList = false;
  $effect(() => {
    const on = (e: FocusEvent) => (inList = !!filesEl?.contains(e.target as Node));
    document.addEventListener("focusin", on);
    return () => document.removeEventListener("focusin", on);
  });

  let asked = 0;
  $effect(() => {
    const sel = app.selectedFile;
    void app.version;
    const ask = ++asked;
    // Conflicted files show the conflict wizard, not a diff.
    if (!sel || sel.area === "conflicted") {
      diff = null;
      loading = false;
      return;
    }
    if (sel.area === "staged") selStaged = untrack(() => selStaged).has(sel.path) ? untrack(() => selStaged) : new Set([sel.path]);
    else selUnstaged = untrack(() => selUnstaged).has(sel.path) ? untrack(() => selUnstaged) : new Set([sel.path]);
    const entry = st?.staged.find((f) => f.path === sel.path);
    const settings = app.diffSettingsFor(`${app.path}|${sel.area}|${sel.path}`);
    loading = true;
    const req = sel.area === "staged"
      ? api.diffStaged(app.path, sel.path, entry?.oldPath ?? null, settings)
      : api.diffUnstaged(app.path, sel.path, settings);
    // Only the last request counts: an earlier one can take longer.
    req.then((d) => {
      if (ask !== asked) return;
      diff = d;
      diffKey = `${sel.area}:${sel.path}`;
    }).catch((e) => {
      if (ask !== asked) return;
      diffKey = `${sel.area}:${sel.path}`;
      toasts.push("error", plainError(e));
    }).finally(() => ask === asked && (loading = false));
  });

  // Where a range (Shift+click, Shift+arrows) starts.
  let anchor: { area: Area; path: string } | null = null;
  function select(area: "staged" | "unstaged", path: string, e: MouseEvent | KeyboardEvent, order: string[]) {
    let set = new Set(area === "staged" ? selStaged : selUnstaged);
    let show = path;
    if ((e.ctrlKey || e.metaKey) && !(e instanceof KeyboardEvent)) {
      if (set.has(path) && set.size > 1) {
        set.delete(path);
        // Taken out: show another one of those still chosen.
        show = [...set].at(-1)!;
      } else set.add(path);
      anchor = { area, path };
    } else if (e.shiftKey) {
      const from = anchor?.area === area && order.includes(anchor.path) ? anchor.path : app.selectedFile?.area === area ? app.selectedFile.path : path;
      anchor = { area, path: from };
      set = new Set(range(order, from, path));
    } else {
      set = new Set([path]);
      anchor = { area, path };
    }
    selStaged = area === "staged" ? set : new Set();
    selUnstaged = area === "unstaged" ? set : new Set();
    app.selectedFile = { path: show, area };
  }
  function selectAll(area: "staged" | "unstaged", order: string[]) {
    if (!order.length) return;
    const cur = app.selectedFile;
    selStaged = area === "staged" ? new Set(order) : new Set();
    selUnstaged = area === "unstaged" ? new Set(order) : new Set();
    if (cur?.area !== area || !order.includes(cur.path)) app.selectedFile = { path: order[0], area };
  }

  const undoAction = { label: "Undo", run: () => app.undo() };

  function withRenames(paths: string[]): string[] {
    const out = new Set(paths);
    for (const f of st?.staged ?? []) if (out.has(f.path) && f.oldPath) out.add(f.oldPath);
    return [...out];
  }

  const stage = (paths: string[]) => app.act("Staging", () => api.stageFiles(app.path, paths));

  /** Staging a conflicted file marks it resolved: not with markers still in it, unless you say so. */
  async function markResolved(paths: string[]) {
    const left = await api.filesWithMarkers(app.path, paths).catch(() => []);
    if (left.length) {
      const one = left.length === 1;
      const ok = await dialog.confirm(
        one ? `${basename(left[0])} still has conflict markers` : `${left.length} files still have conflict markers`,
        `${one ? "It still has" : "They still have"} <<<<<<< and >>>>>>> lines. Marking ${one ? "it" : "them"} resolved stages the markers too, and they'd be committed. Pick Mine or Theirs, or edit the file, first.`,
        "Mark resolved anyway",
        true,
      );
      if (!ok) return;
    }
    await stage(paths);
  }

  const unstage = (paths: string[]) => app.act("Unstaging", () => api.unstageFiles(app.path, withRenames(paths)));
  // The Undo toast only once it worked: a failed discard already showed its error.
  async function discard(paths: string[]) {
    if (await done(app.run("Discarding", () => api.discardFiles(app.path, paths))))
      toasts.push("info", `Discarded changes to ${paths.length === 1 ? basename(paths[0]) : `${paths.length} files`}.`, undoAction);
  }
  const done = (p: Promise<unknown>) => p.then(() => true, () => false);

  async function lineAction(a: "stage" | "unstage" | "discard", sel: Selection[]) {
    const f = app.selectedFile;
    if (!f || !diff) return;
    const s = app.diffSettings;
    const seen = diff.stamp;
    const old = st?.staged.find((x) => x.path === f.path)?.oldPath ?? null;
    const label = { stage: "Staging", unstage: "Unstaging", discard: "Discarding" }[a];
    try {
      await app.run(label, (_c, at) =>
        a === "stage" ? api.stageLines(at!, f.path, sel, s, seen)
        : a === "unstage" ? api.unstageLines(at!, f.path, old, sel, s, seen)
        : api.discardLines(at!, f.path, sel, s, seen), { quiet: true });
      if (a === "discard") toasts.push("info", "Discarded the selected lines.", undoAction);
    } catch (e) {
      // Saved again in an editor since it was shown: the new diff is on its way.
      const stale = String(e).startsWith("STALE:");
      if (stale) app.version++;
      toasts.push(stale ? "info" : "error", plainError(e));
    }
  }

  function fileMenu(e: MouseEvent, area: "staged" | "unstaged" | "conflicted", path: string) {
    const set = area === "staged" ? selStaged : area === "unstaged" ? selUnstaged : new Set<string>();
    const paths = set.has(path) ? [...set] : [path];
    if (!set.has(path) && area !== "conflicted") {
      selStaged = area === "staged" ? new Set([path]) : new Set();
      selUnstaged = area === "unstaged" ? new Set([path]) : new Set();
      app.selectedFile = { path, area };
    }
    const one = paths.length === 1;
    const label = one ? basename(path) : `${paths.length} files`;
    const full = `${app.path}/${path}`;
    const untracked = st?.unstaged.find((f) => f.path === path)?.status === "untracked";
    menu.fromEvent(e, [
      area === "staged"
        ? { label: `Unstage ${label}`, action: () => unstage(paths) }
        : { label: `Stage ${label}`, action: () => stage(paths) },
      ...(area === "unstaged" ? [{ label: `Discard changes to ${label}`, danger: true, action: () => discard(paths) }] : []),
      ...(area !== "conflicted" ? [{ label: `Stash ${label}…`, hint: "only these", action: () => act.stashChanges(paths) }] : []),
      { separator: true },
      { label: act.openLabel(), disabled: !one, action: () => act.openInEditor(path) },
      { label: "Show in folder", disabled: !one, action: () => act.openOutside(full.replace(/\/[^/]+$/, "")) },
      { label: "File history & blame", disabled: !one || untracked, action: () => (app.fileHistoryPath = path) },
      ...(area === "conflicted"
        ? [{ label: "Open in merge tool", action: () => act.openMergeTool(path) }]
        : [{ label: "Open in diff tool", disabled: !one || untracked, action: () => act.openDiffTool(path, area) }]),
      ...(app.lfs?.used && one && !untracked ? [{ label: "Lock file", hint: "Git LFS", action: () => act.lfsLock(path) }, { label: "Unlock file", action: () => act.lfsLock(path, true) }] : []),
      ...(one && /\.[^/.]+$/.test(path) && app.lfs?.installed ? [{ label: `Track *${path.slice(path.lastIndexOf("."))} with LFS`, action: () => act.lfsTrack(`*${path.slice(path.lastIndexOf("."))}`) }] : []),
      { separator: true },
      ...(one ? act.ignoreItems(path) : []),
      ...(!untracked && area !== "conflicted" && st?.unstaged.find((f) => f.path === path)?.status !== "deleted"
        ? [{ label: one ? "Stop tracking" : `Stop tracking ${label}`, hint: "keeps the file", action: () => act.untrack(paths) }]
        : []),
      { separator: true },
      { label: "Copy path", action: () => navigator.clipboard.writeText(paths.join("\n")) },
    ], label);
  }

  const entry = $derived(
    app.selectedFile
      ? (app.selectedFile.area === "staged" ? st?.staged : app.selectedFile.area === "unstaged" ? st?.unstaged : st?.conflicted)?.find((f) => f.path === app.selectedFile!.path)
      : undefined,
  );
  /** What the buttons above the diff act on: the file shown, or all the chosen ones. */
  const chosen = $derived.by(() => {
    const f = app.selectedFile;
    if (!f || f.area === "conflicted") return [];
    const set = f.area === "staged" ? selStaged : selUnstaged;
    return set.has(f.path) && set.size > 1 ? [...set] : [f.path];
  });
  const files = $derived(chosen.length > 1 ? `${chosen.length} files` : "file");
  const merging = $derived(st?.state === "merge" || st?.state === "squash" || st?.state === "cherrypick" || st?.state === "revert");
  const stateLabel = $derived(st?.state === "merge" ? "Merge" : st?.state === "squash" ? "Squash merge" : st?.state === "cherrypick" ? "Cherry-pick" : st?.state === "revert" ? "Revert" : st?.state === "rebase" ? "Rebase" : "");

  async function abortMerge() {
    await app.act("Aborting", () => api.abortMerge(app.path), { success: `${stateLabel} aborted.` });
  }
</script>

<div class="wc" style:--left-w="{app.size('wc.left', 330)}px">
  <div class="left">
    {#if st && st.state !== "clean"}
      <div class="banner">
        <Icon name="warning" />
        <div>
          {#if st.pausedRebase}
            {@const p = st.pausedRebase}
            <b>{p.label}: paused at {p.step} of {p.total}</b>
            <span><span class="mono">{p.commit}</span> “{p.summary}” {st.conflicted.length ? `conflicts in ${st.conflicted.length} file${st.conflicted.length === 1 ? ". Resolve it" : "s. Resolve them"}, then Continue.` : "is resolved. Continue to commit it and replay the rest."}</span>
            <div class="rbtns">
              <button class="btn small primary" disabled={!!st.conflicted.length || !!app.busy} onclick={act.rebaseContinue} title={st.conflicted.length ? "Resolve the conflicts first" : "Commit this step and carry on"}>Continue</button>
              <button class="btn small" disabled={!!app.busy} onclick={act.rebaseSkip} title="Leave this commit out">Skip commit</button>
              <button class="btn small" disabled={!!app.busy} onclick={act.rebaseAbort} title="Go back to how everything was before the rebase">Abort</button>
            </div>
          {:else if st.state === "rebase"}
            <b>A rebase is in progress</b>
            <span>It was started outside Arbor. Finish it with <span class="mono">git rebase --continue</span> or <span class="mono">--abort</span>.</span>
          {:else}
            <b>{stateLabel} in progress</b>
            <span>{st.conflicted.length ? `Resolve ${st.conflicted.length} conflicted file${st.conflicted.length === 1 ? "" : "s"}, then commit.` : st.state === "squash" ? "The branch's changes are staged as one. Commit to finish." : "All conflicts are resolved. Commit to finish."}</span>
          {/if}
        </div>
        {#if merging}<button class="btn small" onclick={abortMerge} title={st.state === "squash" ? "Unstage the squashed changes and put everything back" : null}>Abort</button>{/if}
      </div>
    {/if}

    {#if filterOpen}
      <div class="filter">
        <Icon name="search" size={13} />
        <input bind:this={filterBox} bind:value={filterText} placeholder="Filter changed files" aria-label="Filter changed files" spellcheck="false"
          onkeydown={(e) => {
            if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); closeFilter(); }
            if (e.key === "ArrowDown") { e.preventDefault(); filesEl?.querySelector<HTMLElement>("[data-path]")?.focus(); }
          }} />
        <button onclick={closeFilter} aria-label="Close the filter" title="Close (Esc)"><Icon name="x" size={12} /></button>
      </div>
    {/if}
    <div class="scroll" bind:this={filesEl}>
      {#if st?.conflicted.length}
        <section data-area="conflicted">
          <header><h3 class="conf">Conflicts</h3><span class="n">{st.conflicted.length}</span></header>
          <div class="files" role="listbox" aria-label="Conflicted files" use:arrows={".cfile"}>
            {#each st.conflicted as f (f.path)}
              {@const on = app.selectedFile?.path === f.path && app.selectedFile.area === "conflicted"}
              <div class="cfile" class:sel={on} data-path={f.path}
                role="option" aria-selected={on} tabindex="0"
                onclick={() => (app.selectedFile = { path: f.path, area: "conflicted" })}
                onkeydown={(e) => e.key === "Enter" && (app.selectedFile = { path: f.path, area: "conflicted" })}
                oncontextmenu={(e) => fileMenu(e, "conflicted", f.path)}>
                <span class="name" title={f.path}><b>{basename(f.path)}</b><span class="dir">{dirname(f.path)}</span></span>
                <button class="btn small" title="Keep the version from your branch" onclick={() => app.act("Resolving", () => api.resolveConflict(app.path, f.path, "ours"))}>Mine</button>
                <button class="btn small" title="Keep the version being merged in" onclick={() => app.act("Resolving", () => api.resolveConflict(app.path, f.path, "theirs"))}>Theirs</button>
                <button class="btn small" title="Stage the file as it is now in your editor" onclick={() => markResolved([f.path])}>Resolved</button>
              </div>
            {/each}
          </div>
        </section>
      {/if}

      <section data-area="unstaged">
        <header>
          <h3>Unstaged</h3><span class="n">{count(unstaged.length, st?.unstaged.length)}</span>
          <span class="sp"></span>
          <button class="viewtoggle" class:on={filterOpen} onclick={() => (filterOpen ? closeFilter() : openFilter())}
            title={keyText("Filter changed files (Ctrl+F)")} aria-label="Filter changed files" aria-pressed={filterOpen}>
            <Icon name="search" size={13} />
          </button>
          <button class="viewtoggle" onclick={() => { app.settings.fileTree = !app.settings.fileTree; app.saveSettings(); }}
            title={app.settings.fileTree ? "Show as a list" : "Show as a folder tree"} aria-label={app.settings.fileTree ? "Show as a list" : "Show as a folder tree"}>
            <Icon name={app.settings.fileTree ? "file" : "folder"} size={13} />
          </button>
          {#if unstaged.length}
            {#if wanted}<button class="link" onclick={() => stage(unstaged.map((f) => f.path))} title="Stage the files shown">Stage shown</button>
            {:else}<button class="link" onclick={act.stageAll}>Stage all</button>{/if}
          {/if}
        </header>
        {#if st}
          <FileList files={unstaged} area="unstaged" filtered={!!wanted} selected={app.selectedFile?.area === "unstaged" ? selUnstaged : new Set()}
            onselect={(p, e, order) => select("unstaged", p, e, order)} onselectall={(order) => selectAll("unstaged", order)} ontoggle={stage} oncontext={(e, p) => fileMenu(e, "unstaged", p)} ondropfiles={unstage} />
        {/if}
      </section>

      <section data-area="staged">
        <header>
          <h3>Staged</h3><span class="n">{count(staged.length, st?.staged.length)}</span>
          <span class="sp"></span>
          {#if staged.length}
            {#if wanted}<button class="link" onclick={() => unstage(staged.map((f) => f.path))} title="Unstage the files shown">Unstage shown</button>
            {:else}<button class="link" onclick={() => app.act("Unstaging", () => api.unstageAll(app.path))}>Unstage all</button>{/if}
          {/if}
        </header>
        {#if st}
          <FileList files={staged} area="staged" filtered={!!wanted} selected={app.selectedFile?.area === "staged" ? selStaged : new Set()}
            onselect={(p, e, order) => select("staged", p, e, order)} onselectall={(order) => selectAll("staged", order)} ontoggle={unstage} oncontext={(e, p) => fileMenu(e, "staged", p)} ondropfiles={stage} />
        {/if}
      </section>
    </div>

    <Splitter id="wc.composer" axis="y" after min={150} keep={120} />
    {#if app.layout.sizes["wc.composer"] != null}
      <div class="composer-box" style:height="{app.layout.sizes['wc.composer']}px"><Composer /></div>
    {:else}
      <Composer />
    {/if}
  </div>

  <Splitter id="wc.left" min={240} keep={360} />
  <div class="right">
    {#if app.selectedFile && entry}
      <div class="fhead">
        <div class="ftitle">
          <span class="path">
            {#if entry.oldPath}<span class="was"><PathText path={entry.oldPath} /></span><span class="faint">→</span>{/if}
            <PathText path={entry.path} />
          </span>
          {#if diff && !diff.binary && app.selectedFile.area !== "conflicted"}
            <span class="stats"><span class="plus">+{diff.additions}</span> <span class="minus">−{diff.deletions}</span></span>
          {/if}
          {#if loading}<span class="faint">…</span>{/if}
        </div>
        <div class="factions">
          {#if app.selectedFile.area !== "conflicted"}<DiffOptions />{/if}
          {#if app.selectedFile.area !== "conflicted" && app.settings.diffTool}
            <button class="btn small ghost" onclick={() => act.openDiffTool(entry.path, app.selectedFile!.area)} title="Open in your diff tool">Diff tool</button>
          {/if}
          {#if app.selectedFile.area === "unstaged"}
            <button class="btn small" onclick={() => discard(chosen)} title="Discard {files}"><Icon name="discard" size={13} /><span class="lbl">Discard {files}</span></button>
            <button class="btn small primary" onclick={() => stage(chosen)} title="Stage {files}"><Icon name="plus" size={13} /><span class="lbl">Stage {files}</span></button>
          {:else if app.selectedFile.area === "staged"}
            <button class="btn small" onclick={() => unstage(chosen)} title="Unstage {files}"><Icon name="minus" size={13} /><span class="lbl">Unstage {files}</span></button>
          {:else}
            {#if app.settings.mergeTool}<button class="btn small" onclick={() => act.openMergeTool(entry.path)}>Open in merge tool</button>{/if}
            <button class="btn small" onclick={() => act.openInEditor(entry.path)}>{act.openLabel()}</button>
          {/if}
        </div>
      </div>
      {#if app.selectedFile.area === "conflicted"}
        <div class="dv">{#key entry.path}<ConflictView path={entry.path} onresolved={() => (app.selectedFile = null)} />{/key}</div>
      {:else}
        <div class="dv">
          <DiffView {diff} subject={diffKey} onshowall={() => app.largeDiffs.add(`${app.path}|${app.selectedFile!.area}|${app.selectedFile!.path}`)} loading={diffKey !== `${app.selectedFile.area}:${app.selectedFile.path}`} mode={app.selectedFile.area} onaction={lineAction}
            image={{ old: app.selectedFile.area === "staged" || st?.head ? "HEAD" : null, new: null }} />
        </div>
      {/if}
    {:else}
      {@const dirty = !!(st?.staged.length || st?.unstaged.length)}
      <div class="empty">
        {#if st}
        <div>
          <span class="glyph"><Icon name={dirty ? "file" : "check"} size={22} /></span>
          <strong>{dirty ? "Select a file" : "Working copy is clean"}</strong>
          {dirty ? "Its changes appear here. Select lines to stage just those." : "Nothing to commit. Changes you make to files appear here."}
        </div>
        {:else if app.refreshError}
        <!-- Nothing is known about it: not that it's clean, either. -->
        <div>
          <span class="glyph"><Icon name="warning" size={22} /></span>
          <strong>This repository can't be read</strong>
          <span class="why">{plainError(app.refreshError)}</span>
        </div>
        {/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .why { white-space: pre-line; user-select: text; cursor: text; }
  .wc { display: grid; grid-template-columns: var(--left-w) auto minmax(0, 1fr); height: 100%; min-height: 0; }
  .left { display: flex; flex-direction: column; min-height: 0; min-width: 0; background: var(--surface); }
  .composer-box { flex: none; display: flex; flex-direction: column; min-height: 0; }
  .composer-box > :global(.composer) { flex: 1; min-height: 0; }
  .scroll { flex: 1; overflow-y: auto; padding-bottom: 8px; }
  .banner {
    display: flex; gap: 10px; align-items: flex-start; padding: 10px 12px; margin: 8px;
    border-radius: 8px; background: var(--warn-soft); color: var(--ink);
  }
  .banner :global(svg) { color: var(--warn); flex: none; margin-top: 1px; }
  .viewtoggle { display: grid; place-items: center; width: 22px; height: 22px; border-radius: 4px; color: var(--ink-3); margin-right: 4px; }
  .viewtoggle:hover { background: var(--surface-3); color: var(--ink); }
  .viewtoggle.on { color: var(--accent); }
  .viewtoggle + .viewtoggle { margin-left: -4px; }
  .filter {
    display: flex; align-items: center; gap: 6px; margin: 8px 10px 0; padding: 0 4px 0 9px; height: 28px;
    border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); color: var(--ink-3);
  }
  .filter:focus-within { border-color: var(--focus); box-shadow: 0 0 0 3px var(--accent-soft); }
  .filter input { flex: 1; min-width: 0; height: 100%; padding: 0; border: 0; background: none; box-shadow: none; outline: none; }
  .filter button { display: grid; place-items: center; width: 20px; height: 20px; border-radius: 4px; color: var(--ink-3); }
  .filter button:hover { background: var(--surface-3); color: var(--ink); }
  .banner div.rbtns { flex-direction: row; gap: 6px; margin-top: 8px; flex-wrap: wrap; }
  .banner div { flex: 1; display: flex; flex-direction: column; gap: 2px; font-size: calc(var(--fs) * 12); }
  section header { display: flex; align-items: baseline; gap: 6px; padding: 12px 14px 4px; }
  h3 { margin: 0; font-size: calc(var(--fs) * 12); font-weight: 700; color: var(--ink-2); }
  h3.conf { color: var(--danger); }
  .n { font-size: calc(var(--fs) * 12); color: var(--ink-3); }
  .sp { flex: 1; }
  .link { font-size: calc(var(--fs) * 12); color: var(--accent); font-weight: 600; }
  .link:hover { text-decoration: underline; }
  .files { padding: 2px 6px; }
  .cfile { display: flex; align-items: center; gap: 4px; padding: 3px 4px 3px 8px; border-radius: 5px; }
  .cfile.sel { background: var(--sel); }
  .cfile .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .cfile .dir { margin-left: 0.4em; color: var(--ink-3); font-size: calc(var(--fs) * 12); }

  .right { display: flex; flex-direction: column; min-width: 0; min-height: 0; background: var(--surface); container: pane / inline-size; }
  .fhead {
    display: flex; align-items: center; gap: 10px; padding: 8px 10px 8px 14px; border-bottom: 1px solid var(--line);
    min-height: 44px;
  }
  .ftitle { flex: 1; min-width: 0; display: flex; align-items: baseline; gap: 10px; }
  .path { display: flex; gap: 0.4em; min-width: 0; font-weight: 600; }
  .path :global(.d) { color: var(--ink-2); font-weight: 500; }
  .was { flex: 0 1 auto; min-width: 0; display: flex; color: var(--ink-3); font-weight: 400; }
  .stats { font-family: var(--font-mono); font-size: calc(var(--cs) * 11); white-space: nowrap; }
  .plus { color: var(--add-ink); }
  .minus { color: var(--del-ink); }
  .factions { display: flex; align-items: center; gap: 6px; }
  /* In a narrow pane the file's name matters more than the buttons' words. */
  @container pane (max-width: 28.75rem) { .factions .lbl { display: none; } }
  .dv { flex: 1; min-height: 0; }
</style>
