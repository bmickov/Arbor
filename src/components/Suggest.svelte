<script lang="ts">
  // What lib/complete.ts has to offer for the text at the caret, in a small
  // list beside it. The field keeps the focus: it passes its events on.
  import { suggest, type Suggestions } from "../lib/complete";
  import Icon from "./Icon.svelte";

  type Field = HTMLInputElement | HTMLTextAreaElement;
  let { files }: { files: string[] } = $props();

  let shown = $state<Suggestions | null>(null);
  let active = $state(-1);
  let at = $state({ x: 0, y: 0, above: false });
  let field: Field | null = null;
  // What was closed with Escape stays closed until something else is typed.
  let dismissed = "";

  export function close() {
    shown = null;
  }

  /** The text or the caret changed. */
  export function update(e: Event) {
    const el = e.currentTarget as Field;
    const end = el.selectionEnd ?? 0;
    // While an input method composes, its own list is showing.
    const before = el.selectionStart === end && !(e as InputEvent).isComposing ? el.value.slice(0, end) : "";
    if (e.type === "input") dismissed = "";
    else if (!shown) return;
    const found = before && before !== dismissed ? suggest(before, files) : null;
    if (found && JSON.stringify(found) !== JSON.stringify(shown)) active = found.ready ? 0 : -1;
    shown = found;
    if (!found) return;
    field = el;
    const caret = caretAt(el, end - found.length);
    const above = caret.bottom + 230 > innerHeight && caret.top > innerHeight - caret.bottom;
    at = { x: Math.max(8, Math.min(caret.left - 8, innerWidth - 340)), y: above ? innerHeight - caret.top + 4 : caret.bottom + 4, above };
  }

  /** A key pressed in the field: true when it was for the list. */
  export function key(e: KeyboardEvent): boolean {
    if (!shown || e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return false;
    const n = shown.items.length;
    if (e.key === "ArrowDown") active = (active + 1) % n;
    else if (e.key === "ArrowUp" && active >= 0) active = shown.ready ? (active - 1 + n) % n : active - 1;
    else if ((e.key === "Enter" || e.key === "Tab") && !e.shiftKey && active >= 0) take(active);
    else if (e.key === "Escape") {
      dismissed = field?.value.slice(0, field.selectionEnd ?? 0) ?? "";
      shown = null;
    } else return false;
    e.preventDefault();
    e.stopPropagation();
    return true;
  }

  function take(i: number) {
    const el = field;
    const item = shown?.items[i];
    if (!el || !item || !shown) return;
    const end = el.selectionEnd ?? 0;
    // A space that's there already isn't added again.
    const text = item.insert.endsWith(" ") && el.value[end] === " " ? item.insert.trimEnd() : item.insert;
    el.focus();
    el.setSelectionRange(end - shown.length, end);
    shown = null;
    // As typed, so Ctrl+Z takes it back.
    if (!document.execCommand("insertText", false, text)) {
      el.setRangeText(text, el.selectionStart ?? end, end, "end");
      el.dispatchEvent(new Event("input", { bubbles: true }));
    }
    shown = null;
  }

  /** Where the character at `pos` is on screen: measured in a copy of the
   *  field, as fields don't say. */
  function caretAt(el: Field, pos: number): { left: number; top: number; bottom: number } {
    const style = getComputedStyle(el);
    const copy = document.createElement("div");
    for (const p of ["font", "letterSpacing", "wordSpacing", "textIndent", "textTransform", "tabSize", "lineHeight", "paddingTop", "paddingRight", "paddingBottom", "paddingLeft", "borderTopWidth", "borderRightWidth", "borderBottomWidth", "borderLeftWidth", "boxSizing"] as const) {
      copy.style[p] = style[p];
    }
    const area = el instanceof HTMLTextAreaElement;
    Object.assign(copy.style, {
      position: "fixed", visibility: "hidden", left: "0", top: "0", borderStyle: "solid",
      width: area ? `${el.clientWidth + parseFloat(style.borderLeftWidth) + parseFloat(style.borderRightWidth)}px` : "max-content",
      whiteSpace: area ? "pre-wrap" : "pre", overflowWrap: "break-word",
    });
    copy.textContent = el.value.slice(0, pos);
    const mark = document.createElement("span");
    mark.textContent = el.value.slice(pos) || ".";
    copy.append(mark);
    document.body.append(copy);
    const r = el.getBoundingClientRect();
    const m = mark.getClientRects()[0] ?? copy.getBoundingClientRect();
    const c = copy.getBoundingClientRect();
    copy.remove();
    const top = area ? r.top + m.top - c.top - el.scrollTop : r.top + (r.height - m.height) / 2;
    return { left: r.left + m.left - c.left - el.scrollLeft, top: Math.max(r.top, top), bottom: Math.min(r.bottom, top + m.height) };
  }
</script>

<svelte:window onresize={close} />

{#if shown}
  <div class="suggest" role="listbox" aria-label="Suggestions" style:left="{at.x}px" style:top={at.above ? "auto" : `${at.y}px`} style:bottom={at.above ? `${at.y}px` : "auto"}>
    {#each shown.items as s, i (s.insert)}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <!-- The keys are the field's, which keeps the focus. -->
      <div class="item" class:active={i === active} role="option" tabindex="-1" aria-selected={i === active}
        onmousedown={(e) => e.preventDefault()} onclick={() => take(i)}>
        {#if s.picture}<span class="pic">{s.picture}</span>{:else}<Icon name="file" size={13} />{/if}
        <span class="label">{s.label}</span>
        <span class="hint">{s.hint}</span>
      </div>
    {/each}
  </div>
{/if}

<style>
  .suggest {
    position: fixed; z-index: 80; width: max-content; min-width: 220px; max-width: min(340px, calc(100vw - 16px)); padding: 4px;
    border: 1px solid var(--line); border-radius: 8px; background: var(--surface); box-shadow: var(--shadow-pop);
    font-size: calc(var(--fs) * 12.5);
  }
  .item { display: flex; align-items: center; gap: 8px; min-width: 0; padding: 3px 8px; border-radius: 5px; color: var(--ink); cursor: default; }
  .item:hover { background: var(--surface-3); }
  .item.active { background: var(--accent); color: var(--accent-ink); }
  .item > :global(svg) { flex: none; color: var(--ink-3); }
  .item.active > :global(svg) { color: inherit; }
  .pic { flex: none; width: 1.5em; text-align: center; }
  .label { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .hint { flex: 1 1 0; min-width: 0; text-align: right; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--ink-3); font-size: calc(var(--fs) * 11.5); }
  .item.active .hint { color: inherit; opacity: 0.8; }
</style>
