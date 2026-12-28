<script lang="ts">
  // The search box above a diff or a file (see lib/find.svelte.ts).
  import type { Finder } from "../lib/find.svelte";
  import { keyText } from "../lib/platform";
  import Icon from "./Icon.svelte";

  let { finder }: { finder: Finder } = $props();
  let input = $state<HTMLInputElement>();
  let from: Element | null = null;

  $effect(() => {
    void finder.asked;
    if (!input) return;
    if (document.activeElement !== input) from = document.activeElement;
    input.focus({ preventScroll: true });
    input.select();
  });

  function close() {
    finder.close();
    if (from instanceof HTMLElement && from.isConnected) from.focus({ preventScroll: true });
  }
  function key(e: KeyboardEvent) {
    if (e.isComposing) return;
    if (e.key === "Escape") close();
    else if (e.key === "Enter" && !e.ctrlKey && !e.metaKey && !e.altKey) finder.step(e.shiftKey ? -1 : 1);
    else return;
    e.preventDefault();
    e.stopPropagation();
  }
</script>

<div class="find" role="search">
  <Icon name="search" size={13} />
  <input bind:this={input} value={finder.typed} oninput={(e) => finder.type(e.currentTarget.value)} onkeydown={key}
    placeholder="Find" aria-label="Find in this file" spellcheck="false" autocomplete="off" />
  <span class="said" class:none={!!finder.text && !finder.hits.length} role="status">{finder.said}</span>
  <button class="b" class:on={finder.matchCase} aria-pressed={finder.matchCase} onclick={() => finder.toggleCase()} title="Match case" aria-label="Match case">Aa</button>
  <button class="b" disabled={!finder.hits.length} onclick={() => finder.step(-1)} title={keyText("Previous (Shift+F3)")} aria-label="Previous match"><span class="up"><Icon name="down" size={12} /></span></button>
  <button class="b" disabled={!finder.hits.length} onclick={() => finder.step(1)} title={keyText("Next (F3)")} aria-label="Next match"><Icon name="down" size={12} /></button>
  <button class="b" onclick={close} title="Close (Esc)" aria-label="Close"><Icon name="x" size={12} /></button>
</div>

<style>
  .find {
    display: flex; align-items: center; gap: 2px; flex: none; padding: 5px 6px 5px 12px;
    background: var(--surface-2); border-bottom: 1px solid var(--line-soft); color: var(--ink-3);
    font-family: var(--font-ui); position: relative; z-index: 4;
  }
  .find input { flex: 1; min-width: 60px; margin-left: 6px; height: calc(var(--fs) * 26); padding: 0 8px; }
  .said { flex: none; padding: 0 8px; font-size: calc(var(--fs) * 12); font-variant-numeric: tabular-nums; white-space: nowrap; }
  .said.none { color: var(--danger); }
  .b { display: grid; place-items: center; flex: none; min-width: 24px; height: 24px; border-radius: 5px; font-size: calc(var(--fs) * 11); font-weight: 700; color: var(--ink-2); }
  .b:hover:not(:disabled) { background: var(--surface-3); color: var(--ink); }
  .b:disabled { opacity: 0.4; }
  .b.on { background: var(--accent-soft); color: var(--accent); }
  .up { display: grid; rotate: 180deg; }
</style>
