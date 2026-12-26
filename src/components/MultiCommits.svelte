<script lang="ts">
  // Several commits selected in History (Ctrl+click, Shift+click), as in Fork
  // or Tower: what can be done with all of them at once and, when they
  // follow one another, everything they changed together.
  import * as act from "../lib/actions";
  import { api, type CommitRow, type Comparison, type FileDiff } from "../lib/api";
  import { basename, dirname, relTime, fullDate, STATUS_GLYPH } from "../lib/format";
  import { app } from "../lib/state.svelte";
  import { keyText } from "../lib/platform";
  import { arrows } from "../lib/rows";
  import { menu } from "../lib/ui.svelte";
  import DiffView from "./DiffView.svelte";
  import DiffOptions from "./DiffOptions.svelte";
  import Icon from "./Icon.svelte";
  import Splitter from "./Splitter.svelte";

  let { rows, onpick }: {
    /** The selected commits, newest first (as History lists them). */
    rows: CommitRow[];
    /** Show just this one. */
    onpick: (oid: string) => void;
  } = $props();

  const n = $derived(rows.length);
  const head = $derived(app.headBranch ?? "HEAD");
  const canSquash = $derived(act.contiguousRewritable(rows));
  const rw = $derived(new Set(act.rewritable().map((c) => c.oid)));
  const canRemove = $derived(rows.every((c) => rw.has(c.oid)));
  const merges = $derived(rows.some((c) => c.parents.length > 1));

  // When each commit's parent is the next one selected, together they're a
  // stretch of history: the changes from before the oldest to the newest.
  // Two commits anywhere compare with each other instead, as in GitKraken:
  // what changed from the older to the newer.
  const span = $derived.by((): { base: string; target: string; between: boolean } | null => {
    const run = rows.every((r, i) => i + 1 === rows.length || r.parents[0] === rows[i + 1].oid);
    const oldest = rows[rows.length - 1];
    if (run && oldest.parents[0]) return { base: oldest.parents[0], target: rows[0].oid, between: false };
    if (rows.length === 2) return { base: rows[1].oid, target: rows[0].oid, between: true };
    return null;
  });

  let cmp = $state.raw<Comparison | null>(null);
  let cmpFor = $state("");
  let failed = $state(false);
  let file = $state<string | null>(null);
  let diff = $state.raw<FileDiff | null>(null);
  let diffKey = $state("");

  $effect(() => {
    const s = span;
    const repo = app.path;
    const key = s ? `${repo}|${s.base}..${s.target}` : "";
    if (key === cmpFor) return;
    cmpFor = key;
    cmp = null;
    file = null;
    diff = null;
    failed = false;
    if (!s) return;
    api.compareBranches(repo, s.base, s.target, true)
      .then((c) => {
        if (cmpFor !== key) return;
        cmp = c;
        file = c.files[0]?.path ?? null;
      })
      .catch(() => cmpFor === key && (failed = true));
  });

  const wanted = $derived(span && file ? `${app.path}|range:${span.base}..${span.target}|${file}` : "");
  $effect(() => {
    const s = span, f = file, key = wanted;
    if (!s || !f) return;
    let last = true;
    api.compareFileDiff(app.path, s.base, s.target, f, app.diffSettingsFor(key), true).then((d) => {
      if (!last) return;
      diff = d;
      diffKey = key;
    }).catch(() => {});
    return () => (last = false);
  });
  function fileMenu(e: MouseEvent, path: string) {
    menu.fromEvent(e, [
      { label: "File history & blame", action: () => ((app.fileHistoryAt = span?.target ?? null), (app.fileHistoryPath = path)) },
      { label: app.settings.editor ? `${act.openLabel()} (current version)` : "Open current version", action: () => act.openInEditor(path) },
      { separator: true },
      { label: "Copy path", action: () => navigator.clipboard.writeText(path) },
    ], basename(path));
  }

  const totals = $derived(cmp ? cmp.files.reduce((t, f) => [t[0] + f.additions, t[1] + f.deletions], [0, 0]) : [0, 0]);
</script>

