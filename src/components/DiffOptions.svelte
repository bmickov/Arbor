<script lang="ts">
  // How diffs are shown, from beside them (as in Fork or GitHub Desktop):
  // the whole file or just around the changes, whitespace, side by side.
  // The same settings as in Preferences → Diffs & Git, for every diff.
  import { finding } from "../lib/find.svelte";
  import { keyText } from "../lib/platform";
  import { app } from "../lib/state.svelte";
  import { menu, type MenuItem } from "../lib/ui.svelte";
  import Icon from "./Icon.svelte";

  /** `split`: offer side by side (it applies to read-only diffs). */
  let { split = false }: { split?: boolean } = $props();
  const s = $derived(app.settings);
  const changed = $derived(s.fullFile || s.ignoreWhitespace || s.showBlanks || (split && s.splitDiff));

  function toggle(k: "fullFile" | "ignoreWhitespace" | "showBlanks" | "splitDiff") {
    app.settings[k] = !app.settings[k];
    app.saveSettings();
  }

  function open(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const items: MenuItem[] = [
      { label: "Show the entire file", checked: s.fullFile, action: () => toggle("fullFile") },
      { label: "Ignore whitespace", checked: s.ignoreWhitespace, action: () => toggle("ignoreWhitespace") },
      { label: "Show spaces and tabs", checked: s.showBlanks, action: () => toggle("showBlanks") },
      ...(split ? [{ label: "Side by side", checked: s.splitDiff, action: () => toggle("splitDiff") } as MenuItem] : []),
      { separator: true },
      { label: "Lines around each change", header: true },
      ...[1, 3, 6, 10].map((n) => ({
        label: `${n} line${n === 1 ? "" : "s"}`, checked: !s.fullFile && s.context === n, disabled: s.fullFile,
        action: () => { app.settings.context = n; app.saveSettings(); },
      })),
    ];
    menu.open(Math.max(8, r.right - 240), r.bottom + 4, items, null, { minWidth: 240, flipY: r.top - 4 });
  }
</script>

<button class="dopts" onclick={() => finding.any()} title={keyText("Find in these changes (Ctrl+Alt+F)")} aria-label="Find in these changes">
  <Icon name="search" size={13} />
</button>
<button class="dopts" class:on={changed} onclick={open} title="How diffs are shown" aria-label="How diffs are shown" aria-haspopup="menu">
  <Icon name="settings" size={13} />
</button>

<style>
  .dopts { display: grid; place-items: center; width: 24px; height: 24px; border-radius: 5px; color: var(--ink-3); flex: none; }
  .dopts:hover { background: var(--surface-3); color: var(--ink); }
  /* Something other than the defaults is on: say so quietly. */
  .dopts.on { color: var(--accent); }
</style>
