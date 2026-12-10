<!--
  A drop-down list drawn by Arbor, in place of <select>: the system draws a
  select's open list itself, at its own size and in its own colours (white,
  even on a dark theme), so it ignored the theme and the interface zoom.
  This opens Arbor's menu instead, as wide as the box, on the current choice,
  with type-to-find and the arrow keys.
-->
<script module lang="ts">
  export interface Choice<T> {
    value: T;
    label: string;
    /** Starts a group of choices with this heading. */
    group?: string;
    disabled?: boolean;
    /** Shown on hover. */
    title?: string;
  }
</script>

<script lang="ts" generics="V extends string | number">
  import { menu, type MenuItem } from "../lib/ui.svelte";

  let {
    value = $bindable(),
    choices,
    onchange,
    label,
    placeholder = "Choose…",
    disabled = false,
    class: cls = "",
    ...rest
  }: {
    value: V;
    choices: Choice<V>[];
    onchange?: (value: V) => void;
    /** For screen readers, as the select's aria-label was. */
    label?: string;
    placeholder?: string;
    disabled?: boolean;
    class?: string;
    [attr: string]: unknown;
  } = $props();

  let box = $state<HTMLButtonElement>();
  let open = $state(false);
  const current = $derived(choices.find((c) => c.value === value));

  function show() {
    if (disabled || !box) return;
    const r = box.getBoundingClientRect();
    const items: MenuItem[] = [];
    for (const c of choices) {
      if (c.group) items.push({ header: true, label: c.group });
      items.push({
        label: c.label,
        checked: c.value === value,
        disabled: c.disabled,
        action: () => {
          if (c.value === value) return;
          value = c.value;
          onchange?.(c.value);
        },
      });
    }
    open = true;
    menu.open(r.left, r.bottom + 4, items, null, {
      minWidth: r.width,
      onClose: () => {
        open = false;
        box?.focus();
      },
    });
  }

  function key(e: KeyboardEvent) {
    if (["ArrowDown", "ArrowUp", "Enter", " "].includes(e.key)) {
      e.preventDefault();
      show();
    }
  }
</script>

<button bind:this={box} type="button" class="select {cls}" class:open class:empty={!current} {disabled}
  aria-haspopup="menu" aria-expanded={open} aria-label={label} title={current?.title}
  onclick={show} onkeydown={key} {...rest}>
  <span class="text">{current?.label ?? placeholder}</span>
</button>

<style>
  .select { display: inline-flex; align-items: center; text-align: left; min-width: 0; }
  .text { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .empty .text { color: var(--ink-3); }
  .open { border-color: var(--focus); box-shadow: 0 0 0 3px var(--accent-soft); }
</style>
