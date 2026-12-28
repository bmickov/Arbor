<script lang="ts">
  // Who last changed each line of a file, and when: at the newest commit, or
  // going back through time, one change at a time. Only the lines in view
  // are in the page, so long files stay fast.
  import { api, type Blame, type BlameHunk } from "../lib/api";
  import { authorHue, basename, fullDate, initials, relTime } from "../lib/format";
  import { Finder, searchable } from "../lib/find.svelte";
  import { Highlighter, languageFor } from "../lib/highlight";
  import { revealLine } from "../lib/rows";
  import { app, plainError } from "../lib/state.svelte";
  import { menu } from "../lib/ui.svelte";
  import FindBar from "./FindBar.svelte";
  import Icon from "./Icon.svelte";

  import { untrack } from "svelte";

  let { path, rev = null, onpick }: {
    path: string;
    /** The commit to blame it at (null: the newest). */
    rev?: string | null;
    /** Show a commit. */
    onpick: (oid: string) => void;
  } = $props();

  // Where we are, and where we came from: "before this change" goes one
  // further back, Back returns to the same place.
  interface Stop { path: string; rev: string | null; line: number; top: number }
  // svelte-ignore state_referenced_locally (a new file or commit makes a new view)
  let trail = $state.raw<Stop[]>([{ path, rev, line: 0, top: 0 }]);
  const here = $derived(trail[trail.length - 1]);

  let blame = $state.raw<Blame | null>(null);
  let blamed = $state.raw<Stop | null>(null);
  let error = $state<string | null>(null);
  $effect(() => {
    const h = here;
    api.blame(app.path, h.path, h.rev).then((b) => {
      if (here !== h) return;
      blame = b;
      blamed = h;
      error = null;
    }).catch((e) => here === h && (error = plainError(e)));
  });

  const lineH = $derived(Math.round(app.settings.codeSize * 1.65));
  const digits = $derived(String(blame?.lines.length ?? 0).length);
  const widest = $derived((blame?.lines ?? []).reduce((m, l) => Math.max(m, l.length + (l.includes("\t") ? l.split("\t").length * 3 : 0)), 0));
  let scroller = $state<HTMLDivElement>();
  let scrollTop = $state(0);
  let viewH = $state(600);
  const OVERSCAN = 20;
  const first = $derived(Math.max(0, Math.floor(scrollTop / lineH) - OVERSCAN));
  const last = $derived(Math.min(blame?.lines.length ?? 0, Math.ceil((scrollTop + viewH) / lineH) + OVERSCAN));
  const finder = new Finder({
    count: () => blame?.lines.length ?? 0,
    each: (see) => void blame?.lines.every(see),
    top: () => Math.ceil(scrollTop / lineH),
    show: (l) => {
      if (scroller) revealLine(scroller, { y: l * lineH, height: lineH }, { left: scroller.querySelector<HTMLElement>(".who")?.offsetWidth });
    },
  });
  $effect(() => {
    const at = blamed;
    if (!at || !scroller) return;
    untrack(() => finder.moved());
    // Back at a place: as it was. Somewhere new: the line you came from, a
    // third of the way down.
    const top = at.top || (at.line ? Math.max(0, (at.line - 1) * lineH - scroller.clientHeight / 3) : 0);
    scroller.scrollTop = scrollTop = top;
  });

  const hl = $derived.by(() => {
    const b = blame;
    const lang = app.settings.syntax && b ? languageFor(here.path) : null;
    return lang && b ? new Highlighter(lang, (i) => b.lines[i], b.lines.length) : null;
  });

  // Each line's block of lines from one commit.
  const hunkOf = $derived.by(() => {
    const out = new Int32Array(blame?.lines.length ?? 0).fill(-1);
    blame?.hunks.forEach((h, k) => out.fill(k, h.start - 1, h.start - 1 + h.count));
    return out;
  });
  // A block's label is on its first line, or the first one in view when that
  // has scrolled away.
  const topLine = $derived(Math.ceil(scrollTop / lineH));
  const labelled = (k: number, i: number) => {
    const h = blame!.hunks[k];
    const from = h.start - 1;
    return i === Math.max(from, Math.min(topLine, from + h.count - 1));
  };

  // How recent a change is, among those in this file: 0 oldest, 1 newest.
  const ages = $derived.by(() => {
    const times = (blame?.hunks ?? []).map((h) => h.time);
    const min = Math.min(...times), max = Math.max(...times);
    return times.map((t) => (max > min ? (t - min) / (max - min) : 1));
  });

  // Who wrote how much of it. Picking someone points out their lines.
  interface Person { email: string; name: string; lines: number }
  const people = $derived.by(() => {
    const m = new Map<string, Person>();
    for (const h of blame?.hunks ?? []) {
      const p = m.get(h.email) ?? { email: h.email, name: h.author, lines: 0 };
      p.lines += h.count;
      m.set(h.email, p);
    }
    return [...m.values()].sort((a, b) => b.lines - a.lines);
  });
  const share = (p: Person) => {
    const pc = (100 * p.lines) / Math.max(1, blame?.lines.length ?? 1);
    return pc < 1 ? "<1%" : `${Math.round(pc)}%`;
  };
  let only = $state<string | null>(null);
  const SHOWN = 4;
  function morePeople(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu.under(r, people.map((p) => ({ label: p.name, hint: `${share(p)} · ${p.lines.toLocaleString()} line${p.lines === 1 ? "" : "s"}`, checked: only === p.email, action: () => (only = only === p.email ? null : p.email) })), "Who wrote it");
  }

  /** Blame the version before `h` changed these lines. */
  function before(h: BlameHunk) {
    if (!h.before) return;
    trail = [...trail.slice(0, -1), { ...here, top: scroller?.scrollTop ?? 0 }, { path: h.before.path, rev: h.before.oid, line: h.orig, top: 0 }];
  }
  const back = () => (trail = trail.slice(0, -1));
  const newest = () => (trail = [{ path, rev: null, line: 0, top: 0 }]);

  function hunkMenu(e: MouseEvent, h: BlameHunk) {
    menu.fromEvent(e, [
      { label: "Show this commit", action: () => onpick(h.oid) },
      { label: "Blame before this change", disabled: !h.before, hint: h.before ? undefined : "the file starts here", action: () => before(h) },
      { separator: true },
      { label: `Point out ${h.author}'s lines`, action: () => (only = h.email) },
      { label: "Copy commit ID", action: () => navigator.clipboard.writeText(h.oid) },
    ], `${h.short} ${h.summary}`);
  }
