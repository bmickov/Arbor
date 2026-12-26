<script lang="ts">
  import { dialog } from "../lib/ui.svelte";

  let values = $state<Record<string, string | boolean>>({});
  let error = $state<string | null>(null);
  let form = $state<HTMLFormElement>();

  $effect(() => {
    const s = dialog.spec;
    if (!s) return;
    const v: Record<string, string | boolean> = {};
    for (const f of s.fields ?? []) v[f.key] = f.type === "checkbox" ? !!f.checked : (f.value ?? "");
    for (const it of s.items ?? []) if (it.key) v[it.key] = !!it.checked;
    values = v;
    error = null;
    // Give focus back to whatever had it once the dialog closes, so keyboard
    // work carries on where it was (a row in a list, the commit box…).
    const prev = document.activeElement as HTMLElement | null;
    queueMicrotask(() => {
      const first = form?.querySelector<HTMLElement>("input:not([type=checkbox]), textarea") ?? form?.querySelector<HTMLElement>("button.primary-action");
      first?.focus();
      if (first instanceof HTMLInputElement || first instanceof HTMLTextAreaElement) first.select();
    });
    return () => {
      if (prev && prev !== document.body && prev.isConnected) queueMicrotask(() => prev.focus({ preventScroll: true }));
    };
  });

  /** Programs say what went wrong last. */
  const toEnd = (el: HTMLElement) => void (el.scrollTop = el.scrollHeight);

  function submit(e: Event) {
    e.preventDefault();
    const s = dialog.spec!;
    const msg = s.validate?.(values) ?? null;
    if (msg) {
      error = msg;
      return;
    }
    dialog.finish({ button: "confirm", values: { ...values } });
  }

  function key(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.stopPropagation();
      dialog.finish({ button: "cancel", values: {} });
    }
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) submit(e);
  }
</script>

{#if dialog.spec}
  {@const s = dialog.spec}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="backdrop" onkeydown={key} role="dialog" aria-modal="true" aria-labelledby="dlg-title" tabindex="-1">
    <form class="dialog" class:wide={!!s.output} bind:this={form} onsubmit={submit} aria-labelledby="dlg-title">
      <h2 id="dlg-title">{s.title}</h2>
      {#if s.body}<p class="body">{s.body}</p>{/if}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (scrolled with the keyboard) -->
      {#if s.output}<pre class="output mono" tabindex="0" use:toEnd>{s.output}</pre>{/if}
      {#if s.items?.length}
        <ul class="items">
          {#each s.items as it}
            {#if it.detail}
              <li class="long"><span class="itext">{it.text}</span><span class="idetail">{it.detail}</span></li>
            {:else if it.key}
              <li><label><input type="checkbox" bind:checked={values[it.key] as boolean} /><span class="itext">{it.text}</span><span class="inote" class:warn={it.warn}>{it.note}</span></label></li>
            {:else}
              <li><span class="itext">{it.text}</span>{#if it.note}<span class="inote" class:warn={it.warn}>{it.note}</span>{/if}</li>
            {/if}
          {/each}
        </ul>
      {/if}
      {#each s.fields ?? [] as f (f.key)}
        {#if f.type === "checkbox"}
          <label class="check"><input type="checkbox" bind:checked={values[f.key] as boolean} /> <span>{f.label}{#if f.hint}<small class="faint">{f.hint}</small>{/if}</span></label>
        {:else}
          <label class="field">
            <span>{f.label}</span>
            {#if f.type === "textarea"}
              <textarea rows="6" bind:value={values[f.key] as string} placeholder={f.placeholder}></textarea>
            {:else}
              <input type={f.type === "password" ? "password" : "text"} bind:value={values[f.key] as string} placeholder={f.placeholder} spellcheck="false" autocomplete="off" />
            {/if}
            {#if f.hint}<small class="faint">{f.hint}</small>{/if}
          </label>
        {/if}
      {/each}
      {#if error}<p class="error">{error}</p>{/if}
      <div class="buttons">
        {#each s.extra ?? [] as x}
          <button type="button" class="btn" class:danger={x.danger} onclick={() => dialog.finish({ button: x.id, values: { ...values } })}>{x.label}</button>
        {/each}
        <span class="spacer"></span>
        {#if s.cancel !== null}
          <button type="button" class="btn" onclick={() => dialog.finish({ button: "cancel", values: {} })}>{s.cancel ?? "Cancel"}</button>
        {/if}
        <button type="submit" class="btn primary-action {s.danger ? 'danger solid' : 'primary'}">{s.confirm}</button>
      </div>
    </form>
  </div>
{/if}

<style>
  .backdrop {
    position: fixed; inset: 0; z-index: 100; display: grid; place-items: start center;
    padding-top: 14vh; background: var(--backdrop);
    animation: dim 0.14s ease-out;
  }
  /* The page dims in with the dialog rather than all at once. */
  @keyframes dim { from { background-color: transparent; } }
  .dialog {
    width: min(480px, calc(100vw - 32px)); background: var(--surface); border-radius: 10px;
    border: 1px solid var(--line); box-shadow: var(--shadow-pop); padding: 18px 18px 14px;
    display: flex; flex-direction: column; gap: 12px;
    animation: rise 0.14s ease-out;
  }
  .dialog.wide { width: min(720px, calc(100vw - 32px)); }
  .output {
    margin: 0; padding: 10px 12px; max-height: min(420px, 50vh); overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere;
    border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface-2); color: var(--ink-2);
    font-size: calc(var(--cs) * 11.5); line-height: 1.5; user-select: text;
  }
  .output:focus-visible { outline: 2px solid var(--focus); outline-offset: -1px; }
  @keyframes rise { from { transform: translateY(6px); opacity: 0; } }
  h2 { margin: 0; font-size: calc(var(--fs) * 15); font-weight: 700; }
  .items {
    list-style: none; margin: 0; padding: 4px 0; max-height: min(320px, 50vh); overflow-y: auto;
    border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface-2);
  }
  .items li { display: flex; align-items: center; gap: 10px; padding: 3px 10px; min-height: 26px; }
  .items label { flex: 1; min-width: 0; display: flex; align-items: center; gap: 10px; }
  .itext { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 600; user-select: text; }
  /* An item with something to read: its name, then the text below it. */
  .items li.long { flex-direction: column; align-items: stretch; gap: 2px; padding: 7px 10px; }
  .items li.long + li { border-top: 1px solid var(--line-soft); }
  .idetail { color: var(--ink-2); font-size: calc(var(--fs) * 12); white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; }
  .inote { flex: none; font-size: calc(var(--fs) * 11.5); color: var(--ink-3); }
  .inote.warn { color: var(--warn); border: 1px solid currentColor; border-radius: 4px; padding: 0 5px; font-weight: 600; }
  .body { margin: 0; color: var(--ink-2); white-space: pre-wrap; user-select: text; }
  .field { display: flex; flex-direction: column; gap: 5px; }
  .field span { font-size: calc(var(--fs) * 12); color: var(--ink-2); font-weight: 600; }
  .check { display: flex; align-items: flex-start; gap: 8px; }
  .check input { margin-top: 2px; }
  .check span { display: flex; flex-direction: column; gap: 2px; }
  .check small { font-size: calc(var(--fs) * 12); line-height: 1.35; }
  .error { margin: 0; color: var(--danger); }
  .buttons { display: flex; gap: 8px; align-items: center; margin-top: 4px; }
  .spacer { flex: 1; }
</style>
