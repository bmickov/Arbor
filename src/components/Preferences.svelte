<script lang="ts">
  import { AGENTS, STYLES } from "../lib/agents";
  import * as act from "../lib/actions";
  import { api, type ToolInfo } from "../lib/api";
  import { webUrl } from "../lib/issues";
  import { IS_MAC, IS_WINDOWS, keyParts, keyText } from "../lib/platform";
  import { app, CODE_SIZES, UI_SIZES, ZOOM_LEVELS } from "../lib/state.svelte";
  import { clock } from "../lib/clock.svelte";
  import {
    bindings, COMMANDS, commandFor, comboFromEvent, FIXED, GROUPS, prettyKeys, recording, resetBindings, setBinding,
  } from "../lib/shortcuts.svelte";
  import { THEMES, resolveTheme, type Theme, type ThemeId } from "../lib/themes";
  import Icon from "./Icon.svelte";
  import Select from "./Select.svelte";
  import SigningPrefs from "./SigningPrefs.svelte";
  import { updates } from "../lib/updates.svelte";
  import appIcon from "../../src-tauri/icons/128x128.png";

  type Section = "general" | "appearance" | "diffs" | "commits" | "keyboard" | "updates";
  const SECTIONS: { id: Section; label: string; icon: string }[] = [
    { id: "general", label: "General", icon: "history" },
    { id: "appearance", label: "Appearance", icon: "settings" },
    { id: "diffs", label: "Diffs & Git", icon: "split" },
    { id: "commits", label: "Commits", icon: "commit" },
    { id: "keyboard", label: "Keyboard", icon: "grid" },
    { id: "updates", label: "Updates", icon: "sync" },
  ];

  const MB = (n: number) => (n / 1048576).toFixed(1);
  /** "just now", "5 minutes ago", "yesterday", or a date. */
  function ago(ms: number): string {
    const m = Math.round((clock.now - ms) / 60000);
    if (m < 1) return "just now";
    if (m < 60) return `${m} minute${m === 1 ? "" : "s"} ago`;
    const h = Math.round(m / 60);
    if (h < 24) return `${h} hour${h === 1 ? "" : "s"} ago`;
    const d = Math.round(h / 24);
    return d === 1 ? "yesterday" : new Date(ms).toLocaleDateString();
  }
  /** Release notes are Markdown: show headings, bullets and paragraphs, as plain text. */
  function noteLines(md: string): { kind: "h" | "li" | "p"; text: string }[] {
    const plain = (t: string) => t.replace(/\*\*|__|`/g, "").replace(/\[([^\]]+)\]\([^)]*\)/g, "$1").trim();
    return md
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter((l) => l && !/^(-{3,}|\*{3,})$/.test(l))
      .map((l) => {
        const h = /^#{1,6}\s+(.*)$/.exec(l);
        if (h) return { kind: "h" as const, text: plain(h[1]) };
        const li = /^[-*+]\s+(.*)$/.exec(l) ?? /^\d+[.)]\s+(.*)$/.exec(l);
        if (li) return { kind: "li" as const, text: plain(li[1]) };
        return { kind: "p" as const, text: plain(l) };
      });
  }
  const day = (iso: string | null) => (iso ? new Date(iso).toLocaleDateString(undefined, { year: "numeric", month: "long", day: "numeric" }) : "");
  const pct = $derived(updates.progress?.total ? Math.min(100, (updates.progress.done / updates.progress.total) * 100) : null);

  const s = app.settings;
  let tools = $state.raw<ToolInfo[]>([]);
  const autoNote = $derived.by(() => {
    const origin = app.refs?.remotes.find((r) => r.name === "origin");
    const web = origin ? webUrl(origin.url) : null;
    return web && /github\.com|gitlab\.|codeberg\.org|gitea/.test(web) ? `#123 already links to ${web}/issues in this repository.` : "";
  });
  api.toolsList().then((t) => (tools = t)).catch(() => {});
  let editors = $state<{ id: string; name: string }[]>([]);
  api.editorsList().then((t) => (editors = t)).catch(() => {});
  // Looking for them can take a moment (it asks the shell for its PATH).
  let agents = $state.raw<string[] | null>(null);
  $effect(() => {
    if (app.prefs === "commits" && !agents) api.agentsList().then((l) => (agents = l.filter((a) => a.installed).map((a) => a.id))).catch(() => {});
  });
  const save = () => app.saveSettings();

  // ------------------------------------------------------------ appearance
  const THEME_CHOICES: { id: ThemeId; name: string; description: string }[] = [
    { id: "system", name: "System", description: "Follows your desktop's light or dark setting." },
    ...THEMES.map((t) => ({ id: t.id as ThemeId, name: t.name, description: t.description })),
  ];

  function setTheme(id: ThemeId) {
    s.theme = id;
    save();
  }

  function swatch(t: Theme) {
    const k = t.tokens;
    return `--p-bg:${k.bg};--p-surface:${k.surface};--p-line:${k.line};--p-ink:${k["ink-3"]};--p-accent:${k.accent};--p-sel:${k.sel};--p-l0:${k["lane-0"]};--p-l1:${k["lane-1"]};--p-l2:${k["lane-2"]};--p-add:${k["add-bg-strong"]};--p-del:${k["del-bg-strong"]}`;
  }

  // -------------------------------------------------------------- keyboard
  let filter = $state("");
  let recordingId = $state<string | null>(null);
  let note = $state<{ id: string; text: string } | null>(null);

  const fq = $derived(filter.trim().toLowerCase());
  const visibleGroups = $derived(
    GROUPS.map((g) => ({
      group: g,
      cmds: COMMANDS.filter((c) => c.group === g && (!fq || c.label.toLowerCase().includes(fq) || bindings(c.id).some((b) => b.toLowerCase().includes(fq)))),
    })).filter((g) => g.cmds.length),
  );
  const customized = $derived(Object.keys(s.shortcuts).length > 0);

  function startRecording(id: string) {
    recordingId = id;
    recording.active = true;
    note = null;
  }

  function stopRecording() {
    recordingId = null;
    recording.active = false;
  }

  // Capture the next key combination while recording.
  function onKeyCapture(e: KeyboardEvent) {
    if (!recordingId) {
      if (e.key === "Escape") {
        e.preventDefault();
        close();
      }
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey) return stopRecording();
    if ((e.key === "Backspace" || e.key === "Delete") && !e.ctrlKey && !e.altKey && !e.shiftKey) {
      setBinding(recordingId, []);
      note = { id: recordingId, text: "No shortcut." };
      return stopRecording();
    }
    const combo = comboFromEvent(e);
    if (!combo) return; // a modifier on its own: keep waiting
    if (/^Alt\+[1-9]$/.test(combo)) {
      note = { id: recordingId, text: `${combo} is reserved for switching tabs.` };
      return stopRecording();
    }
    const id = recordingId;
    const other = commandFor(combo, id);
    if (other) {
      setBinding(other.id, bindings(other.id).filter((b) => b !== combo));
      note = { id, text: `Removed from “${other.label}”.` };
    }
    setBinding(id, [combo]);
    stopRecording();
  }

  function resetOne(id: string) {
    const def = COMMANDS.find((c) => c.id === id)!.keys;
    // Take the default keys back from any command now using them.
    for (const k of def) {
      const other = commandFor(k, id);
      if (other) setBinding(other.id, bindings(other.id).filter((b) => b !== k));
    }
    setBinding(id, def);
    note = null;
  }

  function close() {
    stopRecording();
    app.prefs = null;
  }

  $effect(() => () => {
    recording.active = false;
  });