<div class="mc">
  <div class="top" class:sized={!!span} style:height={span ? `${app.size("multi.top", 300)}px` : null}>
    <div class="head">
      <div class="title">
        <h2>{n} commits selected</h2>
        <button class="btn small ghost" onclick={() => act.copyIds(rows)} title="Copy their full IDs, one per line">Copy IDs</button>
      </div>
      <p class="faint">{keyText("Ctrl+click to add or remove one, Shift+click for a range, Esc for just one.")}</p>
      <div class="acts">
        <button class="btn small primary" onclick={() => act.cherryPickMany(rows)} disabled={merges} title={merges ? "Merge commits can't be cherry-picked with others" : `Copy their changes onto ${head}, oldest first`}>
          <Icon name="commit" size={13} /> Cherry-pick into {head}</button>
        <button class="btn small" onclick={() => act.revertMany(rows)} disabled={merges}>Revert…</button>
        <button class="btn small" onclick={() => act.squashCommits(rows)} disabled={!canSquash}
          title={canSquash ? "Combine them into one commit" : "Select commits next to each other on the current branch"}>Squash…</button>
        <button class="btn small" onclick={() => act.dropCommits(rows)} disabled={!canRemove}
          title={canRemove ? "Take them out of the branch" : "Only commits on the current branch, since its last merge"}>Remove…</button>
      </div>
    </div>

    <div class="commits">
      {#each rows as c (c.oid)}
        <button class="crow" onclick={() => onpick(c.oid)} title="Show only this commit">
          <span class="mono short">{c.short}</span>
          <span class="summary">{c.summary}</span>
          <span class="by">{c.author}</span>
          <span class="when" title={fullDate(c.time)}>{relTime(c.time)}</span>
        </button>
      {/each}
    </div>

    {#if span}
      <div class="fsum faint">
        {#if cmp}
          <span>{span.between ? `From ${rows[1].short} to ${rows[0].short}` : "Together"}: {cmp.files.length} file{cmp.files.length === 1 ? "" : "s"} changed · <span class="plus">+{totals[0]}</span> <span class="minus">−{totals[1]}</span></span>
          <span class="sp"></span>
          <DiffOptions split />
        {:else if failed}
          <span>Couldn't work out their combined changes.</span>
        {:else}
          <span>Working out their combined changes…</span>
        {/if}
      </div>
      {#if cmp}
        <div class="files" use:arrows={".file"}>
          {#each cmp.files as f (f.path)}
            <button class="file" class:sel={file === f.path} tabindex={file === f.path ? 0 : -1} onclick={() => (file = f.path)} oncontextmenu={(e) => fileMenu(e, f.path)} title={f.oldPath ? `${f.oldPath} → ${f.path}` : f.path}>
              <span class="st {f.status}">{STATUS_GLYPH[f.status]}</span>
              <span class="name"><b>{basename(f.path)}</b><span class="dir">{dirname(f.path)}</span></span>
              {#if !f.binary}<span class="counts mono"><span class="plus">+{f.additions}</span> <span class="minus">−{f.deletions}</span></span>{/if}
            </button>
          {/each}
        </div>
      {/if}
    {:else}
      <p class="note faint">These commits don't follow one another, so their changes aren't shown together. Select a run of consecutive commits to see everything they changed.</p>
    {/if}
  </div>

  {#if span}
    <Splitter id="multi.top" axis="y" min={160} keep={140} />
    <div class="diff">
      <DiffView {diff} mode="readonly" split={app.settings.splitDiff}
        subject={diffKey} loading={!!wanted && diffKey !== wanted} onshowall={() => app.largeDiffs.add(wanted)}
        image={{ old: span.base, new: span.target }} />
    </div>
  {/if}
</div>

<style>
  .mc { display: flex; flex-direction: column; height: 100%; min-height: 0; }
  .top { display: flex; flex-direction: column; flex: none; min-height: 0; overflow: auto; }
  .top:not(.sized) { flex: 1; }
  .head { padding: 14px 16px 12px; border-bottom: 1px solid var(--line-soft); display: flex; flex-direction: column; gap: 6px; flex: none; }
  h2 { margin: 0; font-size: calc(var(--fs) * 15); font-weight: 700; }
  .head p { margin: 0; font-size: calc(var(--fs) * 12); }
  .title { display: flex; align-items: center; gap: 8px; }
  .title h2 { flex: 1; min-width: 0; }
  .title .btn { margin: -4px -6px -4px 0; }
  .acts { display: flex; flex-wrap: wrap; gap: 6px; margin-top: 4px; }
  .fsum .sp { flex: 1; }
  .commits { padding: 6px; border-bottom: 1px solid var(--line-soft); flex: none; max-height: 40%; overflow: auto; }
  .top:not(.sized) .commits { max-height: none; border-bottom: 0; }
  .crow {
    display: grid; grid-template-columns: auto 1fr auto auto; align-items: center; gap: 10px;
    width: 100%; height: 26px; padding: 0 8px; border-radius: 5px; text-align: left;
  }
  .crow:hover { background: var(--surface-2); }
  .short { font-size: calc(var(--cs) * 11.5); color: var(--ink-3); }
  .summary { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .by, .when { font-size: calc(var(--fs) * 12); color: var(--ink-3); white-space: nowrap; }
  .by { max-width: 14ch; overflow: hidden; text-overflow: ellipsis; }
  .note { margin: 0; padding: 12px 16px; font-size: calc(var(--fs) * 12); line-height: 1.5; }
  .fsum { font-size: calc(var(--fs) * 12); padding: 6px 8px 2px 14px; flex: none; display: flex; align-items: center; min-height: 32px; }
  .files { padding: 2px 6px 6px; flex: 1 0 60px; overflow: auto; }
  .file { display: flex; align-items: center; gap: 8px; width: 100%; height: 26px; padding: 0 8px; border-radius: 5px; text-align: left; }
  .file:hover { background: var(--surface-2); }
  .file.sel { background: var(--sel); }
  .st {
    width: 16px; height: 16px; border-radius: 4px; flex: none; display: grid; place-items: center;
    font-size: calc(var(--fs) * 10); font-weight: 700; font-family: var(--font-mono); color: var(--ink-2); background: var(--surface-3);
  }
  .st.added, .st.untracked { color: var(--add-ink); background: var(--add-bg-strong); }
  .st.deleted { color: var(--del-ink); background: var(--del-bg-strong); }
  .st.modified { color: var(--lane-1); background: color-mix(in srgb, var(--lane-1) 18%, transparent); }
  .st.renamed { color: var(--lane-3); background: color-mix(in srgb, var(--lane-3) 18%, transparent); }
  .name { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .name b { font-weight: 600; }
  .dir { margin-left: 0.4em; color: var(--ink-3); font-size: calc(var(--fs) * 12); }
  .counts { font-size: calc(var(--cs) * 11); white-space: nowrap; }
  .plus { color: var(--add-ink); }
  .minus { color: var(--del-ink); }
  .diff { flex: 1; min-height: 0; }
</style>
