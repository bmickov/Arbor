<script lang="ts">
  import { keyText } from "../lib/platform";
  import { menu } from "../lib/ui.svelte";

  let el = $state<HTMLDivElement>();
  let pos = $state({ x: 0, y: 0 });
  let active = $state(-1);

  const choosable = (i: number) => {
    const it = menu.items[i];
    return !!it && !it.separator && !it.header && !it.disabled;
  };

  $effect(() => {
    if (!menu.items.length || !el) return;
    // Keep the menu on screen.
    const r = el.getBoundingClientRect();
    pos = {
      x: Math.max(6, Math.min(menu.x, window.innerWidth - r.width - 6)),
      y: menu.y + r.height > window.innerHeight - 6 ? Math.max(6, (menu.flipY ?? menu.y) - r.height) : menu.y,
    };
    // A list of choices (and nothing else) opens on the current one. (Read
    // from a local: this must not re-run, and reset, as the arrow keys move
    // `active`.)
    const choices = menu.items.every((it) => it.separator || it.header || it.checked !== undefined);
    const start = choices ? menu.items.findIndex((it) => it.checked) : -1;
    active = start;
    el.focus();
    if (start >= 0) el.querySelectorAll("button")[buttonIndex(start)]?.scrollIntoView({ block: "nearest" });
  });

  /** The position among the buttons of item i (separators and headers aren't buttons). */
  const buttonIndex = (i: number) => menu.items.slice(0, i).filter((it) => !it.separator && !it.header).length;

  function choose(i: number) {
    const it = menu.items[i];
    if (!choosable(i)) return;
    menu.close();
    it.action?.();
  }

  function moveTo(i: number) {
    active = i;
    el?.querySelectorAll("button")[buttonIndex(i)]?.scrollIntoView({ block: "nearest" });
  }

  // Typing jumps to the next item starting with what was typed.
  let typed = "";
  let typedAt = 0;

  function key(e: KeyboardEvent) {
    const n = menu.items.length;
    // Handled here: Escape closing a menu shouldn't also clear a selection behind it.
    if (e.key === "Escape" || e.key === "Tab") { e.stopPropagation(); e.preventDefault(); return menu.close(); }
    // Space chooses, unless it's part of a name being typed.
    const typing = performance.now() - typedAt < 700;
    if (e.key === "Enter" || (e.key === " " && active >= 0 && !typing)) { e.preventDefault(); return choose(active); }
    if (e.key === "Home" || e.key === "End") {
      e.preventDefault();
      const order = [...Array(n).keys()];
      const i = (e.key === "Home" ? order : order.reverse()).find(choosable);
      if (i !== undefined) moveTo(i);
      return;
    }
    if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      const now = performance.now();
      typed = now - typedAt < 700 ? typed + e.key.toLowerCase() : e.key.toLowerCase();
      typedAt = now;
      for (let k = typed.length > 1 ? 0 : 1; k <= n; k++) {
        const i = (Math.max(active, 0) + k) % n;
        if (choosable(i) && (menu.items[i].label ?? "").toLowerCase().startsWith(typed)) return moveTo(i);
      }
      return;
    }
    const dir = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (!dir) return;
    e.preventDefault();
    for (let k = 1; k <= n; k++) {
      const i = (active + dir * k + n * 2) % n;
      if (choosable(i)) {
        moveTo(i);
        break;
      }
    }
  }
</script>

{#if menu.items.length}
  <!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
  <div class="scrim" onpointerdown={() => menu.close()} oncontextmenu={(e) => { e.preventDefault(); menu.close(); }}></div>
  <div class="menu" class:choices={menu.items.some((it) => it.checked)} role="menu" tabindex="-1" bind:this={el}
    style:left="{pos.x}px" style:top="{pos.y}px" style:min-width={menu.minWidth ? `${menu.minWidth}px` : null} onkeydown={key}>
    {#if menu.title}<div class="title">{menu.title}</div>{/if}
    {#each menu.items as it, i}
      {#if it.separator}
        {#if i > 0 && i < menu.items.length - 1 && !menu.items[i - 1].separator}<div class="sep"></div>{/if}
      {:else if it.header}
        <div class="header">{it.label}</div>
      {:else}
        <button role={it.checked !== undefined ? "menuitemradio" : "menuitem"} aria-checked={it.checked}
          class:danger={it.danger} class:active={i === active} class:checked={it.checked} disabled={it.disabled} onclick={() => choose(i)} onpointerenter={() => (active = i)}>
          <span class="label">{it.label}</span>
          {#if it.hint}<span class="hint">{keyText(it.hint)}</span>{/if}
        </button>
      {/if}
    {/each}
  </div>
{/if}

<style>
  .scrim { position: fixed; inset: 0; z-index: 90; }
  .menu {
    position: fixed; z-index: 91; min-width: 220px; max-width: 420px;
    /* A long menu scrolls instead of running off the window. */
    max-height: calc(100vh - 12px); overflow-y: auto; overscroll-behavior: contain;
    padding: 5px; border-radius: 8px; background: var(--surface);
    border: 1px solid var(--line); box-shadow: var(--shadow-pop); outline: none;
    animation: pop 0.09s ease-out;
  }
  /* A quick fade in, as menus open on macOS and in VS Code: no slide, so the
     item under the pointer is where it will stay. */
  @keyframes pop { from { opacity: 0; } }
  .title {
    padding: 4px 8px 6px; color: var(--ink-3); font-size: calc(var(--fs) * 12);
    white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 400px;
  }
  button {
    display: flex; width: 100%; justify-content: space-between; gap: 16px; align-items: center;
    padding: 5px 8px; border-radius: 5px; text-align: left;
  }
  button.active:not(:disabled) { background: var(--accent); color: var(--accent-ink); }
  .label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  /* A list of choices: room on the left for the mark on the current one. */
  .choices button { position: relative; padding-left: 24px; }
  .choices button.checked::before {
    content: ""; position: absolute; left: 9px; top: 50%; width: 4px; height: 8px; margin-top: -6px;
    border: solid currentColor; border-width: 0 2px 2px 0; rotate: 45deg;
  }
  .choices button.checked:not(.active) { color: var(--accent); font-weight: 600; }
  .header {
    padding: 6px 8px 3px; color: var(--ink-3); font-size: calc(var(--fs) * 11.5); font-weight: 700;
  }
  .choices .header { padding-left: 24px; }
  .header:not(:first-child) { margin-top: 4px; border-top: 1px solid var(--line-soft); padding-top: 8px; }
  button.danger { color: var(--danger); }
  button.danger.active:not(:disabled) { background: var(--danger); color: #fff; }
  .hint { flex: none; color: var(--ink-3); font-size: calc(var(--fs) * 12); white-space: nowrap; max-width: 200px; overflow: hidden; text-overflow: ellipsis; }
  button.active .hint { color: inherit; opacity: 0.8; }
  .sep { height: 1px; background: var(--line-soft); margin: 4px 2px; }
</style>