</script>

<svelte:window onkeydowncapture={onKeyCapture} />

{#snippet keys(combo: string)}<span class="combo">{#each keyParts(combo) as k, i}{#if i}<span class="plus">+</span>{/if}<span class="kbd">{k}</span>{/each}</span>{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && close()}>
  <div class="prefs" role="dialog" aria-modal="true" aria-labelledby="prefs-title">
    <nav>
      <h2 id="prefs-title">Preferences</h2>
      {#each SECTIONS as sec}
        <button class:on={app.prefs === sec.id} onclick={() => { stopRecording(); app.prefs = sec.id; }}>
          <Icon name={sec.icon} size={15} /> {sec.label}
          {#if sec.id === "updates" && updates.available}<span class="pip" title="An update is available"></span>{/if}
        </button>
      {/each}
      {#if updates.ctx}
        <button class="version" onclick={() => (app.prefs = "updates")} title="About this version">Arbor {updates.ctx.version}</button>
      {/if}
    </nav>

    <div class="content">
      <header>
        <h3>{SECTIONS.find((x) => x.id === app.prefs)?.label}</h3>
        <button class="close" onclick={close} aria-label="Close preferences"><Icon name="x" /></button>
      </header>

      <div class="scroll">
        {#if app.prefs === "general"}
          <section>
            <h4>Startup</h4>
            <label class="toggle">
              <input type="checkbox" checked={s.restoreSession}
                onchange={() => {
                  s.restoreSession = !s.restoreSession;
                  save();
                  if (s.restoreSession) app.saveSession();
                  else app.forgetSession();
                }} />
              <span>
                <b>Pick up where you left off</b>
                <small>
                  When Arbor starts, reopen your tabs and bring back each one's view, selected commit or file,
                  search and scroll position, plus the panel layout and window size.
                  Turn this off to start on the repository list every time.
                </small>
              </span>
            </label>
          </section>
          <section>
            <h4>Branches</h4>
            <label class="toggle">
              <input type="checkbox" checked={s.markQuiet} onchange={() => { s.markQuiet = !s.markQuiet; save(); }} />
              <span><b>Mark merged and stale branches</b><small>In the sidebar, so you can see which ones you're done with.</small></span>
            </label>
            <label class="toggle">
              <input type="checkbox" checked={s.autoArchive} onchange={() => { s.autoArchive = !s.autoArchive; save(); }} />
              <span>
                <b>Archive them automatically</b>
                <small>
                  Moves them under Archived in the sidebar. Nothing is deleted, and one you bring back stays. Pinned branches,
                  the ones you have checked out, and main, develop and the like are left alone.
                </small>
              </span>
            </label>
            <div class="row">
              <span class="label">Stale after</span>
              <Select label="Stale after" value={s.staleDays} onchange={(v) => { s.staleDays = v; save(); }}
                choices={[30, 60, 90, 180, 365].map((d) => ({ value: d, label: `${d} days without a commit` }))} />
            </div>
          </section>
          <!-- A snap brings its own launcher. -->
          {#if !IS_MAC && !IS_WINDOWS && !updates.fromStore}
            <section>
              <h4>Desktop</h4>
              <label class="toggle">
                <input type="checkbox" checked={s.desktopEntry} onchange={() => { s.desktopEntry = !s.desktopEntry; save(); }} />
                <span>
                  <b>Add Arbor to the applications menu</b>
                  <small>
                    Gives Arbor its name and icon in the dock and task switcher when you run it as an AppImage,
                    and lets you start it from the applications menu. Turning it off removes that entry.
                    Installed packages (.deb, .rpm) have their own and aren't affected.
                  </small>
                </span>
              </label>
            </section>
          {/if}
        {:else if app.prefs === "appearance"}
          <section>
            <h4>Theme</h4>
            <div class="themes" role="radiogroup" aria-label="Theme">
              {#each THEME_CHOICES as t}
                {@const preview = t.id === "system" ? null : resolveTheme(t.id)}
                <button class="theme" class:on={s.theme === t.id} role="radio" aria-checked={s.theme === t.id} onclick={() => setTheme(t.id)}>
                  {#if preview}
                    <span class="swatch" style={swatch(preview)}>
                      <span class="sw-top"></span>
                      <span class="sw-side"></span>
                      <span class="sw-main">
                        <span class="sw-row sel"><i class="pip" style="background:var(--p-l0)"></i><b></b></span>
                        <span class="sw-row"><i class="pip" style="background:var(--p-l1)"></i><b></b></span>
                        <span class="sw-row"><i class="pip" style="background:var(--p-l2)"></i><b></b></span>
                        <span class="sw-diff"><em class="add"></em><em class="del"></em></span>
                      </span>
                    </span>
                  {:else}
                    <span class="swatch split">
                      <span class="half" style={swatch(resolveTheme("light"))}><span class="sw-top"></span><span class="sw-main"><span class="sw-row sel"><i class="pip" style="background:var(--p-l0)"></i><b></b></span></span></span>
                      <span class="half" style={swatch(resolveTheme("dark"))}><span class="sw-top"></span><span class="sw-main"><span class="sw-row sel"><i class="pip" style="background:var(--p-l0)"></i><b></b></span></span></span>
                    </span>
                  {/if}
                  <span class="tname">{t.name}{#if s.theme === t.id}<Icon name="check" size={13} />{/if}</span>
                  <span class="tdesc">{t.description}</span>
                </button>
              {/each}
            </div>
            {#if s.theme.startsWith("ubuntu") && s.uiFont !== "system"}
              <p class="tip">
                Tip: {resolveTheme(s.theme).name} looks most at home with the system font.
                <button class="link" onclick={() => { s.uiFont = "system"; s.codeFont = "system"; save(); }}>Use system fonts</button>
              </p>
            {/if}
          </section>

          <section>
            <h4>Zoom</h4>
            <div class="row">
              <span class="label">Zoom</span>
              <Select label="Zoom" value={s.zoom} onchange={(v) => app.setZoom(v)}
                choices={ZOOM_LEVELS.map((z) => ({ value: z, label: z === 100 ? "100% (actual size)" : `${z}%` }))} />
            </div>
            <p class="hint">Makes everything bigger or smaller together, as in a browser. Also with {@render keys("Ctrl+=")}, {@render keys("Ctrl+-")}{" "}and {@render keys("Ctrl+0")}{" "}anywhere in Arbor.</p>
          </section>

          <section>
            <h4>Interface text</h4>
            <div class="row">
              <span class="label">Font</span>
              <div class="seg" role="radiogroup" aria-label="Interface font">
                <button role="radio" aria-checked={s.uiFont === "atkinson"} class:on={s.uiFont === "atkinson"} onclick={() => { s.uiFont = "atkinson"; save(); }}>Atkinson Hyperlegible</button>
                <button role="radio" aria-checked={s.uiFont === "system"} class:on={s.uiFont === "system"} onclick={() => { s.uiFont = "system"; save(); }}>System font</button>
              </div>
            </div>
            <div class="row">
              <span class="label">Size</span>
              <div class="size">
                <button class="step" aria-label="Smaller" disabled={s.uiSize <= UI_SIZES.min} onclick={() => app.setUiSize(s.uiSize - 1)}><Icon name="minus" size={13} /></button>
                <input type="range" min={UI_SIZES.min} max={UI_SIZES.max} step="1" value={s.uiSize} aria-label="Interface text size"
                  oninput={(e) => app.setUiSize(Number((e.currentTarget as HTMLInputElement).value))} />
                <button class="step" aria-label="Larger" disabled={s.uiSize >= UI_SIZES.max} onclick={() => app.setUiSize(s.uiSize + 1)}><Icon name="plus" size={13} /></button>
                <span class="val">{s.uiSize} px</span>
                <button class="link" disabled={s.uiSize === UI_SIZES.default} onclick={() => app.setUiSize(UI_SIZES.default)}>Reset</button>
              </div>
            </div>
            <p class="hint">Text only{s.codeFollowsUi ? ", with code and diffs following it" : ""}: to make everything bigger, use Zoom.</p>
          </section>

          <section>
            <h4>Code and diffs</h4>
            <div class="row">
              <span class="label">Font</span>
              <div class="seg" role="radiogroup" aria-label="Code font">
                <button role="radio" aria-checked={s.codeFont === "commit"} class:on={s.codeFont === "commit"} onclick={() => { s.codeFont = "commit"; save(); }}>Commit Mono</button>
                <button role="radio" aria-checked={s.codeFont === "system"} class:on={s.codeFont === "system"} onclick={() => { s.codeFont = "system"; save(); }}>System monospace</button>
              </div>
            </div>
            <div class="row">
              <span class="label">Size</span>
              <div class="size">
                <button class="step" aria-label="Smaller" disabled={s.codeSize <= CODE_SIZES.min} onclick={() => app.setCodeSize(s.codeSize - 1)}><Icon name="minus" size={13} /></button>
                <input type="range" min={CODE_SIZES.min} max={CODE_SIZES.max} step="1" value={s.codeSize} aria-label="Code text size"
                  oninput={(e) => app.setCodeSize(Number((e.currentTarget as HTMLInputElement).value))} />
                <button class="step" aria-label="Larger" disabled={s.codeSize >= CODE_SIZES.max} onclick={() => app.setCodeSize(s.codeSize + 1)}><Icon name="plus" size={13} /></button>
                <span class="val">{s.codeSize} px</span>
                <button class="link" disabled={s.codeSize === CODE_SIZES.default} onclick={() => app.setCodeSize(CODE_SIZES.default)}>Reset</button>
              </div>
            </div>
            <label class="toggle">
              <input type="checkbox" checked={s.codeFollowsUi} onchange={() => { s.codeFollowsUi = !s.codeFollowsUi; save(); }} />
              <span><b>Scale with interface text</b><small>{keyText("When interface text gets bigger or smaller, code and diffs change by the same amount, keeping the difference you set above. Turn this off to keep code at a fixed size. Ctrl+Alt+= and Ctrl+Alt+- always change code alone.")}</small></span>
            </label>
            <div class="sample mono" aria-hidden="true">
              <div class="sl"><span class="n">12</span><span class="c">  const total = items.reduce((a, b) =&gt; a + b, 0);</span></div>
              <div class="sl del"><span class="n">13</span><span class="c">- return total;</span></div>
              <div class="sl add"><span class="n">13</span><span class="c">+ return Math.round(total * 100) / 100;</span></div>
            </div>
          </section>
        {:else if app.prefs === "diffs"}
          <section>
            <h4>Diffs</h4>
            <div class="row">
              <span class="label">Context lines</span>
              <div class="seg" role="radiogroup" aria-label="Context lines">
                {#each [1, 3, 6, 10] as n}
                  <button role="radio" aria-checked={s.context === n} class:on={s.context === n} onclick={() => { s.context = n; save(); }}>{n}</button>
                {/each}
              </div>
            </div>
            <div class="row">
              <span class="label">Large diffs</span>
              <Select label="Ask before showing diffs larger than" value={s.largeDiffLines}
                onchange={(v) => { s.largeDiffLines = v; save(); }}
                choices={[...[2000, 5000, 10000, 20000, 50000, 100000].map((n) => ({ value: n, label: `Ask first above ${n.toLocaleString()} changed lines` })), { value: 0, label: "Always show" }]} />
            </div>
            <p class="hint">Big diffs (often generated files or lock files) show a "Show diff" button instead of loading right away.</p>
            <label class="toggle">
              <input type="checkbox" checked={s.fullFile} onchange={() => { s.fullFile = !s.fullFile; save(); }} />
              <span><b>Show the entire file</b><small>Every line of a changed file, not just the lines around each change. Also from the diff options button beside any diff.</small></span>
            </label>
            <label class="toggle">
              <input type="checkbox" checked={s.wordDiff} onchange={() => { s.wordDiff = !s.wordDiff; save(); }} />
              <span><b>Highlight changed words</b><small>Within a changed line, mark exactly which words were added or removed.</small></span>
            </label>
            <label class="toggle">
              <input type="checkbox" checked={s.syntax} onchange={() => { s.syntax = !s.syntax; save(); }} />
              <span><b>Syntax highlighting</b><small>Colour keywords, strings and comments in diffs and the file browser, for more than 30 languages.</small></span>
            </label>
            <label class="toggle">
              <input type="checkbox" checked={s.ignoreWhitespace} onchange={() => { s.ignoreWhitespace = !s.ignoreWhitespace; save(); }} />
              <span><b>Ignore whitespace changes</b><small>Hide lines that only differ in indentation or spacing.</small></span>
            </label>
            <label class="toggle">
              <input type="checkbox" checked={s.showBlanks} onchange={() => { s.showBlanks = !s.showBlanks; save(); }} />
              <span><b>Show spaces and tabs</b><small>Marks them in the code. Characters that shouldn't be there, like zero-width spaces, are always marked.</small></span>
            </label>
            <label class="toggle">
              <input type="checkbox" checked={s.splitDiff} onchange={() => { s.splitDiff = !s.splitDiff; save(); }} />
              <span><b>Side-by-side diffs in history</b><small>Show old and new versions in two columns when viewing commits.</small></span>
            </label>
          </section>
          <section>
            <h4>External tools</h4>
            <div class="row">
              <span class="label">Editor</span>
              <Select label="Editor" value={s.editor} onchange={(v) => { s.editor = v; save(); }}
                choices={[{ value: "", label: "The desktop's default app" }, ...editors.map((t) => ({ value: t.id, label: t.name })), ...(s.editor && s.editor !== "custom" && !editors.some((t) => t.id === s.editor) ? [{ value: s.editor, label: `${s.editor} (not found)` }] : []), { value: "custom", label: "Custom command…" }]} />
            </div>
            {#if s.editor === "custom"}
              <div class="row"><span class="label"></span><input class="mono" bind:value={s.editorCommand} oninput={save} placeholder="myeditor +$LINE $FILE" spellcheck="false" aria-label="Editor command" /></div>
            {/if}
            <div class="row">
              <span class="label">Diff tool</span>
              <Select label="Diff tool" value={s.diffTool} onchange={(v) => { s.diffTool = v; save(); }}
                choices={[{ value: "", label: "None" }, { value: "git", label: "Git's setting (git difftool)" }, ...tools.map((t) => ({ value: t.id, label: t.name + (t.installed ? "" : " (not found)") })), { value: "custom", label: "Custom command…" }]} />
            </div>
            {#if s.diffTool === "custom"}
              <div class="row"><span class="label"></span><input class="mono" bind:value={s.diffCommand} oninput={save} placeholder="difftool $LOCAL $REMOTE" spellcheck="false" aria-label="Diff command" /></div>
            {/if}
            <div class="row">
              <span class="label">Merge tool</span>
              <Select label="Merge tool" value={s.mergeTool} onchange={(v) => { s.mergeTool = v; save(); }}
                choices={[{ value: "", label: "None" }, { value: "git", label: "Git's setting (git mergetool)" }, ...tools.filter((t) => t.merges).map((t) => ({ value: t.id, label: t.name + (t.installed ? "" : " (not found)") })), { value: "custom", label: "Custom command…" }]} />
            </div>
            {#if s.mergeTool === "custom"}
              <div class="row"><span class="label"></span><input class="mono" bind:value={s.mergeCommand} oninput={save} placeholder="mergetool $LOCAL $BASE $REMOTE -o $MERGED" spellcheck="false" aria-label="Merge command" /></div>
            {/if}
            <p class="hint">Files and repositories open in the editor from their menus. A file's changes ("Open in diff tool") or a conflict ("Open in merge tool") open in the other two. Custom commands use <code>$FILE</code> and <code>$LINE</code>, or <code>$LOCAL</code>, <code>$REMOTE</code>, <code>$BASE</code> and <code>$MERGED</code>.</p>
          </section>
          <section>
            <h4>Git</h4>
            <div class="row">
              <span class="label">Fetch automatically</span>
              <Select label="Fetch automatically" value={s.autoFetchMinutes} onchange={(v) => { s.autoFetchMinutes = v; save(); }}
                choices={[{ value: 0, label: "Never" }, ...[5, 10, 15, 30, 60].map((n) => ({ value: n, label: `Every ${n} minutes` }))]} />
            </div>
            <p class="hint">Open repositories are fetched quietly in the background, so the counts of commits to pull stay current. Repositories that need a password are skipped.</p>
            <label class="toggle">
              <input type="checkbox" checked={s.notify} onchange={() => { s.notify = !s.notify; save(); }} />
              <span><b>Tell me about new commits</b><small>When a background fetch finds new commits or branches on the remote, on any branch: a desktop notification if Arbor is in the background, a message inside it otherwise.</small></span>
            </label>
            <label class="toggle">
              <input type="checkbox" checked={s.pullRebase} onchange={() => { s.pullRebase = !s.pullRebase; save(); }} />
              <span><b>Pull with rebase</b><small>Replay your local commits on top of the remote ones instead of creating a merge commit.</small></span>
            </label>
            <label class="toggle">
              <input type="checkbox" checked={s.pullAutostash} onchange={() => { s.pullAutostash = !s.pullAutostash; save(); }} />
              <span><b>Stash local changes to pull</b><small>Put uncommitted changes aside before pulling and back afterwards, instead of asking you to commit or stash them first.</small></span>
            </label>
          </section>
        {:else if app.prefs === "commits"}
          <section>
            <h4>Commit templates</h4>
            <p class="hint first">Pick one from the <b>Template</b> menu above the commit message. The first line becomes the summary, the rest the description. A repository's own Git template (<code>commit.template</code>) is offered there too.</p>
            {#each s.commitTemplates as t, i}
              <div class="tpl">
                <div class="tplhead">
                  <input aria-label="Template name" placeholder="Name, e.g. Bug fix" bind:value={t.name} oninput={save} />
                  <button class="btn small ghost danger" onclick={() => { s.commitTemplates.splice(i, 1); save(); }} aria-label="Delete template {t.name}"><Icon name="discard" size={13} /></button>
                </div>
                <textarea class="mono" rows="4" aria-label="Template text" placeholder={"fix: \n\nWhat was wrong:\nHow it's fixed:"} bind:value={t.text} oninput={save}></textarea>
              </div>
            {/each}
            <button class="btn small" onclick={() => { s.commitTemplates.push({ name: "", text: "" }); save(); }}><Icon name="plus" size={13} /> Add template</button>
          </section>
          <section>
            <h4>Messages written by AI</h4>
            <p class="hint first">Adds a button above the commit message that has it written from what's staged, by a coding agent you have installed.</p>
            <div class="row">
              <span class="label">Written by</span>
              <Select label="Written by" value={s.agent} onchange={(v) => { s.agent = v; save(); }}
                choices={[{ value: "", label: "Nobody but me" }, ...AGENTS.map((a) => ({ value: a.id, label: a.name + (agents && !agents.includes(a.id) ? " (not found)" : "") })), { value: "custom", label: "Custom command…" }]} />
            </div>
            {#if s.agent === "custom"}
              <div class="row"><span class="label"></span><input class="mono" bind:value={s.agentCommand} oninput={save} placeholder="ollama run qwen3-coder" spellcheck="false" aria-label="Command that writes messages" /></div>
              <p class="hint">The command gets the request and the changes on its standard input, and prints the message.</p>
            {/if}
            {#if s.agent}
              <div class="row">
                <span class="label">Style</span>
                <Select label="Style" value={s.agentStyle} onchange={(v) => { s.agentStyle = v; save(); }} choices={STYLES.map((x) => ({ value: x.id, label: x.name }))} />
              </div>
              <textarea rows="2" aria-label="Instructions" placeholder="Anything else, e.g. “Write in German” or “Start with the ticket from the branch name”" bind:value={s.agentInstructions} oninput={save}></textarea>
              <p class="hint">It gets your staged changes, the branch's name and the titles of the latest commits, and sends them to its own service under your account. Arbor sends nothing itself, and nothing runs until you click.</p>
            {/if}
          </section>
          <section>
            <h4>Author profiles</h4>
            <p class="hint first">Switch who you commit as, per repository, from the name shown above the commit message (for example work and personal). Arbor writes it to that repository's own Git config.</p>
            {#each s.profiles as p, i}
              <div class="prof">
                <input aria-label="Profile name" placeholder="Full name" bind:value={p.name} oninput={save} />
                <input aria-label="Profile email" placeholder="email@example.com" bind:value={p.email} oninput={save} />
                <button class="btn small ghost danger" onclick={() => { s.profiles.splice(i, 1); save(); }} aria-label="Delete profile {p.email}"><Icon name="discard" size={13} /></button>
              </div>
            {/each}
            <button class="btn small" onclick={() => { s.profiles.push({ name: "", email: "" }); save(); }}><Icon name="plus" size={13} /> Add profile</button>
          </section>
          <section>
            <h4>Issue tracker links</h4>
            <p class="hint first">Issue keys in commit messages become links. Use a regular expression and an address; <code>$0</code> is the whole match, <code>$1</code> the first group. {autoNote}</p>
            {#each s.issueLinks as r, i}
              <div class="prof">
                <input class="mono" aria-label="Pattern" placeholder="[A-Z][A-Z0-9]+-\d+" bind:value={r.pattern} oninput={save} spellcheck="false" />
                <input class="mono" aria-label="Link" placeholder="https://example.atlassian.net/browse/$0" bind:value={r.url} oninput={save} spellcheck="false" />
                <button class="btn small ghost danger" onclick={() => { s.issueLinks.splice(i, 1); save(); }} aria-label="Remove link rule"><Icon name="discard" size={13} /></button>
              </div>
            {/each}
            <div class="presets">
              <button class="btn small" onclick={() => { s.issueLinks.push({ pattern: "\\b[A-Z][A-Z0-9]+-\\d+\\b", url: "https://YOUR-SITE.atlassian.net/browse/$0" }); save(); }}><Icon name="plus" size={13} /> Jira keys (ABC-123)</button>
              <button class="btn small" onclick={() => { s.issueLinks.push({ pattern: "\\b[A-Z]{2,}-\\d+\\b", url: "https://linear.app/YOUR-TEAM/issue/$0" }); save(); }}><Icon name="plus" size={13} /> Linear</button>
              <button class="btn small" onclick={() => { s.issueLinks.push({ pattern: "", url: "" }); save(); }}><Icon name="plus" size={13} /> Custom</button>
            </div>
          </section>
          <SigningPrefs />
        {:else if app.prefs === "updates"}
          {@const r = updates.release}
          <section>
            <div class="about">
              <img src={appIcon} alt="" width="44" height="44" />
              <div>
                <b>Arbor {updates.ctx?.version ?? ""}</b>
                <small>{updates.ctx?.label ?? ""}</small>
              </div>
              {#if !updates.fromStore}
                <button class="btn" disabled={updates.phase !== "idle"} onclick={() => updates.check(true)}>
                  {updates.phase === "checking" ? "Checking…" : "Check for updates"}
                </button>
              {/if}
            </div>
            {#if updates.fromStore}
              <!-- The Snap Store updates snaps by itself, a few times a day. -->
              <p class="hint">
                Installed from the Snap Store, which keeps Arbor up to date on its own. To get a new version right away,
                run <code>snap refresh {updates.ctx?.snap ?? "arbor"}</code> in a terminal.
              </p>
            {/if}

            {#if updates.error}
              <p class="upd-error" role="alert"><Icon name="warning" size={14} /> <span>{updates.error}</span></p>
            {/if}

            {#if r?.newer}
              <div class="release">
                <div class="rel-head">
                  <div>
                    <b>{r.name === `Arbor ${r.version}` ? `Arbor ${r.version} is available` : `${r.name} is available`}</b>
                    <small>{r.published ? `Released ${day(r.published)} · you have ${r.current}` : `You have ${r.current}`}</small>
                  </div>
                  <button class="link" onclick={() => act.openOutside(r.page)}>Release page</button>
                </div>
                {#if r.notes.trim()}
                  <div class="notes">
                    {#each noteLines(r.notes) as l}
                      {#if l.kind === "h"}<b>{l.text}</b>{:else if l.kind === "li"}<span class="li">{l.text}</span>{:else}<span>{l.text}</span>{/if}
                    {/each}
                  </div>
                {/if}
                {#if updates.phase === "installing" || updates.phase === "restarting"}
                  <div class="progress" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={pct ?? undefined}>
                    <div class="bar" class:indeterminate={pct === null || pct >= 100} style:width={pct !== null && pct < 100 ? `${pct}%` : null}></div>
                  </div>
                  <small class="faint">
                    {#if updates.phase === "restarting"}
                      Restarting…
                    {:else if updates.progress && updates.progress.total && updates.progress.done < updates.progress.total}
                      Downloading… {MB(updates.progress.done)} of {MB(updates.progress.total)} MB
                    {:else if updates.progress && updates.progress.done > 0}
                      Installing…
                    {:else}
                      Starting the download…
                    {/if}
                  </small>
                {:else}
                  <div class="rel-actions">
                    {#if updates.ctx?.installable && r.asset}
                      <button class="btn primary" onclick={() => updates.install()}>Install and restart</button>
                    {:else}
                      <button class="btn primary" onclick={() => act.openOutside(r.page)}>Download</button>
                    {/if}
                    {#if s.skipVersion === r.version}
                      <span class="faint">You won't be reminded of this version.</span>
                    {:else}
                      <button class="btn ghost" onclick={() => updates.skip()}>Skip this version</button>
                    {/if}
                  </div>
                  <p class="hint">
                    {#if !updates.ctx?.installable}
                      This copy of Arbor can't update itself; the release page has the download for your system.
                    {:else if updates.ctx.kind === "deb" || updates.ctx.kind === "rpm"}
                      Installing the package asks for an administrator's password.
                    {:else if updates.ctx.kind === "nsis" || updates.ctx.kind === "msi"}
                      The installer runs and opens Arbor again when it's done.
                    {:else}
                      Arbor downloads the new version, checks it against the release's checksums and restarts into it.
                    {/if}
                  </p>
                {/if}
              </div>
            {:else if r && !updates.error}
              <p class="uptodate"><Icon name="check" size={14} /> You have the newest version.</p>
            {/if}
            {#if updates.checked}
              <p class="hint">Last checked {ago(updates.checked)}.</p>
            {/if}
          </section>
          {#if !updates.fromStore}
          <section>
            <h4>Automatic checks</h4>
            <label class="toggle">
              <input type="checkbox" checked={s.autoUpdate} onchange={() => { s.autoUpdate = !s.autoUpdate; save(); }} />
              <span>
                <b>Check for updates automatically</b>
                <small>
                  When Arbor starts, and once a day while it's open, ask GitHub whether there's a new release,
                  and say so if there is. Nothing is downloaded or installed until you choose to.
                </small>
              </span>
            </label>
            <p class="hint">
              All versions and their release notes are on <button class="link" onclick={() => updates.ctx && act.openOutside(updates.ctx.releases)}>GitHub</button>.
            </p>
          </section>
          {:else}
          <section>
            <p class="hint">
              All versions and their release notes are on <button class="link" onclick={() => updates.ctx && act.openOutside(updates.ctx.releases)}>GitHub</button>.
            </p>
          </section>
          {/if}
        {:else}
          <section class="kb">
            <div class="kbtools">
              <div class="search">
                <Icon name="search" size={14} />
                <input placeholder="Filter by action or key" bind:value={filter} spellcheck="false" />
              </div>
              <button class="btn small" disabled={!customized} onclick={() => { resetBindings(); note = null; }}>Reset all</button>
            </div>
            <p class="hint">Click a shortcut, then press the keys you want. <span class="kbd">Esc</span> cancels, <span class="kbd">⌫</span> removes it.</p>
            {#each visibleGroups as g (g.group)}
              <h4>{g.group}</h4>
              <div class="cmds">
                {#each g.cmds as c (c.id)}
                  {@const keys = bindings(c.id)}
                  {@const custom = !!s.shortcuts[c.id]}
                  <div class="cmd">
                    <span class="clabel">
                      {c.label}
                      {#if note?.id === c.id}<small class="note">{note.text}</small>{/if}
                    </span>
                    <button class="keys" class:rec={recordingId === c.id} onclick={() => (recordingId === c.id ? stopRecording() : startRecording(c.id))}
                      aria-label="Change shortcut for {c.label}">
                      {#if recordingId === c.id}
                        <span class="press">Press keys…</span>
                      {:else if keys.length}
                        {#each keys as k, i}
                          {#if i > 0}<span class="or">or</span>{/if}
                          <span class="combo">{#each prettyKeys(k) as part}<span class="kbd">{part}</span>{/each}</span>
                        {/each}
                      {:else}
                        <span class="none">None</span>
                      {/if}
                    </button>
                    <button class="reset" class:show={custom} disabled={!custom} title="Reset to default" aria-label="Reset {c.label} to default" onclick={() => resetOne(c.id)}><Icon name="undo" size={13} /></button>
                  </div>
                {/each}
              </div>
            {/each}
            {#if !fq}
              <h4>Built in</h4>
              <div class="cmds">
                {#each FIXED as f}
                  <div class="cmd fixed"><span class="clabel">{f.label}</span><span class="keys static"><span class="kbd">{f.keys}</span></span><span class="reset"></span></div>
                {/each}
              </div>
            {/if}
          </section>
        {/if}
      </div>

      <footer>
        <span class="faint">Changes apply right away.</span>
        <button class="btn primary" onclick={close}>Done</button>
      </footer>
    </div>
  </div>
</div>

<style>
  .combo { display: inline-flex; align-items: baseline; gap: 2px; white-space: nowrap; }
  .combo .plus { color: var(--ink-3); }
  .backdrop { position: fixed; inset: 0; z-index: 100; background: var(--backdrop); display: grid; place-items: center; padding: 20px; animation: dim 0.14s ease-out; }
  @keyframes dim { from { background-color: transparent; } }
  .prefs {
    width: min(860px, 100%); height: min(640px, 100%); display: grid; grid-template-columns: 200px 1fr;
    background: var(--surface); border: 1px solid var(--line); border-radius: 12px; box-shadow: var(--shadow-pop); overflow: hidden;
    animation: rise 0.14s ease-out;
  }
  @keyframes rise { from { translate: 0 6px; opacity: 0; } }
  nav { background: var(--bg); border-right: 1px solid var(--line); padding: 16px 10px; display: flex; flex-direction: column; gap: 2px; }
  nav h2 { margin: 0 8px 12px; font-size: calc(var(--fs) * 16); font-weight: 700; }
  nav button { display: flex; align-items: center; gap: 9px; padding: 7px 10px; border-radius: 7px; color: var(--ink-2); font-weight: 600; text-align: left; }
  nav button:hover { background: var(--surface-3); color: var(--ink); }
  nav button.on { background: var(--sel); color: var(--ink); }

  .content { display: flex; flex-direction: column; min-width: 0; min-height: 0; }
  header { display: flex; align-items: center; justify-content: space-between; padding: 14px 16px 10px 24px; }
  h3 { margin: 0; font-size: calc(var(--fs) * 17); font-weight: 700; }
  .close { display: grid; place-items: center; width: 30px; height: 30px; border-radius: 7px; color: var(--ink-2); }
  .close:hover { background: var(--surface-3); color: var(--ink); }
  .scroll { flex: 1; overflow-y: auto; padding: 0 24px 20px; }
  footer { display: flex; align-items: center; justify-content: space-between; padding: 10px 16px 12px 24px; border-top: 1px solid var(--line-soft); font-size: calc(var(--fs) * 12); }

  section { padding: 10px 0 14px; border-bottom: 1px solid var(--line-soft); }
  section:last-child { border-bottom: 0; }
  h4 { margin: 8px 0 10px; font-size: calc(var(--fs) * 13); font-weight: 700; color: var(--ink-2); }

  .themes { display: grid; grid-template-columns: repeat(3, 1fr); gap: 10px; }
  .theme {
    display: flex; flex-direction: column; gap: 4px; padding: 8px; border-radius: 10px; text-align: left;
    border: 1px solid var(--line); background: var(--surface);
  }
  .theme:hover { border-color: var(--ink-3); }
  .theme.on { border-color: var(--accent); box-shadow: 0 0 0 2px var(--accent-soft); }
  .tname { display: flex; align-items: center; justify-content: space-between; font-weight: 700; margin-top: 4px; }
  .tname :global(svg) { color: var(--accent); }
  .tdesc { font-size: calc(var(--fs) * 11.5); color: var(--ink-3); line-height: 1.35; }

  .swatch {
    position: relative; display: grid; grid-template-columns: 22% 1fr; grid-template-rows: 10px 1fr;
    height: 74px; border-radius: 6px; overflow: hidden; background: var(--p-surface); border: 1px solid var(--p-line);
  }
  .swatch.split { display: grid; grid-template-columns: 1fr 1fr; grid-template-rows: 1fr; background: none; }
  .half { display: grid; grid-template-rows: 10px 1fr; background: var(--p-surface); }
  .sw-top { grid-column: 1 / -1; background: var(--p-bg); border-bottom: 1px solid var(--p-line); }
  .sw-side { background: var(--p-bg); border-right: 1px solid var(--p-line); }
  .sw-main { display: flex; flex-direction: column; gap: 4px; padding: 6px; }
  .sw-row { display: flex; align-items: center; gap: 5px; height: 9px; padding: 0 3px; border-radius: 3px; }
  .sw-row.sel { background: var(--p-sel); }
  .sw-row i { --d: 6px; }
  .sw-row b { height: 3px; flex: 1; border-radius: 2px; background: var(--p-ink); opacity: 0.6; }
  .sw-diff { display: flex; flex-direction: column; gap: 2px; margin-top: 2px; }
  .sw-diff em { height: 5px; border-radius: 2px; }
  .sw-diff .add { background: var(--p-add); }
  .sw-diff .del { background: var(--p-del); width: 70%; }

  .row { display: flex; align-items: center; gap: 16px; margin: 8px 0; }
  .label { width: 110px; color: var(--ink-2); flex: none; }
  .row :global(.select) { width: auto; }
  .row input.mono { flex: 1; min-width: 0; }
  .presets { display: flex; gap: 6px; flex-wrap: wrap; margin-top: 6px; }
  .seg { display: inline-flex; background: var(--surface-3); border-radius: 8px; padding: 2px; flex-wrap: wrap; }
  .seg button { padding: 4px 12px; border-radius: 6px; font-weight: 600; color: var(--ink-2); }
  .seg button.on { background: var(--surface); color: var(--ink); box-shadow: 0 1px 2px rgba(0, 0, 0, 0.15); }
  .size { display: flex; align-items: center; gap: 8px; }
  .size input[type="range"] { width: 180px; accent-color: var(--accent); }
  .step { display: grid; place-items: center; width: 26px; height: 26px; border-radius: 6px; border: 1px solid var(--line); background: var(--btn-bg); }
  .step:hover:not(:disabled) { background: var(--btn-hover); }
  .val { width: 44px; font-variant-numeric: tabular-nums; color: var(--ink-2); }
  .link { color: var(--accent); font-weight: 600; }
  .link:disabled { color: var(--ink-3); }
  .hint { margin: 6px 0 0; font-size: calc(var(--fs) * 12); color: var(--ink-3); }
  .tip { margin: 12px 0 0; padding: 8px 12px; border-radius: 8px; background: var(--accent-soft); font-size: calc(var(--fs) * 12); display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }

  .sample { margin-top: 12px; border: 1px solid var(--line); border-radius: 8px; overflow: hidden; background: var(--surface); line-height: 1.6; }
  .sl { display: grid; grid-template-columns: 40px 1fr; white-space: pre; }
  .sl .n { text-align: right; padding-right: 10px; color: var(--ink-3); font-size: calc(var(--cs) * 11); }
  .sl.add { background: var(--add-bg); }
  .sl.del { background: var(--del-bg); }

  .toggle { display: flex; gap: 12px; align-items: flex-start; padding: 8px 0; }
  .hint.first { margin: 0 0 10px; }
  .tpl { border: 1px solid var(--line); border-radius: 8px; padding: 8px; margin-bottom: 8px; display: flex; flex-direction: column; gap: 6px; background: var(--surface-2); }
  .tplhead { display: flex; gap: 6px; align-items: center; }
  .tpl textarea { font-size: calc(var(--cs) * 12); resize: vertical; }
  .prof { display: grid; grid-template-columns: 1fr 1.3fr auto; gap: 6px; margin-bottom: 6px; align-items: center; }
  code { font-family: var(--font-mono); font-size: calc(var(--cs) * 11.5); }
  .toggle input { margin-top: 3px; }
  .toggle span { display: flex; flex-direction: column; gap: 2px; }
  .toggle small { color: var(--ink-3); font-size: calc(var(--fs) * 12); }

  .version { margin-top: auto; font-size: calc(var(--fs) * 11.5); color: var(--ink-3) !important; font-weight: 500 !important; font-variant-numeric: tabular-nums; }
  nav .pip { --d: 7px; background: var(--accent); margin-left: auto; }
  .about { display: flex; align-items: center; gap: 14px; padding: 6px 0 4px; }
  .about img { border-radius: 10px; flex: none; }
  .about div { display: flex; flex-direction: column; gap: 2px; flex: 1; min-width: 0; }
  .about b { font-size: calc(var(--fs) * 15); }
  .about small, .rel-head small { color: var(--ink-3); font-size: calc(var(--fs) * 12); }
  .upd-error { display: flex; gap: 8px; align-items: flex-start; margin: 12px 0 0; padding: 8px 12px; border-radius: 8px; background: var(--warn-soft); color: var(--ink); font-size: calc(var(--fs) * 12.5); user-select: text; }
  .upd-error :global(svg) { color: var(--warn); flex: none; margin-top: 2px; }
  .uptodate { display: flex; align-items: center; gap: 6px; margin: 12px 0 0; font-weight: 600; }
  .uptodate :global(svg) { color: var(--add-ink); }
  .release { margin-top: 14px; padding: 12px 14px; border: 1px solid var(--accent); border-radius: 10px; background: var(--accent-soft); display: flex; flex-direction: column; gap: 10px; }
  .rel-head { display: flex; align-items: flex-start; justify-content: space-between; gap: 12px; }
  .rel-head div { display: flex; flex-direction: column; gap: 2px; }
  .notes {
    max-height: 180px; overflow-y: auto; user-select: text; padding: 8px 12px; border-radius: 7px;
    background: var(--surface); border: 1px solid var(--line-soft); font-size: calc(var(--fs) * 12.5); line-height: 1.5;
    display: flex; flex-direction: column; gap: 2px;
  }
  .notes b { margin-top: 6px; }
  .notes b:first-child { margin-top: 0; }
  .notes .li { position: relative; padding-left: 14px; }
  .notes .li::before { content: ""; position: absolute; left: 3px; top: 0.62em; width: 4px; height: 4px; border-radius: 50%; background: var(--ink-3); }
  .rel-actions { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .release .hint { margin: 0; }
  .progress { height: 6px; border-radius: 3px; background: var(--surface-3); overflow: hidden; }
  .bar { height: 100%; background: var(--accent); border-radius: 3px; transition: width 0.2s; }
  .bar.indeterminate { width: 30%; animation: slide-bar 1.1s ease-in-out infinite; }
  @keyframes slide-bar { from { translate: -100% 0; } to { translate: 340% 0; } }

  .kb { padding-top: 4px; }
  .kbtools { display: flex; gap: 10px; align-items: center; }
  .search {
    flex: 1; display: flex; align-items: center; gap: 6px; padding: 0 9px; height: 30px;
    border: 1px solid var(--line); border-radius: var(--radius); color: var(--ink-3); background: var(--input-bg);
  }
  .search input { border: 0; padding: 0; height: 28px; background: transparent; box-shadow: none; }
  .cmds { display: flex; flex-direction: column; }
  .cmd { display: grid; grid-template-columns: 1fr auto 28px; align-items: center; gap: 8px; padding: 3px 0; border-bottom: 1px solid var(--line-soft); }
  .cmd:last-child { border-bottom: 0; }
  .clabel { display: flex; flex-direction: column; }
  .note { color: var(--warn); font-size: calc(var(--fs) * 11.5); }
  .keys {
    display: flex; align-items: center; gap: 6px; justify-content: flex-end; min-width: 150px; min-height: 28px;
    padding: 3px 8px; border-radius: 7px; border: 1px solid transparent;
  }
  .keys:hover:not(.static) { border-color: var(--line); background: var(--surface-2); }
  .keys.rec { border-color: var(--accent); background: var(--accent-soft); }
  .keys.static { cursor: default; }
  .combo { display: inline-flex; gap: 3px; }
  .or { color: var(--ink-3); font-size: calc(var(--fs) * 11); }
  .press { color: var(--accent); font-weight: 600; }
  .none { color: var(--ink-3); }
  .reset { display: grid; place-items: center; width: 26px; height: 26px; border-radius: 6px; color: var(--ink-3); visibility: hidden; }
  .reset.show { visibility: visible; }
  .reset:hover { background: var(--surface-3); color: var(--ink); }
  .kb h4 { margin-top: 18px; }

  @media (max-width: 760px) {
    .prefs { grid-template-columns: 1fr; }
    nav { flex-direction: row; flex-wrap: wrap; border-right: 0; border-bottom: 1px solid var(--line); }
    .themes { grid-template-columns: repeat(2, 1fr); }
  }
</style>
