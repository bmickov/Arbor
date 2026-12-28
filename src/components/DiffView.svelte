<script lang="ts">
  import { untrack } from "svelte";
  import { api, type DiffLine, type FileDiff, type Selection } from "../lib/api";
  import { Finder, searchable } from "../lib/find.svelte";
  import { IMAGE_EXT } from "../lib/format";
  import { Highlighter, languageFor } from "../lib/highlight";
  import { markRanges, wordRanges, type Range } from "../lib/worddiff";
  import { showBlanks } from "../lib/blanks";
  import { openInEditor, openLabel } from "../lib/actions";
  import { revealLine } from "../lib/rows";
  import { app } from "../lib/state.svelte";
  import { dialog, menu, toasts, type MenuItem } from "../lib/ui.svelte";
  import FindBar from "./FindBar.svelte";
  import Icon from "./Icon.svelte";
  import ImageDiff from "./ImageDiff.svelte";

  type Mode = "unstaged" | "staged" | "readonly";
  type Act = "stage" | "unstage" | "discard";

  let {
    diff,
    subject = "",
    mode = "readonly",
    split = false,
    onaction,
    image,
    loading = false,
    onshowall,
  }: {
    diff: FileDiff | null;
    /** What the diff is of (a commit and file, say): another one starts at the top. */
    subject?: string;
    /** The requested diff hasn't arrived yet (big diffs take a moment). */
    loading?: boolean;
    /** Load a held-back large diff in full. */
    onshowall?: () => void;
    mode?: Mode;
    split?: boolean;
    onaction?: (a: Act, sel: Selection[]) => void;
    /** Revisions for image previews: old/new side (null new = working tree). */
    image?: { old: string | null; new: string | null } | null;
  } = $props();

  // Selected changed lines, keyed "hunk:line".
  let selected = $state<Set<string>>(new Set());
  let anchor: { h: number; l: number } | null = null;
  let dragging = false;

  // Reset the selection only when the diff's content changes, not when the
  // same diff is reloaded by a background refresh.
  let lastSig = "";
  let lastSubject = "";
  // "Show diff" was clicked on a held-back diff and its lines are on the way.
  let asked = $state(false);
  $effect(() => {
    const about = `${subject}|${diff?.path ?? ""}`;
    const sig = `${about}|${diff?.stamp ?? ""}|${diff?.heldBack ?? ""}`;
    if (sig === lastSig) return;
    lastSig = sig;
    asked = false;
    selected = new Set();
    anchor = null;
    // Something else starts at the top; a refresh of the same diff stays put.
    if (about !== lastSubject) {
      scroller?.scrollTo(0, 0);
      untrack(() => finder.moved());
    }
    lastSubject = about;
  });

  const key = (h: number, l: number) => `${h}:${l}`;
  const isChange = (ln: DiffLine) => ln.origin !== " ";

  function rangeKeys(a: { h: number; l: number }, b: { h: number; l: number }): string[] {
    if (!diff) return [];
    const [s, e] = a.h < b.h || (a.h === b.h && a.l <= b.l) ? [a, b] : [b, a];
    const out: string[] = [];
    for (let h = s.h; h <= e.h; h++) {
      const lines = diff.hunks[h].lines;
      const from = h === s.h ? s.l : 0;
      const to = h === e.h ? e.l : lines.length - 1;
      for (let l = from; l <= to; l++) if (isChange(lines[l])) out.push(key(h, l));
    }
    return out;
  }

  function down(e: MouseEvent, h: number, l: number) {
    if (mode === "readonly" || e.button !== 0) return;
    e.preventDefault();
    const k = key(h, l);
    if (e.shiftKey && anchor) {
      selected = new Set([...selected, ...rangeKeys(anchor, { h, l })]);
    } else if (e.ctrlKey || e.metaKey) {
      const s = new Set(selected);
      s.has(k) ? s.delete(k) : s.add(k);
      selected = s;
      anchor = { h, l };
    } else {
      selected = new Set([k]);
      anchor = { h, l };
      dragging = true;
      window.addEventListener("mouseup", () => (dragging = false), { once: true });
    }
  }

  function enter(h: number, l: number) {
    if (dragging && anchor) selected = new Set(rangeKeys(anchor, { h, l }));
  }

  function selection(): Selection[] {
    const m = new Map<number, number[]>();
    for (const k of selected) {
      const [h, l] = k.split(":").map(Number);
      if (!m.has(h)) m.set(h, []);
      m.get(h)!.push(l);
    }
    return [...m].map(([hunk, lines]) => ({ hunk, lines }));
  }

  function hunkSel(h: number): Selection[] {
    const lines = diff!.hunks[h].lines.map((ln, i) => (isChange(ln) ? i : -1)).filter((i) => i >= 0);
    return [{ hunk: h, lines }];
  }

  function fire(a: Act, sel: Selection[]) {
    onaction?.(a, sel);
    selected = new Set();
  }

  // What's been picked, as text: the lines themselves, without + and −.
  function copy(keys: Iterable<string>) {
    const at = [...keys].map((k) => k.split(":").map(Number)).sort((a, b) => a[0] - b[0] || a[1] - b[1]);
    const lines = at.map(([h, l]) => diff?.hunks[h]?.lines[l]?.content ?? "");
    navigator.clipboard.writeText(lines.join("\n") + "\n").then(() => toasts.push("info", lines.length === 1 ? "Copied the line." : `Copied ${lines.length} lines.`));
  }
  function keys(e: KeyboardEvent) {
    if (!selected.size || e.defaultPrevented || menu.items.length || dialog.spec) return;
    if ((e.target as HTMLElement).closest?.("input, textarea")) return;
    if (e.key === "Escape") selected = new Set();
    else if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "c" && !getSelection()?.toString()) {
      e.preventDefault();
      copy(selected);
    }
  }

  function lineMenu(e: MouseEvent, h: number, l: number) {
    const ln = diff?.hunks[h]?.lines[l];
    if (!ln || !diff) return;
    // Text picked with the mouse: that's what Copy means then.
    const text = getSelection()?.toString();
    const k = key(h, l);
    const many = selected.has(k) && selected.size > 1;
    const n = many ? `${selected.size} lines` : "line";
    const sel = () => (many ? selection() : [{ hunk: h, lines: [l] }]);
    // Where it is in the file now (a removed line: where it was).
    const no = ln.newNo ?? diff.hunks[h].lines.slice(l).find((x) => x.newNo)?.newNo ?? null;
    const path = diff.path;
    menu.fromEvent(e, [
      ...(mode !== "readonly" && isChange(ln)
        ? [
            { label: `${mode === "staged" ? "Unstage" : "Stage"} ${n}`, action: () => fire(primary, sel()) },
            ...(mode === "unstaged" ? [{ label: `Discard ${n}`, danger: true, action: () => fire("discard", sel()) }] : []),
            { separator: true },
          ] as MenuItem[]
        : []),
      ...(text ? [{ label: "Copy", action: () => navigator.clipboard.writeText(text) }] : []),
      { label: `Copy ${n}`, action: () => copy(many ? selected : [k]) },
      { label: no && app.settings.editor ? `${openLabel()} at line ${no}` : openLabel(), disabled: diff.status === "deleted", action: () => openInEditor(path, no) },
    ]);
  }

  const count = $derived(selected.size);
  const primary: Act = $derived(mode === "staged" ? "unstage" : "stage");

  // Pair removed/added runs for the side-by-side view. li/ri are the line
  // indexes within the hunk (-1 for an empty side).
  interface Row { left: DiffLine | null; right: DiffLine | null; li: number; ri: number }
  function pairs(lines: DiffLine[]): Row[] {
    const rows: Row[] = [];
    let i = 0;
    while (i < lines.length) {
      if (lines[i].origin === " ") {
        rows.push({ left: lines[i], right: lines[i], li: i, ri: i });
        i++;
        continue;
      }
      const dels: number[] = [];
      const adds: number[] = [];
      while (i < lines.length && lines[i].origin === "-") dels.push(i++);
      while (i < lines.length && lines[i].origin === "+") adds.push(i++);
      for (let k = 0; k < Math.max(dels.length, adds.length); k++) {
        const d = dels[k] ?? -1, a = adds[k] ?? -1;
        rows.push({ left: d < 0 ? null : lines[d], right: a < 0 ? null : lines[a], li: d, ri: a });
      }
    }
    return rows;
  }

  // Syntax highlighting. Each hunk is highlighted as two continuous texts,
  // the old side (context and removed lines) and the new side (context and
  // added lines), so comments and strings spanning lines colour correctly.
  // Lines are highlighted lazily in chunks as they come into view.
  interface Side { pos: Int32Array; hl: Highlighter }
  const lang = $derived(app.settings.syntax && diff && !diff.binary ? languageFor(diff.path) : null);
  const sides = $derived.by(() => {
    void diff;
    return { lang, words: app.settings.wordDiff, cache: new Map<string, Side>(), wd: new Map<number, Map<number, Range[]>>() };
  });

  // Word-level changes: each removed line is compared with the added line
  // in the same position of the change that follows it.
  function wordsOf(h: number): Map<number, Range[]> {
    let m = sides.wd.get(h);
    if (m) return m;
    m = new Map();
    const lines = diff!.hunks[h].lines;
    let i = 0;
    while (i < lines.length) {
      if (lines[i].origin !== "-") { i++; continue; }
      const dels: number[] = [], adds: number[] = [];
      while (i < lines.length && lines[i].origin === "-") dels.push(i++);
      while (i < lines.length && lines[i].origin === "+") adds.push(i++);
      // Big blocks are rewrites, not edits.
      if (dels.length > 60 || adds.length > 60) continue;
      for (let k = 0; k < Math.min(dels.length, adds.length); k++) {
        const r = wordRanges(lines[dels[k]].content, lines[adds[k]].content);
        if (r) {
          m.set(dels[k], r.a);
          m.set(adds[k], r.b);
        }
      }
    }
    sides.wd.set(h, m);
    return m;
  }

  /** The line's HTML: syntax colours plus changed-word marks (null: plain text). */
  function render(h: number, l: number): string | null {
    if (l < 0 || !diff?.hunks[h]?.lines[l]) return null;
    const ln = diff.hunks[h].lines[l];
    let html = hl(h, l);
    const r = sides.words && ln.origin !== " " ? wordsOf(h).get(l) : null;
    if (r) html = markRanges(html, ln.content, r);
    html = finder.mark(html, ln.content, flat[h] + l);
    return showBlanks(html, ln.content, app.settings.showBlanks);
  }
  function side(h: number, old: boolean): Side {
    const k = `${h}${old ? "o" : "n"}`;
    let sd = sides.cache.get(k);
    if (sd) return sd;
    const lines = diff!.hunks[h].lines;
    const pos = new Int32Array(lines.length).fill(-1);
    const seq: number[] = [];
    const skip = old ? "+" : "-";
    lines.forEach((ln, i) => {
      if (ln.origin !== skip) { pos[i] = seq.length; seq.push(i); }
    });
    sd = { pos, hl: new Highlighter(sides.lang!, (i) => lines[seq[i]].content, seq.length) };
    sides.cache.set(k, sd);
    return sd;
  }
  /** HTML for line l of hunk h, or null to show it as plain text. */
  function hl(h: number, l: number): string | null {
    if (!sides.lang || l < 0) return null;
    const sd = side(h, diff!.hunks[h].lines[l].origin === "-");
    const p = sd.pos[l];
    return p < 0 ? null : sd.hl.get(p);
  }

  // Big diffs are virtualized: every row has a fixed height, and only the
  // rows in (or near) the viewport are in the DOM. Small diffs render in full,
  // which keeps wrapping in the side-by-side view and native text selection.
  const VIRTUAL_MIN = 3000;
  const OVERSCAN = 600; // px rendered above and below the viewport

  const splitMode = $derived(split && mode === "readonly");
  const lineCount = $derived(diff ? diff.hunks.reduce((n, h) => n + h.lines.length, 0) : 0);
  const virtual = $derived(lineCount > VIRTUAL_MIN);
  // Line-number gutters grow with the largest line number (7 digits for a million lines).
  const width = (max: number) => (String(max).length <= 4 ? "44px" : `calc(${String(max).length}ch + 12px)`);
  const gutterOld = $derived(width(diff ? diff.hunks.reduce((m, h) => Math.max(m, h.oldStart + h.oldLines), 0) : 0));
  const gutterNew = $derived(width(diff ? diff.hunks.reduce((m, h) => Math.max(m, h.newStart + h.newLines), 0) : 0));
  const lineH = $derived(Math.round(app.settings.codeSize * 1.6));
  const headH = $derived(Math.max(32, Math.ceil((app.settings.uiSize / 13) * 12 * 1.4) + 10));

  // Flattened rows: hunk index, and line (or side-by-side pair) index, -1 for the hunk header.
  const layout = $derived.by(() => {
    if (!diff || !virtual) return null;
    const pairsOf = splitMode ? diff.hunks.map((h) => pairs(h.lines)) : null;
    let n = 0;
    diff.hunks.forEach((h, i) => (n += 1 + (pairsOf ? pairsOf[i].length : h.lines.length)));
    const rowH = new Int32Array(n), rowL = new Int32Array(n), top = new Float64Array(n + 1);
    let r = 0, y = 0, widest = 0;
    diff.hunks.forEach((h, i) => {
      rowH[r] = i; rowL[r] = -1; top[r++] = y; y += headH;
      const count = pairsOf ? pairsOf[i].length : h.lines.length;
      for (let l = 0; l < count; l++) {
        rowH[r] = i; rowL[r] = l; top[r++] = y; y += lineH;
      }
      if (!pairsOf) for (const ln of h.lines) {
        // Tabs are 4 columns wide (tab-size: 4); good enough for sizing the scroll width.
        let w = ln.content.length;
        if (w > widest || w * 4 > widest) {
          for (let k = ln.content.indexOf("\t"); k >= 0; k = ln.content.indexOf("\t", k + 1)) w += 3;
          if (w > widest) widest = w;
        }
      }
    });
    top[n] = y;
    return { n, rowH, rowL, top, pairsOf, widest };
  });

  let scroller = $state<HTMLDivElement>();
  let scrollTop = $state(0);
  let viewH = $state(0);

  // First row whose bottom is below `y`.
  function rowAt(top: Float64Array, n: number, y: number): number {
    let lo = 0, hi = n - 1;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (top[mid + 1] <= y) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }

  const win = $derived.by(() => {
    if (!layout || !layout.n) return null;
    const { n, top } = layout;
    const first = rowAt(top, n, Math.max(0, scrollTop - OVERSCAN));
    const last = rowAt(top, n, scrollTop + (viewH || 800) + OVERSCAN);
    const rows: number[] = [];
    for (let i = first; i <= last; i++) rows.push(i);
    // The hunk whose rows are at the top of the viewport keeps its header pinned.
    const pinned = layout.rowH[rowAt(top, n, scrollTop)];
    return { rows, y: top[first], pinned };
  });

  // Searching: lines are numbered through all the hunks.
  const flat = $derived.by(() => {
    let n = 0;
    return (diff?.hunks ?? []).map((h) => (n += h.lines.length) - h.lines.length);
  });
  /** The rows on screen for a hunk: which lines are in them. */
  const rowsOf = (h: number) => (splitMode ? (layout?.pairsOf?.[h] ?? pairs(diff!.hunks[h].lines)).map((p) => [p.li, p.ri]) : diff!.hunks[h].lines.map((_, l) => [l, l]));
  const finder = new Finder({
    count: () => lineCount,
    each: (see) => {
      let i = 0;
      for (const h of diff?.hunks ?? []) for (const ln of h.lines) if (!see(ln.content, i++)) return;
    },
    top: () => {
      if (!scroller || !diff?.hunks.length) return 0;
      if (layout?.n) {
        const r = rowAt(layout.top, layout.n, scrollTop + headH);
        const h = layout.rowH[r], l = Math.max(0, layout.rowL[r]);
        const p = layout.pairsOf?.[h]?.[l];
        return flat[h] + (p ? Math.max(p.li, p.ri) : l);
      }
      const from = scroller.getBoundingClientRect().top + headH;
      const rows = [...scroller.querySelectorAll(splitMode ? "tr" : ".line")];
      let i = rows.findIndex((r) => r.getBoundingClientRect().bottom > from);
      for (let h = 0; i >= 0 && h < diff.hunks.length; h++) {
        const inHunk = rowsOf(h);
        if (i < inHunk.length) return flat[h] + Math.max(...inHunk[i]);
        i -= inHunk.length;
      }
      return lineCount;
    },
    show: (line) => {
      if (!scroller || !diff) return;
      if (layout) {
        let h = flat.length - 1;
        while (h > 0 && flat[h] > line) h--;
        const l = line - flat[h];
        const head = layout.rowH.indexOf(h);
        const row = head + 1 + (layout.pairsOf ? layout.pairsOf[h].findIndex((p) => p.li === l || p.ri === l) : l);
        return void revealLine(scroller, { y: layout.top[row], height: lineH }, { top: headH });
      }
      revealLine(scroller, undefined, { top: headH });
    },
  });

  // Image previews.
  let images = $state<{ old: string | null; new: string | null } | null>(null);
  $effect(() => {
    const d = diff;
    images = null;
    if (!d || !image || !IMAGE_EXT.test(d.path) || !d.binary) return;
    const made: string[] = [];
    let gone = false;
    const mk = (bytes: number[] | null) => {
      if (!bytes || gone) return null;
      const type = d.path.toLowerCase().endsWith(".svg") ? "image/svg+xml" : "";
      const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], type ? { type } : undefined));
      made.push(url);
      return url;
    };
    const repo = app.path;
    Promise.all([
      d.status === "added" || d.status === "untracked" || !image.old ? Promise.resolve(null) : api.fileAt(repo, image.old, d.oldPath ?? d.path),
      d.status === "deleted" ? Promise.resolve(null) : api.fileAt(repo, image.new, d.path),
    ]).then(([o, n]) => {
      if (!gone) images = { old: mk(o), new: mk(n) };
    }).catch(() => {});
    // The next file's pictures replace these: free them, and don't let a
    // slow answer show them over it.
    return () => {
      gone = true;
      for (const url of made) URL.revokeObjectURL(url);
    };
  });
