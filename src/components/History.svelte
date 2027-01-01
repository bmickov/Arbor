<script lang="ts">
  import { api, type Autosquash, type CommitRow, type RefLabel, type SearchResult } from "../lib/api";
  import * as act from "../lib/actions";
  import { draggable, dropTarget, type Payload } from "../lib/drag.svelte";
  import { authorHue, initials, laneVar, relTime, fullDate } from "../lib/format";
  import { app, NO_FILTER } from "../lib/state.svelte";
  import { menu, type MenuItem } from "../lib/ui.svelte";
  import { untrack } from "svelte";
  import CommitDetail from "./CommitDetail.svelte";
  import GraphCell from "./GraphCell.svelte";
  import Linked from "./Linked.svelte";
  import Icon from "./Icon.svelte";
  import Select from "./Select.svelte";
  import RebaseEditor from "./RebaseEditor.svelte";
  import MultiCommits from "./MultiCommits.svelte";
  import { byName } from "../lib/paths";
  import { placeAt, topFor, type Place } from "../lib/place";
  import { SvelteSet } from "svelte/reactivity";

  // Row height and lane width follow the interface font size (zoom scales
  // them with everything else).
  const scale = $derived(app.settings.uiSize / 13);
  const ROW = $derived(Math.round(24 * scale));
  const LANE = $derived(Math.max(9, Math.round(11 * scale)));
  const MAX_LANES = 14;

  let scroller = $state<HTMLDivElement>();
  let scrollTop = $state(0);
  let viewH = $state(600);
  let rebaseFrom = $state<CommitRow | null>(null);
  let searchEl = $state<HTMLInputElement>();
  let seenSearch = 0;
  $effect(() => {
    const t = app.focusSearch;
    if (t > seenSearch && Date.now() - t < 1500 && searchEl) {
      seenSearch = t;
      searchEl.focus();
      searchEl.select();
    }
  });
  let dropLine = $state<{ oid: string; below: boolean } | null>(null);

  const q = $derived(app.historyQuery.trim().toLowerCase());
  const bis = $derived(app.status?.bisect ?? null);
  const bisGood = $derived(new Set(bis?.good ?? []));

  // Filters search the whole history on the backend (not just loaded commits).
  const f = $derived(app.historyFilter);
  const dated = $derived(f.when === "custom" ? !!(f.since || f.until) : !!f.when);
  const activeFilters = $derived([f.author, f.path, f.contains].filter((v) => v.trim()).length + (dated ? 1 : 0));
  let filtersOpen = $state(false);
  $effect(() => {
    if (activeFilters) filtersOpen = true;
  });
  let found = $state.raw<SearchResult | null>(null);
  let searching = $state(false);
  let searchSeq = 0;
  const day = (d: string, end: boolean) => (d ? Math.floor(new Date(`${d}T${end ? "23:59:59" : "00:00:00"}`).getTime() / 1000) : null);
  $effect(() => {
    void app.refsVersion;
    const filter = {
      text: q || null, author: f.author.trim() || null, path: f.path.trim() || null, contains: f.contains || null,
      since: f.when === "custom" ? day(f.since, false) : f.when ? Math.floor(Date.now() / 1000) - Number(f.when) * 86400 : null,
      until: f.when === "custom" ? day(f.until, true) : null,
    };
    const scope = app.scope;
    const repo = app.path;
    if (!activeFilters) {
      found = null;
      searching = false;
      return;
    }
    const seq = ++searchSeq;
    searching = true;
    const t = setTimeout(() => {
      api.searchLog(repo, scope, filter, 2000)
        .then((r) => seq === searchSeq && (found = r))
        .catch(() => seq === searchSeq && (found = { rows: [], scanned: 0, more: false }))
        .finally(() => seq === searchSeq && (searching = false));
    }, 300);
    return () => clearTimeout(t);
  });
  const authors = $derived([...new Set(app.log.slice(0, 5000).map((r) => r.author))].sort((a, b) => a.localeCompare(b)));
  const filtering = $derived(!!q || activeFilters > 0);

  // What the search box looks in, lower-cased once per history load rather
  // than on every keystroke (thousands of commits).
  const searchText = $derived(app.log.map((r) => [r.summary, r.author, ...r.refs.map((l) => l.name)].join("\u0000").toLowerCase()));
  const rows = $derived(
    activeFilters ? (found?.rows ?? [])
    : q ? app.log.filter((r, i) => r.oid.startsWith(q) || searchText[i].includes(q)) : app.log,
  );
  const lanes = $derived(Math.min(MAX_LANES, Math.max(1, ...app.log.slice(0, 4000).map((r) => r.graph.width))));
  // The rows in the DOM: those on screen and some either side, in steps, so
  // most frames of a scroll change nothing here.
  const STEP = 10;
  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW / STEP - 1.5) * STEP));
  const last = $derived(Math.min(rows.length, Math.ceil((scrollTop + viewH) / ROW / STEP + 1.5) * STEP));
  const visible = $derived(rows.slice(first, last));
  // Each place in the list has one of this many elements, in turn, so a row
  // that scrolls out of view becomes the one that comes in: writing its text
  // is several times quicker than making a new one.
  const slots = $derived((Math.ceil(viewH / ROW / STEP) + 5) * STEP);
  const rewritableIds = $derived(new Set(act.rewritable().map((c) => c.oid)));
  const pushed = $derived(act.pushedSet());
  // Commits the branch and its upstream don't share, marked in the list.
  const sync = $derived(filtering ? null : act.unsynced());

  // "fixup! …" commits waiting to be folded into the ones they're for.
  let plan = $state.raw<Autosquash | null>(null);
  let planOff = $state("");
  $effect(() => {
    void app.refsVersion;
    const path = app.path;
    if (!app.log.some((r) => /^(fixup|squash|amend)! /.test(r.summary))) return void (plan = null);
    api.autosquashPlan(path).then((p) => app.path === path && (plan = p)).catch(() => (plan = null));
  });
  const head = $derived(app.status?.head);

  // Where the list is scrolled is kept as the commits on screen (place.ts),
  // in `app.historyPlace`: the list is rebuilt after every change, and goes
  // back to showing the same commits each time. It only moves by itself when
  // something asks for a commit (`app.revealOid`).
  //
  // `placed`: the list as it was last put on screen, to tell where in it the
  // scroll position is, and whether the next one is a different list (another
  // branch's, a search's) rather than a newer version of the same.
  const search = $derived(q || activeFilters ? JSON.stringify([q, activeFilters ? f : null]) : "");
  let placed: { rows: CommitRow[]; rowH: number; scope: string; search: string } | null = null;
  // The rows the page has now (none, while a search is running).
  let shown: CommitRow[] | null = null;
  // The whole list as it was before searching, to go back to.
  let beforeSearch: { place: Place | null; selected: string | null } | null = null;

  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  function note() {
    if (!scroller || !placed) return;
    app.historyPlace = placeAt(placed.rows, placed.rowH, scroller.scrollTop, viewH);
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => app.historyMoved++, 300);
  }

  function scrolled() {
    if (!scroller) return;
    scrollTop = scroller.scrollTop;
    // While a new list is on its way in, the position isn't about it yet.
    if (placed?.rows !== rows) return;
    note();
    if (app.logMore && !filtering && !app.logLoading && scrollTop + viewH > (rows.length - 60) * ROW) app.loadMoreLog();
  }

  function scrollTo(y: number) {
    if (!scroller) return;
    // Less than a pixel is rounding; setting it would only stop a scroll that's under way.
    if (Math.abs(scroller.scrollTop - y) >= 1) scroller.scrollTop = Math.max(0, y);
    scrollTop = scroller.scrollTop;
    note();
  }

  /** Scroll so row `i` is in view; `centre` puts it a third of the way down. */
  function show(i: number, centre: boolean) {
    if (!scroller) return;
    const top = i * ROW;
    const h = scroller.clientHeight || viewH;
    if (top >= scroller.scrollTop && top + ROW <= scroller.scrollTop + h) return;
    if (centre) scrollTo(top - h / 3);
    else scrollTo(top < scroller.scrollTop ? top : top + ROW - h);
  }

  // Just before the list changes on screen, note what it's showing (a scroll
  // may be ahead of its last event).
  $effect.pre(() => {
    void rows;
    void ROW;
    untrack(() => placed && placed.rows === shown && shown !== rows && placed.scope === app.logScope && note());
  });

  /** Put a new list on screen where the last one was, or where it should start. */
  function place(list: CommitRow[], rowH: number) {
    const last = placed;
    placed = { rows: list, rowH, scope: app.logScope, search };
    let toSelected = false;
    if (last?.scope !== app.logScope) beforeSearch = null;
    else if (last.search !== search) {
      if (!last.search) beforeSearch = { place: app.historyPlace, selected: app.selectedCommit };
      const back = !search ? beforeSearch : null;
      if (!search) beforeSearch = null;
      // Clearing a search goes back to where the list was, or to the commit
      // you picked from the results, now among all the others.
      const same = !!back && back.selected === app.selectedCommit;
      app.historyPlace = same ? back.place : null;
      toSelected = !same;
    }
    scrollTo(topFor(list, rowH, app.historyPlace));
    if (!toSelected) return;
    const i = list.findIndex((r) => r.oid === app.selectedCommit);
    if (i >= 0) show(i, true);
  }

  $effect(() => {
    const list = rows;
    const rowH = ROW;
    const want = app.revealOid;
    if (!scroller) return;
    shown = list;
    untrack(() => {
      if (list.length && (list !== placed?.rows || rowH !== placed.rowH)) place(list, rowH);
      if (!want) return;
      const i = list.findIndex((r) => r.oid === want);
      // Not among the loaded commits (or hidden by a search): drop the
      // request rather than jump there later, out of the blue.
      if (i < 0 && app.logLoading) return;
      app.revealOid = null;
      if (i >= 0) show(i, true);
    });
  });

  // Several commits picked with Ctrl+click or Shift+click (as in Fork or
  // Tower), on top of the selected one, which stays the keyboard's cursor.
  // A Shift range runs from `rangeFrom` to the cursor.
  const picked = new SvelteSet<string>();
  let rangeFrom: string | null = null;
  const pickedRows = $derived(picked.size > 1 ? rows.filter((r) => picked.has(r.oid)) : []);
  // Another repository, branch selection or search starts afresh, and so
  // does a new HEAD (after cherry-picking the selection, say: the new
  // commits are what you want to see).
  $effect(() => {
    void app.path;
    void app.scope;
    void filtering;
    void head;
    untrack(() => {
      picked.clear();
      rangeFrom = null;
    });
  });
  // Commits that left the list (rewritten, say) leave the selection too.
  $effect(() => {
    const here = new Set(rows.map((r) => r.oid));
    untrack(() => {
      for (const o of [...picked]) if (!here.has(o)) picked.delete(o);
      if (picked.size === 1) picked.clear();
    });
  });

  function pickRange(to: number) {
    const from = rows.findIndex((r) => r.oid === (rangeFrom ?? app.selectedCommit));
    if (from < 0) return false;
    rangeFrom = rows[from].oid;
    picked.clear();
    for (let k = Math.min(from, to); k <= Math.max(from, to); k++) picked.add(rows[k].oid);
    if (picked.size === 1) picked.clear();
    app.selectedCommit = rows[to].oid;
    return true;
  }

  // The list has the keyboard, not the row that was clicked: a row leaves
  // the page once it's scrolled away, and the arrow keys would go with it.
  function grabFocus(e: MouseEvent) {
    const t = e.target as HTMLElement;
    if (e.button !== 0 || !t.closest(".row") || t.closest("button")) return;
    e.preventDefault();
    scroller?.focus({ preventScroll: true });
  }

  function clickRow(e: MouseEvent, i: number) {
    const row = rows[i];
    if (e.shiftKey && pickRange(i)) return;
    if (e.ctrlKey || e.metaKey) {
      if (!picked.size && app.selectedCommit && app.selectedCommit !== row.oid) picked.add(app.selectedCommit);
      if (picked.has(row.oid)) picked.delete(row.oid);
      else picked.add(row.oid);
      rangeFrom = row.oid;
      if (picked.has(row.oid)) app.selectedCommit = row.oid;
      else if (picked.size) app.selectedCommit = [...picked].at(-1)!;
      if (picked.size === 1) picked.clear();
      return;
    }
    picked.clear();
    rangeFrom = null;
    app.selectedCommit = row.oid;
  }

  function onlyOne(oid: string) {
    picked.clear();
    rangeFrom = null;
    app.selectedCommit = oid;
    const i = rows.findIndex((r) => r.oid === oid);
    if (i >= 0) show(i, true);
  }

  // Select the head commit when nothing is selected.
  $effect(() => {
    if (!app.selectedCommit && rows.length) app.selectedCommit = rows.find((r) => r.oid === head)?.oid ?? rows[0].oid;
  });

  function key(e: KeyboardEvent) {
    if (e.key === "Escape" && picked.size) {
      e.preventDefault();
      if (app.selectedCommit) onlyOne(app.selectedCommit);
      return;
    }
    const page = Math.max(1, Math.floor((scroller?.clientHeight || viewH) / ROW) - 1);
    const step: Record<string, number> = { ArrowDown: 1, ArrowUp: -1, PageDown: page, PageUp: -page, End: Infinity, Home: -Infinity };
    if (!(e.key in step) || e.altKey || e.ctrlKey || e.metaKey) return;
    e.preventDefault();
    if (!rows.length) return;
    const i = rows.findIndex((r) => r.oid === app.selectedCommit);
    const j = Math.max(0, Math.min(rows.length - 1, (i < 0 ? 0 : i) + step[e.key]));
    if (!rows[j]) return;
    // Shift extends the selection, as in any list.
    if (e.shiftKey && pickRange(j)) return show(j, false);
    picked.clear();
    rangeFrom = null;
    app.selectedCommit = rows[j].oid;
    show(j, false);
  }

  // A commit many branches point at would push its message off the row:
  // up to three labels show; past that, the one that matters most (the
  // checked-out branch, then local ones, remote ones, tags) and "+N".
  const MAX_PILLS = 3;
  const PILL_ORDER = { head: 0, local: 1, remote: 2, tag: 3 } as const;
  function pillsFor(refs: RefLabel[]): { shown: RefLabel[]; rest: RefLabel[] } {
    if (refs.length <= MAX_PILLS) return { shown: refs, rest: [] };
    const sorted = [...refs].sort((a, b) => PILL_ORDER[a.kind] - PILL_ORDER[b.kind] || byName(a.name, b.name));
    return { shown: sorted.slice(0, 1), rest: sorted.slice(1) };
  }
  function restMenu(e: MouseEvent, rest: RefLabel[], oid: string) {
    e.stopPropagation();
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const items: MenuItem[] = rest.slice(0, 40).map((l) => ({
      label: l.name,
      hint: l.kind === "tag" ? "tag" : l.kind === "remote" ? "remote" : undefined,
      action: () => (l.kind === "tag" ? act.selectCommit(oid) : act.showHistory(l.name)),
    }));
    if (rest.length > 40) items.push({ label: `${rest.length - 40} more`, disabled: true });
    menu.under(r, items, "Also here");
  }

  function pillKind(l: RefLabel) {
    return l.kind === "head" ? "head" : l.kind === "remote" ? "remote" : l.kind === "tag" ? "tag" : "";
  }

  function pillDrag(l: RefLabel): { payload: Payload; label: string } | null {
    if (l.kind === "head" || l.kind === "local") return { payload: { kind: "branch", name: l.name }, label: l.name };
    if (l.kind === "remote") return { payload: { kind: "remote-branch", fullName: l.name }, label: l.name };
    return null;
  }

  function pillMenu(e: MouseEvent, l: RefLabel, row: CommitRow) {
    if (l.kind === "head" || l.kind === "local") act.branchMenu(e, l.name);
    else if (l.kind === "remote") act.remoteBranchMenu(e, l.name);
    else act.tagMenu(e, l.name, row.oid);
  }

  // Reordering: dropping commit A on commit B.
  function canReorder(p: Payload, target: CommitRow) {
    return !q && p.kind === "commit" && p.oid !== target.oid && rewritableIds.has(p.oid) && rewritableIds.has(target.oid);
  }

  function dropCommit(p: Payload, target: CommitRow) {
    if (p.kind !== "commit") return;
    const below = dropLine?.oid === target.oid ? dropLine.below : false;
    dropLine = null;
    const list = act.rewritable();
    const ti = list.findIndex((c) => c.oid === target.oid);
    // Rows are newest first: "above" a row means newer than it.
    const after = below ? (ti > 0 ? list[ti - 1].oid : null) : target.oid;
    act.moveCommit(p.oid, after === p.oid ? (ti > 1 ? list[ti - 2].oid : null) : after);
  }

  function scopeMenu(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const set = (s: string) => app.setScope(s);
    menu.under(r, [
      { label: "All branches", hint: app.scope === "all" ? "current" : undefined, action: () => set("all") },
      { label: "Current branch only", hint: app.scope === "head" ? "current" : undefined, action: () => set("head") },
      { separator: true },
      ...(app.refs?.local ?? []).map((b) => ({ label: b.name, hint: app.scope === b.name ? "current" : undefined, action: () => set(b.name) })),
    ], "Show history of");
  }

  const scopeLabel = $derived(app.scope === "all" ? "All branches" : app.scope === "head" ? "Current branch" : app.scope);

  function startResize(e: PointerEvent) {
    const host = (e.currentTarget as HTMLElement).parentElement!;
    const r = host.getBoundingClientRect();
    const move = (ev: PointerEvent) => (app.layout.listW = Math.min(80, Math.max(30, ((ev.clientX - r.left) / r.width) * 100)));
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", () => window.removeEventListener("pointermove", move), { once: true });
  }
