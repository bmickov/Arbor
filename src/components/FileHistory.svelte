<script lang="ts">
  import * as act from "../lib/actions";
  import { api, type FileDiff, type FileHistoryEntry } from "../lib/api";
  import { basename, fullDate, relTime } from "../lib/format";
  import { arrows } from "../lib/rows";
  import { app } from "../lib/state.svelte";
  import { dialog, menu, toasts } from "../lib/ui.svelte";
  import BlameView from "./BlameView.svelte";
  import DiffView from "./DiffView.svelte";
  import { untrack } from "svelte";
  import Icon from "./Icon.svelte";

  let { path, onclose }: { path: string; onclose: () => void } = $props();

  const tab = $derived(app.fileHistoryTab);
  let entries = $state<FileHistoryEntry[]>([]);
  let sel = $state<FileHistoryEntry | null>(null);
  let diff = $state.raw<FileDiff | null>(null);
  let diffKey = $state("");
  // The commit Blame starts at (null: the newest). A new one starts it over.
  let blameAt = $state<{ path: string; rev: string | null }>({ path: untrack(() => path), rev: null });
  let loading = $state(true);

  // Opened from a commit: start on that commit, not the newest one.
  const at = untrack(() => app.fileHistoryAt);
  app.fileHistoryAt = null;
  let listEl = $state<HTMLDivElement>();
  $effect(() => {
    const p = path;
    loading = true;
    api.fileHistory(app.path, p).then((e) => {
      entries = e;
      sel = (at && e.find((x) => x.commit.oid === at)) || e[0] || null;
      // The keyboard goes to the list: arrow keys step through the versions.
      requestAnimationFrame(() => {
        const row = listEl?.querySelector<HTMLElement>(".entry.sel");
        row?.scrollIntoView({ block: sel === e[0] ? "nearest" : "center" });
        row?.focus({ preventScroll: true });
      });
    }).catch((e) => toasts.push("error", String(e))).finally(() => (loading = false));
  });
  const dir = $derived(path.includes("/") ? path.slice(0, path.lastIndexOf("/") + 1) : "");

  $effect(() => {
    const s = sel;
    if (!s) return;
    const k = `${s.commit.oid}:${s.path}`;
    api.commitFileDiff(app.path, s.commit.oid, s.path, app.diffSettingsFor(`${app.path}|${s.commit.oid}|${s.path}`))
      .then((d) => { if (sel === s) { diff = d; diffKey = k; } })
      .catch(() => { if (sel === s) { diff = null; diffKey = k; } });
  });

  function go(oid: string) {
    onclose();
    act.selectCommit(oid);
  }
  function entryMenu(ev: MouseEvent, e: FileHistoryEntry) {
    sel = e;
    menu.fromEvent(ev, [
      { label: "Show this commit in History", action: () => go(e.commit.oid) },
      { label: "Blame the file as of here", action: () => { blameAt = { path: e.path, rev: e.commit.oid }; app.fileHistoryTab = "blame"; } },
      { separator: true },
      { label: `Restore the version from ${e.commit.short}`, disabled: diff?.status === "deleted", action: () => act.restoreFile(e.commit.oid, e.path, `as of ${e.commit.short}`) },
      { separator: true },
      { label: "Copy commit ID", action: () => navigator.clipboard.writeText(e.commit.oid) },
    ], `${e.commit.short} ${e.commit.summary}`);
  }

  // Escape closes it wherever the focus is (it opens from a menu, which
  // leaves the focus behind it); menus and dialogs on top take theirs first.
  function key(e: KeyboardEvent) {
    if (e.key === "Escape" && !e.defaultPrevented && !menu.items.length && !dialog.spec) {
      e.preventDefault();
      onclose();
    }
  }
</script>

