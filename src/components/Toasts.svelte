<script lang="ts">
  import { toasts } from "../lib/ui.svelte";
  import Icon from "./Icon.svelte";
</script>

<div class="toasts" aria-live="polite">
  {#each toasts.list as t (t.id)}
    <div class="toast {t.kind}" role="status" onpointerenter={() => toasts.hold(t.id)} onpointerleave={() => toasts.release(t.id)}>
      {#if t.kind !== "info"}<span class="kind"><Icon name={t.kind === "error" ? "warning" : "check"} size={15} /></span>{/if}
      <span class="text">{t.text}</span>
      {#if t.action}
        <button class="btn small" onclick={() => { t.action!.run(); toasts.dismiss(t.id); }}>{t.action.label}</button>
      {/if}
      <button class="close" aria-label="Dismiss" onclick={() => toasts.dismiss(t.id)}><Icon name="x" size={14} /></button>
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed; right: 16px; bottom: 16px; z-index: 120;
    display: flex; flex-direction: column; gap: 8px; align-items: flex-end; pointer-events: none;
  }
  /* A raised card in the theme's own colours (not an inverted slab, which
     glares on a dark theme), with an icon that says how it went. */
  .toast {
    pointer-events: auto; display: flex; align-items: flex-start; gap: 10px;
    max-width: 460px; padding: 9px 8px 9px 14px; border-radius: 10px;
    background: color-mix(in srgb, var(--surface) 94%, var(--ink)); color: var(--ink);
    border: 1px solid var(--line); box-shadow: var(--shadow-pop);
    animation: slide 0.16s ease-out;
  }
  @keyframes slide { from { transform: translateY(8px); opacity: 0; } }
  .kind { display: grid; place-items: center; flex: none; height: calc(var(--fs) * 19); margin-left: -2px; }
  .success .kind { color: var(--add-ink); }
  .error .kind { color: var(--danger); }
  .toast.error { border-color: color-mix(in srgb, var(--danger) 45%, var(--line)); }
  .text { white-space: pre-wrap; user-select: text; padding-top: 1px; line-height: 1.45; align-self: center; }
  .btn.small { flex: none; }
  .close { flex: none; display: grid; place-items: center; width: 24px; height: 24px; border-radius: 5px; color: var(--ink-3); }
  .close:hover { background: var(--surface-3); color: var(--ink); }
</style>