</script>

<!-- Snippets look lines up by index in the current diff: while one diff
     replaces another, a row of the old one can be updated once more before
     it's removed, with an index the new diff doesn't have. -->
{#snippet head(h: number)}
  {@const hunk = diff?.hunks[h]}
  {#if hunk}
  <div class="hunk-head">
    <span class="range">{hunk.header.replace(/^(@@[^@]*@@).*/, "$1")}</span>
    <span class="ctx">{hunk.header.replace(/^@@[^@]*@@\s?/, "")}</span>
    {#if virtual}<span class="count">{hunk.lines.length.toLocaleString()} lines</span>{/if}
    {#if mode === "unstaged"}
      <button class="hbtn" onclick={() => fire("discard", hunkSel(h))} title="Discard this hunk"><Icon name="discard" size={13} /><span class="lbl">Discard</span></button>
      <button class="hbtn strong" onclick={() => fire("stage", hunkSel(h))} title="Stage this hunk"><Icon name="plus" size={13} /><span class="lbl">Stage hunk</span></button>
    {:else if mode === "staged"}
      <button class="hbtn strong" onclick={() => fire("unstage", hunkSel(h))} title="Unstage this hunk"><Icon name="minus" size={13} /><span class="lbl">Unstage hunk</span></button>
    {/if}
  </div>
  {/if}
{/snippet}

{#snippet line(h: number, l: number)}
  {@const ln = diff?.hunks[h]?.lines[l]}
  {#if ln}
  {@const sel = selected.has(key(h, l))}
  {@const html = render(h, l)}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="line {ln.origin === '+' ? 'add' : ln.origin === '-' ? 'del' : ''}" class:sel
    onmousedown={(e) => isChange(ln) && down(e, h, l)}
    onmouseenter={() => isChange(ln) && enter(h, l)}
    oncontextmenu={(e) => lineMenu(e, h, l)}>
    <span class="no">{ln.oldNo ?? ""}</span>
    <span class="no">{ln.newNo ?? ""}</span>
    <span class="sign">{ln.origin === " " ? "" : ln.origin}</span>
    <span class="code">{#if html != null}{@html html}{:else}{ln.content}{/if}{#if !ln.nl}<span class="eof" title="No newline at end of file">⏎̸</span>{/if}</span>
  </div>
  {/if}
{/snippet}

{#snippet sideCode(h: number, ln: DiffLine | null, i: number)}
  {@const html = ln ? render(h, i) : null}
  {#if html != null}{@html html}{:else}{ln?.content ?? ""}{/if}
{/snippet}

{#snippet pairRow(h: number, row: Row | undefined)}
  {#if row}
  <div class="prow">
    <span class="no">{row.left?.oldNo ?? ""}</span>
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <span class="code {row.left ? (row.left.origin === '-' ? 'del' : '') : 'blank'}" title={row.left?.content} oncontextmenu={(e) => lineMenu(e, h, row.li)}>{@render sideCode(h, row.left, row.li)}</span>
    <span class="no">{row.right?.newNo ?? ""}</span>
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <span class="code {row.right ? (row.right.origin === '+' ? 'add' : '') : 'blank'}" title={row.right?.content} oncontextmenu={(e) => lineMenu(e, h, row.ri)}>{@render sideCode(h, row.right, row.ri)}</span>
  </div>
  {/if}
{/snippet}

<svelte:window onkeydown={keys} />
<div class="wrap" use:searchable={finder}>
{#if finder.open && diff?.hunks.length}<FindBar {finder} />{/if}
<div class="diff mono" class:interactive={mode !== "readonly"} class:v={virtual}
  style="--lh: {lineH}px; --hh: {headH}px; --nwo: {gutterOld}; --nwn: {gutterNew}"
  bind:this={scroller} bind:clientHeight={viewH} onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}>
  {#if !diff}
    <div class="empty"><div><strong>No changes</strong>Select a file to see its changes.</div></div>
  {:else if diff.binary}
    {#if images}
      <ImageDiff before={images.old} after={images.new} />
    {:else}
      <div class="empty"><div><strong>Binary file</strong>{diff.status === "added" || diff.status === "untracked" ? "Added" : diff.status === "deleted" ? "Deleted" : "Changed"} — no text diff to show.</div></div>
    {/if}
  {:else if diff.heldBack}
    <div class="empty large">
      <div>
        <span class="licon"><Icon name="file" size={22} /></span>
        <strong>Large diff</strong>
        <p>{(diff.additions + diff.deletions).toLocaleString()} changed lines
          (<span class="a">+{diff.additions.toLocaleString()}</span> <span class="d">−{diff.deletions.toLocaleString()}</span>).
          It's hidden so big generated files don't get in the way.</p>
        <button class="btn primary" onclick={() => { asked = true; onshowall?.(); }}>Show diff</button>
        <small>Diffs over {app.settings.largeDiffLines.toLocaleString()} changed lines ask first. Change this in Preferences → Diffs &amp; Git.</small>
      </div>
    </div>
  {:else if diff.tooLarge}
    <div class="empty"><div><strong>This diff is too large to show</strong>{diff.additions} additions and {diff.deletions} deletions.</div></div>
  {:else if !diff.hunks.length}
    <div class="empty"><div><strong>No content changes</strong>{diff.oldMode !== diff.newMode ? `File mode changed from ${diff.oldMode.toString(8)} to ${diff.newMode.toString(8)}.` : diff.status === "renamed" ? "The file was renamed." : "The file is empty."}</div></div>
  {:else if virtual && layout && win}
    <div class="vpin">{@render head(win.pinned)}</div>
    <div class="vspace" class:vsplit={splitMode}
      style="height: {layout.top[layout.n] + 60}px; {splitMode ? '' : `min-width: calc(${layout.widest}ch + var(--nwo) + var(--nwn) + 42px);`}">
      <div class="vwin" style="transform: translateY({win.y}px)">
        {#each win.rows as i (i)}
          {@const h = layout.rowH[i]}
          {@const l = layout.rowL[i]}
          {#if l < 0}
            {@render head(h)}
          {:else if layout.pairsOf}
            {@render pairRow(h, layout.pairsOf[h]?.[l])}
          {:else}
            {@render line(h, l)}
          {/if}
        {/each}
      </div>
    </div>
  {:else}
    {#each diff.hunks as hunk, h}
      {@render head(h)}
      {#if splitMode}
        <table class="split">
          <tbody>
            {#each pairs(hunk.lines) as row}
              <tr>
                <td class="no">{row.left?.oldNo ?? ""}</td>
                <td class="code {row.left ? (row.left.origin === '-' ? 'del' : '') : 'blank'}" oncontextmenu={(e) => lineMenu(e, h, row.li)}>{@render sideCode(h, row.left, row.li)}</td>
                <td class="no">{row.right?.newNo ?? ""}</td>
                <td class="code {row.right ? (row.right.origin === '+' ? 'add' : '') : 'blank'}" oncontextmenu={(e) => lineMenu(e, h, row.ri)}>{@render sideCode(h, row.right, row.ri)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {:else}
        <div class="lines">
          {#each hunk.lines as _, l}
            {@render line(h, l)}
          {/each}
        </div>
      {/if}
    {/each}
    <div class="tail"></div>
  {/if}
</div>

  {#if loading || (asked && diff?.heldBack)}
    <div class="loading" class:blank={!diff || diff.heldBack}><span class="spinner"></span>Loading changes…</div>
  {/if}

  {#if count && mode !== "readonly"}
    <div class="selbar">
      <span>{count} line{count === 1 ? "" : "s"} selected</span>
      {#if mode === "unstaged"}
        <button class="btn small danger" onclick={() => fire("discard", selection())}>Discard</button>
      {/if}
      <button class="btn small primary" onclick={() => fire(primary, selection())}>{primary === "stage" ? "Stage" : "Unstage"} lines</button>
      <button class="btn small ghost" onclick={() => copy(selected)}>Copy</button>
      <button class="btn small ghost" onclick={() => (selected = new Set())} aria-label="Clear selection"><Icon name="x" size={13} /></button>
    </div>
  {/if}
</div>

<style>
  .wrap { position: relative; display: flex; flex-direction: column; height: 100%; container: diff / inline-size; }
  .diff { position: relative; flex: 1; min-height: 0; overflow: auto; background: var(--surface); font-size: calc(var(--cs) * 12); line-height: 1.6; }
  .hunk-head {
    position: sticky; top: 0; z-index: 1; display: flex; align-items: center; gap: 10px;
    padding: 4px 8px 4px 12px; background: var(--surface-2); border-block: 1px solid var(--line-soft);
    font-family: var(--font-ui); font-size: calc(var(--fs) * 12); color: var(--ink-3);
  }
  .hunk-head:first-child { border-top: 0; }
  .range { font-family: var(--font-mono); font-size: calc(var(--cs) * 11); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; flex: 0 1 auto; }
  .ctx { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-family: var(--font-mono); font-size: calc(var(--cs) * 11); color: var(--ink-2); }
  .hbtn {
    display: inline-flex; align-items: center; gap: 4px; height: 22px; padding: 0 8px;
    border-radius: 5px; font-weight: 600; color: var(--ink-2); border: 1px solid transparent;
    white-space: nowrap; flex: none;
  }
  /* A narrow diff keeps the hunk buttons on one line: just their icons. */
  @container diff (max-width: 27.5rem) { .hbtn .lbl { display: none; } .hbtn { padding: 0 5px; } }
  .hbtn:hover { background: var(--surface); border-color: var(--line); color: var(--ink); }
  .hbtn.strong { color: var(--accent); }

  .lines { min-width: max-content; }
  .line { display: grid; grid-template-columns: var(--nwo) var(--nwn) 18px 1fr; white-space: pre; }
  .interactive .line.add, .interactive .line.del { cursor: pointer; }
  .no { color: var(--ink-3); text-align: right; padding-right: 8px; font-size: calc(var(--cs) * 11); opacity: 0.85; }
  .sign { text-align: center; color: var(--ink-3); }
  .code { padding-right: 24px; tab-size: 4; user-select: text; }
  .interactive .code { user-select: none; }
  .line.add { background: var(--add-bg); }
  .line.add .sign, .line.add .no { color: var(--add-ink); }
  .line.del { background: var(--del-bg); }
  .line.del .sign, .line.del .no { color: var(--del-ink); }
  .line.sel { box-shadow: inset 3px 0 0 var(--accent); }
  .line.add.sel { background: var(--add-bg-strong); }
  .line.del.sel { background: var(--del-bg-strong); }
  .eof { color: var(--del-ink); margin-left: 4px; }

  table.split { width: 100%; border-collapse: collapse; table-layout: fixed; }
  table.split td { white-space: pre-wrap; word-break: break-all; vertical-align: top; padding: 0; }
  table.split td.no:first-child { width: var(--nwo); }
  table.split td.no { width: var(--nwn); }
  table.split td.code { padding: 0 10px 0 6px; border-right: 1px solid var(--line-soft); }
  table.split td.add { background: var(--add-bg); }
  table.split td.del { background: var(--del-bg); }
  table.split td.blank { background: repeating-linear-gradient(135deg, transparent 0 5px, var(--line-soft) 5px 6px); }

  .tail { height: 60px; }

  /* Virtualized rendering for big diffs: fixed row heights. */
  .count { font-size: calc(var(--fs) * 11); white-space: nowrap; }
  .vspace { position: relative; }
  .vwin { position: absolute; top: 0; left: 0; right: 0; will-change: transform; }
  .v .hunk-head { height: var(--hh); position: static; border-top: 1px solid var(--line-soft); }
  .v .line, .v .prow { height: var(--lh); line-height: var(--lh); overflow: hidden; }
  .vpin { position: sticky; top: 0; left: 0; height: 0; z-index: 2; }
  .vpin > .hunk-head { position: absolute; top: 0; left: 0; right: 0; }
  .vspace.vsplit { width: 100%; }
  .prow { display: grid; grid-template-columns: var(--nwo) minmax(0, 1fr) var(--nwn) minmax(0, 1fr); white-space: pre; }
  .prow .code { overflow: hidden; text-overflow: ellipsis; padding: 0 10px 0 6px; border-right: 1px solid var(--line-soft); }
  .prow .code.add { background: var(--add-bg); }
  .prow .code.del { background: var(--del-bg); }
  .prow .code.blank { background: repeating-linear-gradient(135deg, transparent 0 5px, var(--line-soft) 5px 6px); }
  .empty { font-family: var(--font-ui); }

  .large > div { display: flex; flex-direction: column; align-items: center; gap: 6px; max-width: 380px; }
  .large strong { margin: 4px 0 0; }
  .large p { margin: 0 0 8px; line-height: 1.5; color: var(--ink-2); }
  .large .a { color: var(--add-ink); font-family: var(--font-mono); font-size: calc(var(--cs) * 12); }
  .large .d { color: var(--del-ink); font-family: var(--font-mono); font-size: calc(var(--cs) * 12); }
  .large small { margin-top: 8px; font-size: calc(var(--fs) * 11.5); color: var(--ink-3); }
  .licon { display: grid; place-items: center; width: 44px; height: 44px; border-radius: 12px; background: var(--surface-2); border: 1px solid var(--line-soft); color: var(--ink-2); }
  .loading {
    position: absolute; inset: 0; z-index: 3; display: grid; place-content: center; grid-auto-flow: column; gap: 10px; align-items: center;
    background: color-mix(in srgb, var(--surface) 70%, transparent); color: var(--ink-2);
    font-family: var(--font-ui); font-size: calc(var(--fs) * 13);
    /* Quick diffs never flash the overlay. */
    opacity: 0; animation: show 0.1s 0.15s forwards;
  }
  .loading.blank { background: var(--surface); }
  @keyframes show { to { opacity: 1; } }
  @media (prefers-reduced-motion: reduce) { .loading { opacity: 1; } }
  .spinner { --d: 14px; }
  .selbar {
    position: absolute; bottom: 16px; left: 50%; translate: -50% 0; width: max-content; display: flex; align-items: center; gap: 8px;
    padding: 6px 6px 6px 14px; border-radius: 10px; background: var(--surface); border: 1px solid var(--line);
    box-shadow: var(--shadow-pop); font-family: var(--font-ui); font-weight: 600; z-index: 2; font-size: calc(var(--fs) * 12);
    animation: pop 0.12s ease-out;
  }
  @keyframes pop { from { translate: -50% 6px; opacity: 0; } }
  /* Invisible characters (lib/blanks.ts), drawn behind the text they are. */
  .code :global(.sp) { background: radial-gradient(circle at center, color-mix(in srgb, var(--ink-3) 75%, transparent) 0.09em, transparent 0.12em) 0 50% / 1ch 1em repeat-x; }
  .code :global(.tab) { background: linear-gradient(color-mix(in srgb, var(--ink-3) 55%, transparent) 0 0) 0.25ch 50% / calc(100% - 0.9ch) 1px no-repeat; border-right: 2px solid color-mix(in srgb, var(--ink-3) 45%, transparent); margin-right: -2px; }
  .code :global(.odd)::before {
    content: attr(data-c); margin: 0 1px; padding: 0 3px; border-radius: 3px; font-size: 0.75em; font-weight: 700;
    background: var(--warn-soft); color: var(--warn);
  }
  .code :global(mark.wd) { background: none; color: inherit; border-radius: 3px; }
  .line.del .code :global(mark.wd), .code.del :global(mark.wd) { background: var(--del-bg-strong); box-shadow: 0 0 0 1px var(--del-bg-strong); }
  .line.add .code :global(mark.wd), .code.add :global(mark.wd) { background: var(--add-bg-strong); box-shadow: 0 0 0 1px var(--add-bg-strong); }
</style>