<svelte:window onkeydown={key} />
<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="drawer" role="dialog" aria-modal="true" aria-label="History of {path}">
    <header>
      <Icon name="file" />
      <div class="title"><b>{basename(path)}</b>{#if dir}{" "}<span class="faint">{dir}</span>{/if}</div>
      <div class="tabs" role="tablist">
        <button role="tab" aria-selected={tab === "history"} class:on={tab === "history"} onclick={() => (app.fileHistoryTab = "history")}>History</button>
        <button role="tab" aria-selected={tab === "blame"} class:on={tab === "blame"} onclick={() => (app.fileHistoryTab = "blame")}>Blame</button>
      </div>
      <button class="close" onclick={onclose} aria-label="Close"><Icon name="x" /></button>
    </header>

    {#if tab === "history"}
      <div class="body">
        <div class="list" bind:this={listEl} use:arrows={".entry"}>
          {#each entries as e (e.commit.oid)}
            <button class="entry" class:sel={sel?.commit.oid === e.commit.oid} tabindex={sel?.commit.oid === e.commit.oid ? 0 : -1} onclick={() => (sel = e)} ondblclick={() => go(e.commit.oid)} oncontextmenu={(ev) => entryMenu(ev, e)}>
              <span class="sum">{e.commit.summary}</span>
              <span class="meta faint">{e.commit.author} · <span title={fullDate(e.commit.time)}>{relTime(e.commit.time)}</span> · <span class="mono">{e.commit.short}</span></span>
              {#if e.path !== path}<span class="renamed">as {e.path}</span>{/if}
            </button>
          {:else}
            <div class="empty"><div>{loading ? "Loading…" : "No commits change this file."}</div></div>
          {/each}
        </div>
        <div class="diff">
          <DiffView {diff} subject={diffKey} onshowall={() => sel && app.largeDiffs.add(`${app.path}|${sel.commit.oid}|${sel.path}`)} loading={!!sel && diffKey !== `${sel.commit.oid}:${sel.path}`} mode="readonly" split={app.settings.splitDiff} image={sel ? { old: sel.commit.parents[0] ?? null, new: sel.commit.oid } : null} />
        </div>
      </div>
    {:else}
      {#key blameAt}
        <BlameView path={blameAt.path} rev={blameAt.rev} onpick={go} />
      {/key}
    {/if}
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; z-index: 70; background: var(--backdrop); display: flex; justify-content: flex-end; }
  .drawer {
    width: min(1100px, 92vw); height: 100%; background: var(--surface); box-shadow: var(--shadow-pop);
    display: flex; flex-direction: column; animation: in 0.16s ease-out;
  }
  @keyframes in { from { translate: 24px 0; opacity: 0; } }
  header { display: flex; align-items: center; gap: 10px; padding: 10px 12px 10px 16px; border-bottom: 1px solid var(--line); }
  .title { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .tabs { display: flex; background: var(--surface-3); border-radius: 7px; padding: 2px; }
  .tabs button { padding: 4px 12px; border-radius: 5px; font-weight: 600; color: var(--ink-2); }
  .tabs button.on { background: var(--surface); color: var(--ink); box-shadow: 0 1px 2px rgba(0, 0, 0, 0.08); }
  .close { display: grid; place-items: center; width: 28px; height: 28px; border-radius: 6px; color: var(--ink-2); }
  .close:hover { background: var(--surface-3); }
  .body { flex: 1; min-height: 0; display: grid; grid-template-columns: 320px 1fr; }
  .list { overflow-y: auto; border-right: 1px solid var(--line); padding: 6px; }
  .entry { display: flex; flex-direction: column; gap: 2px; width: 100%; text-align: left; padding: 7px 10px; border-radius: 6px; }
  .entry:hover { background: var(--surface-2); }
  .entry.sel { background: var(--sel); }
  .sum { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .meta { font-size: calc(var(--fs) * 12); }
  .renamed { font-size: calc(var(--fs) * 11); color: var(--lane-3); }
  .diff { min-width: 0; min-height: 0; }
</style>