</script>

<div class="history" style:--list-w="{app.layout.listW}%" style:--row-h="{ROW}px">
  <div class="list">
    <div class="tools">
      <button class="scope" onclick={scopeMenu}><Icon name="history" size={14} /> {scopeLabel} <Icon name="down" size={12} /></button>
      <div class="search">
        <Icon name="search" size={14} />
        <input bind:this={searchEl} placeholder="Search message, author, ID" bind:value={app.historyQuery} spellcheck="false"
          onkeydown={(e) => { if (e.key === "Escape") { app.historyQuery = ""; scroller?.focus(); } if (e.key === "Enter") scroller?.focus(); }} />
        {#if app.historyQuery}<button class="clear" onclick={() => (app.historyQuery = "")} aria-label="Clear search"><Icon name="x" size={12} /></button>{/if}
      </div>
      <button class="ftoggle" class:on={filtersOpen || activeFilters} onclick={() => (filtersOpen = !filtersOpen)} aria-expanded={filtersOpen}
        title="Filter by author, date, path or changed text">
        <Icon name="filter" size={13} /> Filters{#if activeFilters}<span class="fcount">{activeFilters}</span>{/if}
      </button>
    </div>
    {#if filtersOpen}
      <div class="filters">
        <label><span>Author</span><input list="hist-authors" bind:value={app.historyFilter.author} placeholder="Name or email" spellcheck="false" /></label>
        <datalist id="hist-authors">{#each authors as a}<option value={a}></option>{/each}</datalist>
        <label><span>When</span>
          <Select bind:value={app.historyFilter.when} label="When"
            choices={[
              { value: "", label: "Any time" },
              { value: "1", label: "Last 24 hours" },
              { value: "7", label: "Last 7 days" },
              { value: "30", label: "Last 30 days" },
              { value: "90", label: "Last 3 months" },
              { value: "365", label: "Last year" },
              { value: "custom", label: "Between dates…" },
            ]} />
        </label>
        {#if app.historyFilter.when === "custom"}
          <label><span>From</span><input type="date" bind:value={app.historyFilter.since} /></label>
          <label><span>To</span><input type="date" bind:value={app.historyFilter.until} /></label>
        {/if}
        <label class="wide"><span>Path</span><input bind:value={app.historyFilter.path} placeholder="File or folder, e.g. src/lib" spellcheck="false" /></label>
        <label class="wide" title="Commits that add or remove this text (like git log -S)"><span>Changes containing</span><input class="mono" bind:value={app.historyFilter.contains} placeholder="Code or text that was added or removed" spellcheck="false" /></label>
        <div class="fstatus">
          {#if searching}<span class="spinner"></span> Searching history…
          {:else if found && activeFilters}{found.rows.length.toLocaleString()} commit{found.rows.length === 1 ? "" : "s"}{found.more ? "+" : ""} match · searched {found.scanned.toLocaleString()}{found.more ? " (stopped early; narrow the filters)" : ""}{/if}
          <span class="sp"></span>
          {#if activeFilters}<button class="link" onclick={() => (app.historyFilter = { ...NO_FILTER })}>Clear filters</button>{/if}
        </div>
      </div>
    {/if}

    {#if plan && planOff !== plan.folds[0]?.oid && !filtering && app.status?.state === "clean"}
      {@const n = plan.folds.length}
      <div class="fold">
        <Icon name="merge" size={14} />
        <span>{n === 1 ? "A fixup commit is" : `${n} fixup commits are`} ready to fold into {new Set(plan.folds.map((f) => f.into)).size === 1 ? `“${plan.folds[0].intoSummary}”` : "their commits"}.</span>
        <button class="btn small" disabled={!!app.busy} onclick={() => plan && act.autosquash(plan)}>Fold in…</button>
        <button class="clear" onclick={() => (planOff = plan?.folds[0]?.oid ?? "")} aria-label="Not now" title="Not now"><Icon name="x" size={12} /></button>
      </div>
    {/if}

    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div class="rows" tabindex="0" role="listbox" aria-label="Commits" bind:this={scroller} bind:clientHeight={viewH}
      onscroll={scrolled} onkeydown={key} onmousedown={grabFocus}>
      <div class="spacer" style:height="{rows.length * ROW + (app.logMore ? 56 : 12)}px">
        {#each visible as row, k ((first + k) % slots)}
          {@const pills = pillsFor(row.refs)}
          {@const i = first + k}
          {@const canMove = rewritableIds.has(row.oid)}
          <div class="row" class:sel={app.selectedCommit === row.oid || picked.has(row.oid)} class:cursor={picked.size > 1 && app.selectedCommit === row.oid} class:headrow={row.oid === head}
            class:line-above={dropLine?.oid === row.oid && !dropLine.below} class:line-below={dropLine?.oid === row.oid && dropLine.below}
            style:top="{i * ROW}px" role="option" aria-selected={app.selectedCommit === row.oid || picked.has(row.oid)} tabindex="-1"
            onclick={(e) => clickRow(e, i)}
            onkeydown={() => {}}
            oncontextmenu={(e) => {
              if (picked.size > 1 && picked.has(row.oid)) return act.commitsMenu(e, pickedRows);
              picked.clear();
              app.selectedCommit = row.oid;
              act.commitMenu(e, row, (c) => (rebaseFrom = c));
            }}
            use:draggable={() => ({ payload: { kind: "commit", oid: row.oid, summary: row.summary }, label: `${row.short} ${row.summary}` })}
            use:dropTarget={{
              accepts: (p) => canReorder(p, row),
              drop: (p) => dropCommit(p, row),
              hover: (_p, f) => (dropLine = { oid: row.oid, below: f > 0.5 }),
              leave: () => { if (dropLine?.oid === row.oid) dropLine = null; },
            }}>
            {#if !filtering}
              <GraphCell g={row.graph} h={ROW} lane={LANE} {lanes} head={row.oid === head} merge={row.parents.length > 1} />
            {:else}
              <span class="nograph"></span>
            {/if}
            <div class="msg">
              {#each pills.shown as l (l.kind + l.name)}
                {@const d = pillDrag(l)}
                {#if d}
                  <span class="pill {pillKind(l)}" role="button" tabindex="-1" style:--c={laneVar(row.graph.color)} title={l.kind === "remote" ? `${l.name} (remote)` : l.name}
                    oncontextmenu={(e) => { e.stopPropagation(); pillMenu(e, l, row); }}
                    use:draggable={() => d}
                    use:dropTarget={{ accepts: act.acceptsOnBranch(l.name, l.kind === "head"), drop: (p, e) => act.dropOnBranch(p, l.name, e) }}>
                    {#if l.kind === "remote"}<Icon name="remote" size={11} />{/if}<span class="pn">{l.name}</span>
                  </span>
                {:else}
                  <span class="pill tag" role="button" tabindex="-1" title={l.name} oncontextmenu={(e) => { e.stopPropagation(); pillMenu(e, l, row); }}>
                    <Icon name="tag" size={10} /><span class="pn">{l.name}</span>
                  </span>
                {/if}
              {/each}
              {#if pills.rest.length}
                <button type="button" class="pill extra" tabindex="-1" title={pills.rest.map((l) => l.name).slice(0, 20).join("\n") + (pills.rest.length > 20 ? `\n…and ${pills.rest.length - 20} more` : "")}
                  onclick={(e) => restMenu(e, pills.rest, row.oid)}>+{pills.rest.length}</button>
              {/if}
              {#if bis}
                {#if bis.bad === row.oid}<span class="bmark bad" title="Bisect: has the bug">{bis.found === row.oid ? "first bad" : "bad"}</span>
                {:else if bisGood.has(row.oid)}<span class="bmark good" title="Bisect: works">good</span>
                {:else if bis.skipped.includes(row.oid)}<span class="bmark" title="Bisect: skipped">skipped</span>
                {:else if bis.current === row.oid && !bis.found}<span class="bmark test" title="Bisect: being tested">testing</span>{/if}
              {/if}
              <span class="summary" class:merge={row.parents.length > 1}><Linked text={row.summary} /></span>
            </div>
            {#if canMove && !filtering}<span class="grip" title="Drag to reorder" class:pushed={pushed.has(row.oid)}><Icon name="grip" size={12} /></span>{/if}
            {#if sync?.out.has(row.oid)}<span class="sync" title="Not pushed yet">↑</span>
            {:else if sync?.in.has(row.oid)}<span class="sync in" title="Not pulled yet: on {app.status?.upstream}">↓</span>{/if}
            <span class="avatar" style:--h={authorHue(row.email)} title="{row.author} <{row.email}>">{initials(row.author)}</span>
            <span class="author">{row.author}</span>
            <span class="date" title={fullDate(row.time)}>{relTime(row.time)}</span>
          </div>
        {/each}
        {#if app.logMore && !filtering}
          <!-- Loaded as you scroll near the end; the button is for when that failed. -->
          <div class="more" style:top="{rows.length * ROW + 12}px">
            {#if app.logLoading}<span class="faint"><span class="spinner"></span> Loading more commits…</span>
            {:else}<button class="btn" onclick={() => app.loadMoreLog()}>Load more commits</button>{/if}
          </div>
        {/if}
      </div>
      {#if !rows.length}
        <div class="empty"><div>
          {#if app.logLoading}<strong>Loading history…</strong>
          {:else if activeFilters}<strong>{searching ? "Searching…" : "No matching commits"}</strong>{searching ? "" : "Across the whole history of this branch selection."}
          {:else if q}<strong>No matching commits</strong>Searching the {app.log.length} loaded commits. Open Filters to search the whole history.
          {:else}<strong>No commits yet</strong>Stage some changes and commit them.{/if}
        </div></div>
      {/if}
    </div>
  </div>

  <div class="splitter" role="separator" aria-orientation="vertical" title="Drag to resize · double-click to reset" onpointerdown={startResize} ondblclick={() => (app.layout.listW = 55)}></div>

  <div class="detail">
    {#if pickedRows.length > 1}
      <MultiCommits rows={pickedRows} onpick={onlyOne} />
    {:else if app.selectedCommit}
      <CommitDetail oid={app.selectedCommit} />
    {:else}
      <div class="empty"><div><span class="glyph"><Icon name="commit" size={22} /></span><strong>Select a commit</strong>Its message and changes appear here.</div></div>
    {/if}
  </div>
</div>

{#if rebaseFrom}
  <RebaseEditor from={rebaseFrom} onclose={() => (rebaseFrom = null)} />
{/if}

<style>
  .history { display: grid; grid-template-columns: var(--list-w) 5px 1fr; height: 100%; min-height: 0; background: var(--surface); }
  .list { display: flex; flex-direction: column; min-width: 0; min-height: 0; container: hlist / inline-size; }
  .tools { display: flex; gap: 8px; align-items: center; padding: 6px 10px; border-bottom: 1px solid var(--line); }
  .scope {
    display: inline-flex; align-items: center; gap: 6px; height: 28px; padding: 0 9px; border-radius: var(--radius);
    font-weight: 600; color: var(--ink-2); white-space: nowrap; max-width: 45%;
    overflow: hidden; text-overflow: ellipsis;
  }
  .scope:hover { background: var(--surface-3); color: var(--ink); }
  .search {
    flex: 1; display: flex; align-items: center; gap: 6px; padding: 0 8px; height: 28px;
    border: 1px solid var(--line); border-radius: var(--radius); color: var(--ink-3); background: var(--surface);
  }
  .search input { border: 0; padding: 0; height: 26px; background: transparent; box-shadow: none; }
  .clear { color: var(--ink-3); display: grid; }
  .bmark { flex: none; font-size: calc(var(--fs) * 10.5); font-weight: 700; border-radius: 4px; padding: 0 5px; margin-right: 6px; color: var(--ink-3); border: 1px solid currentColor; }
  .bmark.bad { color: var(--danger); }
  .bmark.good { color: var(--add-ink); }
  .bmark.test { color: var(--warn); }
  .ftoggle { display: flex; align-items: center; gap: 5px; padding: 3px 8px; border-radius: 6px; color: var(--ink-2); font-weight: 600; font-size: calc(var(--fs) * 12); white-space: nowrap; }
  .ftoggle:hover, .ftoggle.on { background: var(--surface-3); color: var(--ink); }
  .fcount { background: var(--accent); color: var(--accent-ink); border-radius: 8px; padding: 0 6px; font-size: calc(var(--fs) * 10.5); }
  .filters { display: flex; flex-wrap: wrap; gap: 6px 10px; padding: 8px 10px; border-bottom: 1px solid var(--line); background: var(--surface-2); font-size: calc(var(--fs) * 12); }
  .filters label { display: flex; flex-direction: column; gap: 2px; color: var(--ink-3); font-weight: 600; flex: 1 1 130px; min-width: 0; }
  .filters label.wide { flex: 1 1 220px; }
  .filters input, .filters :global(.select) { padding: 0 7px; height: 28px; font-weight: 400; }
  .filters :global(.select) { padding-right: 26px; }
  .fstatus { flex: 1 0 100%; display: flex; align-items: center; gap: 6px; color: var(--ink-3); min-height: 18px; }
  .fstatus .sp { flex: 1; }
  .spinner { --d: 10px; }

  .rows { flex: 1; overflow: auto; position: relative; outline: none; }
  .spacer { position: relative; min-width: 100%; }
  .row {
    position: absolute; left: 0; right: 0; height: var(--row-h); display: flex; align-items: center; gap: 6px;
    padding-right: 10px; white-space: nowrap; font-size: calc(var(--fs) * 12.5);
  }
  .row:hover { background: var(--surface-2); }
  .row.sel { background: var(--sel); }
  /* In a multiple selection, the one the arrow keys move from. */
  .row.cursor { box-shadow: inset 2px 0 0 var(--accent); }
  .row.headrow .summary { font-weight: 700; }
  .row:global(.drop-over) { box-shadow: none !important; background: transparent !important; }
  .row.line-above::before, .row.line-below::after {
    content: ""; position: absolute; left: 8px; right: 8px; height: 3px; border-radius: 2px;
    background: var(--accent); z-index: 2; pointer-events: none;
  }
  .row.line-above::before { top: -1px; }
  .row.line-below::after { bottom: -2px; }
  .nograph { width: 10px; }
  .msg { flex: 1; min-width: 0; display: flex; align-items: center; gap: 5px; overflow: hidden; }
  .summary { overflow: hidden; text-overflow: ellipsis; }
  .summary.merge { color: var(--ink-2); }
  .pill { cursor: grab; flex: none; }
  /* Commits to push and to pull, as the sidebar counts them. */
  .sync { flex: none; width: calc(var(--fs) * 12); text-align: center; color: var(--accent); font-size: calc(var(--fs) * 11.5); font-weight: 700; }
  .sync.in { color: var(--warn); }
  .fold {
    display: flex; align-items: center; gap: 8px; padding: 6px 10px 6px 12px; border-bottom: 1px solid var(--line);
    background: var(--accent-soft); color: var(--ink-2); font-size: calc(var(--fs) * 12);
  }
  .fold span { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .fold .clear { place-items: center; width: 22px; height: 22px; border-radius: 4px; }
  .fold .clear:hover { background: var(--surface-3); color: var(--ink); }
  .grip { color: var(--ink-3); opacity: 0; display: grid; cursor: grab; }
  .grip.pushed { color: var(--warn); }
  .row:hover .grip { opacity: 1; }
  .avatar {
    width: round(calc(var(--fs) * 16), var(--px, 1px)); height: round(calc(var(--fs) * 16), var(--px, 1px)); border-radius: 50%; flex: none; display: grid; place-items: center;
    font-size: calc(var(--fs) * 7.5); font-weight: 700; letter-spacing: 0.02em;
    background: hsl(var(--h) var(--av-bg-s) var(--av-bg-l)); color: hsl(var(--h) var(--av-ink-s) var(--av-ink-l));
  }
  .author { width: calc(var(--fs) * 96); overflow: hidden; text-overflow: ellipsis; color: var(--ink-2); font-size: calc(var(--fs) * 11.5); }
  .date { width: calc(var(--fs) * 68); text-align: right; color: var(--ink-3); font-size: calc(var(--fs) * 11.5); font-variant-numeric: tabular-nums; }
  .row .pill { height: calc(var(--fs) * 16); padding: 0 5px; font-size: calc(var(--fs) * 10.5); gap: 3px; max-width: calc(var(--fs) * 160); }
  .more { position: absolute; left: 0; right: 0; height: 28px; display: grid; place-items: center; }
  .more span { display: inline-flex; align-items: center; gap: 8px; }

  .splitter { cursor: col-resize; background: var(--line); border-inline: 2px solid var(--surface); }
  .splitter:hover { background: var(--accent); }
  .detail { min-width: 0; min-height: 0; display: flex; flex-direction: column; }

  /* Last, so they win over the rules above. */
  /* A narrow list (small window, or a wide commit pane) gives the message
     room: author names go first (the avatar stays, with the name on hover),
     then the dates narrow. */
  @container hlist (max-width: 42.5rem) { .author { display: none; } .row .pill { max-width: calc(var(--fs) * 124); } }
  @container hlist (max-width: 25rem) { .date { width: auto; min-width: 0; } .scope { max-width: 38%; } }
  /* A wide list has room for longer branch names in the labels. */
  @container hlist (min-width: 56.25rem) { .row .pill { max-width: calc(var(--fs) * 240); } }
</style>