</script>

<div class="bv" use:searchable={finder}>
  {#if error}
    <div class="empty"><div><strong>Nothing to blame</strong>{error}</div></div>
  {:else if !blame}
    <div class="empty"><div>Loading blame…</div></div>
  {:else}
    <div class="bar">
      {#if trail.length > 1}
        <button class="btn small" onclick={back}><Icon name="back" size={12} /> Back</button>
      {/if}
      <span class="as faint">
        {here.rev ? "As of" : "Newest:"} <button class="mono plink" onclick={() => onpick(blame!.oid)} title="Show this commit">{blame.short}</button>
        <span class="ssum" title={blame.summary}>{blame.summary}</span>
        <span class="when" title={fullDate(blame.time)}>{relTime(blame.time)}</span>
        {#if here.path !== path}<span class="renamed" title={here.path}>as {basename(here.path)}</span>{/if}
      </span>
      {#if here.rev}<button class="btn small ghost" onclick={newest}>Newest</button>{/if}
      <span class="sp"></span>
      {#each people.slice(0, SHOWN) as p (p.email)}
        <button class="person" class:on={only === p.email} aria-pressed={only === p.email} title="{p.name} wrote {p.lines.toLocaleString()} of {blame.lines.length.toLocaleString()} lines. Click to point them out."
          onclick={() => (only = only === p.email ? null : p.email)}>
          <span class="av" style:--h={authorHue(p.email)}>{initials(p.name)}</span><span class="pname">{p.name}</span> <span class="faint">{share(p)}</span>
        </button>
      {/each}
      {#if people.length > SHOWN}<button class="person" onclick={morePeople}>+{people.length - SHOWN}</button>{/if}
    </div>
    {#if blame.binary}
      <div class="empty"><div><strong>Binary file</strong>There are no lines to blame.</div></div>
    {:else}
      {#if finder.open}<FindBar {finder} />{/if}
      <div class="blame mono" class:busy={blamed !== here} bind:this={scroller} bind:clientHeight={viewH} onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}
        style="--lh: {lineH}px; --nw: calc({digits}ch + 20px)">
        <div class="space" style="height: {blame.lines.length * lineH + 40}px; min-width: calc({widest}ch + {digits}ch + 360px)">
          <div class="win" style="transform: translateY({first * lineH}px)">
            {#each blame.lines.slice(first, last) as text, n (first + n)}
              {@const i = first + n}
              {@const k = hunkOf[i]}
              {@const h = blame.hunks[k]}
              {@const html = finder.mark(hl?.get(i) ?? null, text, i)}
              <div class="bl" class:start={h && h.start - 1 === i} class:odd={k % 2 === 1} class:dim={only !== null && h?.email !== only}>
                <span class="who" style:--age="{Math.round(12 + 88 * (ages[k] ?? 0))}%">
                  {#if h && labelled(k, i)}
                    <!-- svelte-ignore a11y_no_static_element_interactions -->
                    <span class="hunk" oncontextmenu={(e) => hunkMenu(e, h)}>
                      <button class="hc" title="{h.summary}\n{h.author}, {fullDate(h.time)}\n{h.short}" onclick={() => onpick(h.oid)}>
                        <span class="av" style:--h={authorHue(h.email)}>{initials(h.author)}</span>
                        <span class="hs">{h.summary}</span>
                        <span class="age">{relTime(h.time)}</span>
                      </button>
                      {#if h.before}
                        <button class="prev" onclick={() => before(h)} title="Blame before this change" aria-label="Blame before this change"><Icon name="history" size={12} /></button>
                      {/if}
                    </span>
                  {/if}
                </span>
                <span class="no">{i + 1}</span>
                <span class="code">{#if html != null}{@html html}{:else}{text}{/if}</span>
              </div>
            {/each}
          </div>
        </div>
      </div>
    {/if}
  {/if}
</div>

<style>
  .bv { flex: 1; min-height: 0; display: flex; flex-direction: column; }
  .bar {
    display: flex; align-items: center; gap: 4px; flex: none; min-height: 40px; padding: 0 12px 0 14px;
    border-bottom: 1px solid var(--line-soft); font-size: calc(var(--fs) * 12);
  }
  .bar .btn { margin-right: 6px; }
  .as { display: flex; align-items: baseline; gap: 6px; min-width: 0; white-space: nowrap; }
  .plink { color: var(--accent); font-size: calc(var(--cs) * 11.5); }
  .plink:hover { text-decoration: underline; }
  .ssum { color: var(--ink-2); min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .when { flex: none; }
  .renamed { color: var(--lane-3); overflow: hidden; text-overflow: ellipsis; }
  .sp { flex: 1; min-width: 12px; }
  .person { display: inline-flex; align-items: center; gap: 5px; flex: none; height: 24px; padding: 0 8px 0 5px; border-radius: 12px; color: var(--ink-2); white-space: nowrap; }
  .person:hover { background: var(--surface-2); }
  .person.on { background: var(--sel); color: var(--ink); }
  .pname { max-width: 120px; overflow: hidden; text-overflow: ellipsis; }

  .blame { flex: 1; min-height: 0; overflow: auto; font-size: calc(var(--cs) * 12); }
  .blame.busy { opacity: 0.6; }
  .space { position: relative; }
  .win { position: absolute; top: 0; left: 0; right: 0; }
  .bl { display: grid; grid-template-columns: 300px var(--nw) 1fr; height: var(--lh); line-height: var(--lh); white-space: pre; }
  .bl.odd { background: var(--surface-2); }
  .bl.start { box-shadow: inset 0 1px 0 var(--line-soft); }
  .bl.dim .code, .bl.dim .no { opacity: 0.38; }
  .bl.dim .hunk { opacity: 0.5; }
  /* Stays put while long lines scroll sideways. The strip down its edge says
     how recent each change is: the stronger, the newer. */
  .who {
    position: sticky; left: 0; z-index: 1; overflow: hidden; font-family: var(--font-ui); background: var(--surface);
    border-right: 3px solid color-mix(in srgb, var(--accent) var(--age), var(--line-soft));
  }
  .bl.odd .who { background: var(--surface-2); }
  .hunk { display: flex; align-items: center; height: var(--lh); }
  .hc { display: flex; align-items: center; gap: 6px; flex: 1; min-width: 0; height: 100%; padding: 0 8px; text-align: left; }
  .hc:hover .hs { color: var(--accent); text-decoration: underline; }
  .av {
    width: 16px; height: 16px; border-radius: 50%; flex: none; display: grid; place-items: center; font-size: calc(var(--fs) * 8); font-weight: 700; line-height: 1;
    background: hsl(var(--h) var(--av-bg-s) var(--av-bg-l)); color: hsl(var(--h) var(--av-ink-s) var(--av-ink-l));
  }
  .hs { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; font-size: calc(var(--fs) * 12); }
  .age { color: var(--ink-3); font-size: calc(var(--fs) * 11); }
  .prev { display: none; place-items: center; flex: none; width: 20px; height: 18px; margin-right: 4px; border-radius: 4px; color: var(--ink-3); }
  .hunk:hover .prev, .prev:focus-visible { display: grid; }
  .hunk:hover .age { display: none; }
  .prev:hover { background: var(--surface-3); color: var(--ink); }
  .no { color: var(--ink-3); text-align: right; padding-right: 12px; font-size: calc(var(--cs) * 11); user-select: none; }
  .code { user-select: text; padding-right: 20px; tab-size: 4; }
  @media (max-width: 900px) { .bl { grid-template-columns: 210px var(--nw) 1fr; } .pname { display: none; } }
</style>
