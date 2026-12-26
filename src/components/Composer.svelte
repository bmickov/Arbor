<script lang="ts">
  import { keyText } from "../lib/platform";
  import { api, type Identity } from "../lib/api";
  import * as act from "../lib/actions";
  import { agentName, STYLES } from "../lib/agents";
  import { relTime } from "../lib/format";
  import { app, plainError } from "../lib/state.svelte";
  import { dialog, menu, toasts, type MenuItem } from "../lib/ui.svelte";
  import Icon from "./Icon.svelte";
  import Suggest from "./Suggest.svelte";

  let subject = $state("");
  let body = $state("");
  let amend = $state(false);
  let skipHooks = $state(false);
  // Sign this commit; starts from the repository's commit.gpgsign.
  let sign = $state(false);
  $effect(() => {
    void app.path;
    app.loadSigning();
  });
  // Follow the repository's setting when it changes, but don't undo a box
  // you ticked yourself just because the settings were read again.
  let signDefault: boolean | null = null;
  $effect(() => {
    const on = app.signing?.enabled ?? false;
    if (on !== signDefault) {
      signDefault = on;
      sign = on;
    }
  });
  let saved: { subject: string; body: string } | null = null;
  let loadedFor = "";

  const st = $derived(app.status);
  const draftKey = $derived(`arbor.draft.${app.path}`);

  // Restore the draft for this repository.
  $effect(() => {
    if (loadedFor === app.path) return;
    loadedFor = app.path;
    amend = false;
    prefilled = null;
    try {
      const d = JSON.parse(localStorage.getItem(draftKey) || "null");
      subject = d?.subject ?? "";
      body = d?.body ?? "";
      coauthors = Array.isArray(d?.coauthors) ? d.coauthors : [];
    } catch {
      subject = body = "";
      coauthors = [];
    }
  });

  $effect(() => {
    const d = { subject, body, coauthors };
    if (!amend) {
      try {
        localStorage.setItem(draftKey, JSON.stringify(d));
      } catch {}
    }
  });

  // A message handed over by "Apply patch" (from an email patch).
  let seenPrefill = 0;
  $effect(() => {
    const p = app.prefillMessage;
    if (!p || p.at <= seenPrefill) return;
    seenPrefill = p.at;
    if (subject.trim() || body.trim()) {
      dialog.confirm("Use the patch's message?", `Replace your message with “${p.subject}”?`, "Replace").then((ok) => ok && ((subject = p.subject), (body = p.body)));
    } else {
      subject = p.subject;
      body = p.body;
    }
  });

  // Prefill git's prepared message when a merge, cherry-pick or revert stopped
  // on conflicts, and take it away again if that's aborted (unless edited).
  let prefilled: { subject: string; body: string } | null = null;
  $effect(() => {
    const busy = st?.state === "merge" || st?.state === "squash" || st?.state === "cherrypick" || st?.state === "revert";
    if (busy && !subject && st?.mergeMessage) {
      const [s, ...rest] = st.mergeMessage.split("\n");
      subject = s;
      body = rest.join("\n").trim();
      prefilled = { subject, body };
    } else if (st && !busy && prefilled) {
      if (subject === prefilled.subject && body === prefilled.body) subject = body = "";
      prefilled = null;
    }
  });

  async function toggleAmend() {
    amend = !amend;
    if (amend) {
      saved = { subject, body };
      const m = (await api.headMessage(app.path)) ?? "";
      const [s, ...rest] = m.split("\n");
      subject = s;
      body = rest.join("\n").trim();
    } else if (saved) {
      subject = saved.subject;
      body = saved.body;
      saved = null;
    }
  }

  const staged = $derived(st?.staged.length ?? 0);
  const merging = $derived(st?.state === "merge" || st?.state === "squash" || st?.state === "cherrypick" || st?.state === "revert");
  const rebasePaused = $derived(!!st?.pausedRebase);
  const canCommit = $derived(
    !!subject.trim() && !app.busy && !rebasePaused && !st?.conflicted.length && (staged > 0 || amend || merging),
  );
  const label = $derived(
    amend ? "Amend last commit" : st?.state === "cherrypick" ? "Commit cherry-pick" : st?.state === "revert" ? "Commit revert" : st?.state === "squash" ? "Commit squash merge" : merging ? "Commit merge" : staged ? `Commit ${staged} file${staged === 1 ? "" : "s"}` : "Commit",
  );

  /** The message as committed: summary, description, then co-author trailers. */
  function fullMessage(): string {
    let text = body.trim() ? `${subject.trim()}\n\n${body.trim()}` : subject.trim();
    const trailers = coauthors.filter((c) => !text.includes(`<${c.email}>`)).map((c) => `Co-authored-by: ${c.name} <${c.email}>`);
    if (trailers.length) text += `\n\n${trailers.join("\n")}`;
    return text;
  }

  async function commit(thenPush = false) {
    if (!canCommit) return;
    const message = fullMessage();
    const path = app.path;
    const wasAmend = amend;
    // Amending a commit that's already pushed needs a force push to follow.
    // (Nothing to push ahead of the upstream means HEAD is on it, too.)
    const st0 = app.status;
    const replacesPushed = amend && !!st0?.head && (act.pushedSet().has(st0.head) || (!!st0.upstream && st0.ahead === 0));
    if (thenPush && replacesPushed && !(await dialog.confirm(
      "Replace the pushed commit?",
      `Your last commit is already on ${app.status?.upstream}. The amended one replaces it there with a force push, which affects anyone else using this branch.`,
      "Amend and force push",
      true,
    ))) return;
    const r = await app.act(wasAmend ? "Amending" : "Committing", (_c, at, noHooks) => api.commit(at!, message, wasAmend, skipHooks || !!noHooks, sign));
    if (!r) return;
    remember(path, message);
    try {
      localStorage.removeItem(`arbor.draft.${path}`);
    } catch {}
    // Hooks can take a while: you may be writing another repository's
    // message by now, which stays as it is.
    const here = app.path === path;
    if (here) {
      subject = "";
      body = "";
      coauthors = [];
      amend = false;
      saved = null;
    }
    if (!thenPush || !here) toasts.push("success", app.where(path, `${wasAmend ? "Amended" : "Committed"} ${r.short}.`), here ? { label: "Undo", run: () => app.undo() } : undefined);
    if (thenPush && here) await (replacesPushed ? act.forcePush() : act.push());
  }

  // Suggestions at the caret: gitmoji, and the files being committed first.
  let hints = $state<Suggest>();
  const files = $derived([...(st?.staged ?? []), ...(st?.conflicted ?? []), ...(st?.unstaged ?? [])].map((f) => f.path));

  function key(e: KeyboardEvent) {
    if (hints?.key(e)) return;
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      e.stopPropagation();
      commit(e.shiftKey);
    }
  }

  // ------------------------------------------------- recent messages
  // The last messages committed here, to use again after an Undo, say.
  const RECENT = 12;
  const recentKey = (path: string) => `arbor.recent.${path}`;
  function recentMessages(path: string): { text: string; at: number }[] {
    try {
      const v = JSON.parse(localStorage.getItem(recentKey(path)) || "[]");
      return Array.isArray(v) ? v.filter((m) => typeof m?.text === "string") : [];
    } catch {
      return [];
    }
  }
  function remember(path: string, text: string) {
    const list = [{ text, at: Date.now() }, ...recentMessages(path).filter((m) => m.text !== text)].slice(0, RECENT);
    try {
      localStorage.setItem(recentKey(path), JSON.stringify(list));
    } catch {}
  }
  async function useMessage(text: string) {
    if ((subject.trim() || body.trim()) && !(await dialog.confirm("Replace the message?", "This replaces what you've written so far.", "Replace"))) return;
    const [s, ...rest] = text.split("\n");
    subject = s;
    // Co-authors come back as people, not as text.
    const lines = rest.join("\n").trim().split("\n");
    const found: { name: string; email: string }[] = [];
    const kept = lines.filter((l) => {
      const m = /^Co-authored-by:\s*(.+?)\s*<([^>]+)>\s*$/i.exec(l);
      if (m) found.push({ name: m[1], email: m[2] });
      return !m;
    });
    body = kept.join("\n").trim();
    coauthors = found;
    summaryEl?.focus();
  }
  function recentMenu(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const list = recentMessages(app.path);
    const items: MenuItem[] = list.length
      ? list.map((m) => ({ label: m.text.split("\n")[0], hint: relTime(Math.floor(m.at / 1000)), action: () => useMessage(m.text) }))
      : [{ label: "Messages you commit here appear here", disabled: true }];
    menu.under(r, items, "Recent messages");
  }

  // ------------------------------------------- written by an agent
  // Preferences → Commits says which. It gets the staged changes.
  let writing = $state<string | null>(null);
  const agent = $derived(app.settings.agent ? agentName(app.settings.agent, app.settings.agentCommand) : "");
  const describable = $derived(staged > 0 || amend || !!st?.unstaged.length);

  async function write(reword = false) {
    if (writing || !describable) return;
    const path = (writing = app.path);
    const was = { subject, body };
    const { agent: id, agentCommand: command, agentStyle: style, agentInstructions: instructions } = app.settings;
    try {
      const m = await api.writeMessage(path, { agent: id, command, style, instructions, amend, draft: reword ? `${subject}\n\n${body}` : "" });
      const use = () => {
        subject = m.summary;
        body = m.body;
      };
      if (app.path !== path) {
        // Another repository is open by now: into that one's draft, if it's
        // still what it was.
        const key = `arbor.draft.${path}`;
        const d = JSON.parse(localStorage.getItem(key) || "{}");
        if ((d.subject ?? "") === was.subject && (d.body ?? "") === was.body) localStorage.setItem(key, JSON.stringify({ ...d, subject: m.summary, body: m.body }));
      } else if (subject !== was.subject || body !== was.body) {
        // You went on typing: don't write over that.
        toasts.push("info", `${agent} wrote “${m.summary}”.`, { label: "Use it", run: use }, 12000);
      } else {
        use();
        if (was.subject.trim() || was.body.trim()) toasts.push("info", "Replaced the message.", { label: "Put it back", run: () => ((subject = was.subject), (body = was.body)) }, 8000);
      }
    } catch (e) {
      if (!String(e).startsWith("CANCELLED:")) toasts.push("error", plainError(e));
    } finally {
      writing = null;
    }
  }

  function writeMenu(e: MouseEvent) {
    e.preventDefault();
    const has = !!(subject.trim() || body.trim());
    menu.under((e.currentTarget as HTMLElement).getBoundingClientRect(), [
      { label: has ? "Write a new message" : "Write the message", disabled: !describable, action: () => write() },
      { label: "Reword what's written", disabled: !describable || !has, action: () => write(true) },
      { label: "Style", header: true },
      ...STYLES.map((x) => ({ label: x.name, checked: app.settings.agentStyle === x.id, action: () => { app.settings.agentStyle = x.id; app.saveSettings(); } })),
      { separator: true },
      { label: "Settings…", action: () => (app.prefs = "commits") },
    ], agent);
  }
  function writeClick(e: MouseEvent) {
    if (writing) return void api.stopWriting(writing);
    // Something's there already: replace it, or put it better?
    if (subject.trim() || body.trim()) writeMenu(e);
    else write();
  }

  // -------------------------------------------------------- co-authors
  // As on GitHub: each one becomes a "Co-authored-by:" line at the end.
  let coauthors = $state<{ name: string; email: string }[]>([]);
  function addCoauthor(p: { name: string; email: string }) {
    if (!coauthors.some((c) => c.email.toLowerCase() === p.email.toLowerCase())) coauthors = [...coauthors, p];
  }
  async function someoneElse() {
    const r = await dialog.show({
      title: "Add a co-author",
      body: "They're credited with a Co-authored-by line, which GitHub, GitLab and others show on the commit.",
      fields: [
        { key: "name", label: "Name", value: "" },
        { key: "email", label: "Email", value: "", placeholder: "The address their account uses" },
      ],
      confirm: "Add",
      validate: (v) => (!String(v.name).trim() ? "Enter a name." : !/^\S+@\S+$/.test(String(v.email).trim()) ? "Enter an email address." : null),
    });
    if (r.button === "confirm") addCoauthor({ name: String(r.values.name).trim(), email: String(r.values.email).trim() });
  }
  async function coauthorMenu(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    // The history may not be loaded yet (History not opened): read some.
    const log = app.log.length ? app.log : await api.log(app.path, "head", 500).then((l) => l.rows).catch(() => []);
    // People who committed here recently, most recent first.
    const seen = new Set([who?.email?.toLowerCase(), ...coauthors.map((c) => c.email.toLowerCase())]);
    const people: { name: string; email: string }[] = [];
    for (const row of log) {
      const k = row.email.toLowerCase();
      if (seen.has(k) || !row.email.includes("@")) continue;
      seen.add(k);
      people.push({ name: row.author, email: row.email });
      if (people.length >= 12) break;
    }
    menu.under(r, [
      ...people.map((p) => ({ label: p.name, hint: p.email, action: () => addCoauthor(p) })),
      ...(people.length ? [{ separator: true } as MenuItem] : []),
      { label: "Someone else…", action: someoneElse },
    ], "Add a co-author");
  }

  const over = $derived(subject.length > 72);

  // ------------------------------------------------ who commits (profiles)
  let who = $state<Identity | null>(null);
  $effect(() => {
    const path = app.path;
    void app.version;
    api.getIdentity(path).then((i) => app.path === path && (who = i)).catch(() => (who = null));
  });

  async function setWho(name: string | null, email: string | null) {
    await app.act("Changing author", () => api.setIdentity(app.path, name, email), {
      success: name ? `You now commit as ${name} in this repository.` : "This repository now uses your global name and email.",
    });
    who = await api.getIdentity(app.path).catch(() => null);
  }

  async function customWho() {
    const r = await dialog.show({
      title: "Commit as…",
      body: "Used for commits in this repository only.",
      fields: [
        { key: "name", label: "Name", value: who?.name ?? "" },
        { key: "email", label: "Email", value: who?.email ?? "" },
        { key: "save", label: "Also save as a profile", type: "checkbox", checked: true },
      ],
      confirm: "Use",
      validate: (v) => (!String(v.name).trim() ? "Enter a name." : !/^\S+@\S+$/.test(String(v.email).trim()) ? "Enter an email address." : null),
    });
    if (r.button !== "confirm") return;
    const name = String(r.values.name).trim(), email = String(r.values.email).trim();
    if (r.values.save && !app.settings.profiles.some((p) => p.email === email && p.name === name)) {
      app.settings.profiles.push({ name, email });
      app.saveSettings();
    }
    await setWho(name, email);
  }

  function whoMenu(e: MouseEvent) {
    const profiles = app.settings.profiles.filter((p) => p.name.trim() && p.email.trim());
    const items: MenuItem[] = [
      ...profiles.map((p) => ({
        label: p.name,
        hint: p.email + (who?.email === p.email && who?.name === p.name ? "  ✓" : ""),
        action: () => setWho(p.name, p.email),
      })),
      ...(profiles.length ? [{ separator: true } as MenuItem] : []),
      { label: "Someone else…", action: customWho },
      { label: "Use my global name and email", disabled: !who?.local, action: () => setWho(null, null) },
      { separator: true },
      { label: "Edit profiles…", action: () => (app.prefs = "commits") },
    ];
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu.under(r, items, "Commit as");
  }

  // ----------------------------------------------------------- templates
  async function useTemplate(text: string) {
    if ((subject.trim() || body.trim()) && !(await dialog.confirm("Replace the message?", "The template replaces what you've written so far.", "Replace"))) return;
    // Like git, lines starting with # are instructions, not part of the message.
    const lines = text.replace(/\r/g, "").split("\n").filter((l) => !l.startsWith("#"));
    subject = (lines.shift() ?? "").trimEnd();
    body = lines.join("\n").replace(/^\n+/, "").trimEnd();
    if (body) body += "\n";
    summaryEl?.focus();
  }

  async function templateMenu(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const own = await api.commitTemplate(app.path).catch(() => null);
    const saved = app.settings.commitTemplates.filter((t) => t.text.trim());
    const items: MenuItem[] = [
      ...saved.map((t) => ({ label: t.name.trim() || t.text.split("\n")[0], action: () => useTemplate(t.text) })),
      ...(own ? [{ label: "This repository's template", hint: "commit.template", action: () => useTemplate(own) }] : []),
      ...(saved.length || own ? [{ separator: true } as MenuItem] : [{ label: "No templates yet", disabled: true } as MenuItem]),
      { label: saved.length ? "Edit templates…" : "Add a template…", action: () => (app.prefs = "commits") },
    ];
    menu.under(r, items, "Commit templates");
  }

  // Commit and focus requests from keyboard shortcuts.
  let summaryEl = $state<HTMLInputElement>();
  const fresh = (t: number) => Date.now() - t < 1500;
  let seenCommit = 0;
  let seenPush = 0;
  let seenFocus = 0;
  $effect(() => {
    const t = app.commitRequest;
    if (t > seenCommit && fresh(t) && summaryEl) {
      seenCommit = t;
      if (canCommit) commit();
      else summaryEl.focus();
    }
  });
  $effect(() => {
    const t = app.commitPushRequest;
    if (t > seenPush && fresh(t) && summaryEl) {
      seenPush = t;
      if (canCommit) commit(true);
      else summaryEl.focus();
    }
  });

  let seenAmend = 0;
  $effect(() => {
    const t = app.amendRequest;
    if (t > seenAmend && fresh(t) && summaryEl) {
      seenAmend = t;
      if (!st?.head || merging) toasts.push("info", merging ? "Finish this merge first." : "There's no commit to amend yet.");
      else if (!amend) toggleAmend();
      summaryEl.focus();
    }
  });

  let seenWrite = 0;
  $effect(() => {
    const t = app.writeRequest;
    if (t > seenWrite && fresh(t) && agent) {
      seenWrite = t;
      document.querySelector<HTMLElement>("[data-write]")?.click();
    }
  });

  function commitMenu(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu.open(r.right - 240, r.bottom + 4, [
      { label: amend ? "Amend and push" : "Commit and push", hint: "Ctrl+Shift+Enter", disabled: !canCommit, action: () => commit(true) },
    ], null, { minWidth: 240, flipY: r.top - 4 });
  }
  $effect(() => {
    const t = app.focusComposer;
    if (t > seenFocus && fresh(t) && summaryEl) {
      seenFocus = t;
      summaryEl.focus();
    }
  });
</script>

<div class="composer">
  <div class="meta">
    <button class="who" class:missing={who && !who.email} onclick={whoMenu} title="Who this commit is by. Click to switch, per repository.">
      <Icon name="commit" size={12} />
      {#if who?.email}
        <span class="names"><span class="wname">{who.name ?? "(no name)"} <Icon name="down" size={11} /></span><span class="wmail">{who.email}</span></span>
      {:else}
        <span class="wname">Choose who you commit as <Icon name="down" size={11} /></span>
      {/if}
    </button>
    <span class="sp"></span>
    {#if agent}
      <button class="tplbtn icon" data-write onclick={writeClick} oncontextmenu={writeMenu} disabled={!writing && !describable}
        title={writing ? `${agent} is writing the message. Click to stop.` : `Write the message with ${agent}`} aria-label={writing ? "Stop writing" : `Write the message with ${agent}`}>
        {#if writing}<span class="spinner"></span>{:else}<Icon name="sparkle" size={13} />{/if}</button>
    {/if}
    <button class="tplbtn icon" onclick={recentMenu} title="Recent messages" aria-label="Recent messages"><Icon name="history" size={13} /></button>
    <button class="tplbtn icon" onclick={coauthorMenu} title="Add a co-author" aria-label="Add a co-author"><Icon name="people" size={13} /></button>
    <button class="tplbtn" onclick={templateMenu}>Template <Icon name="down" size={11} /></button>
  </div>
  <div class="subject">
    <input bind:this={summaryEl} placeholder={writing === app.path ? "Writing…" : amend ? "Message of the amended commit" : "Summary"} bind:value={subject} onkeydown={key}
      oninput={(e) => hints?.update(e)} onselect={(e) => hints?.update(e)} onkeyup={(e) => hints?.update(e)} onclick={() => hints?.close()} onblur={() => hints?.close()}
      spellcheck="true" aria-label="Commit summary" />
    <span class="len" class:over title="Keep the summary under 72 characters">{subject.length || ""}</span>
  </div>
  <textarea rows="3" placeholder="Description" bind:value={body} onkeydown={key}
    oninput={(e) => hints?.update(e)} onselect={(e) => hints?.update(e)} onkeyup={(e) => hints?.update(e)} onclick={() => hints?.close()} onscroll={(e) => hints?.update(e)} onblur={() => hints?.close()}
    spellcheck="true" aria-label="Commit description"></textarea>
  <Suggest bind:this={hints} {files} />
  {#if coauthors.length}
    <div class="coauthors" aria-label="Co-authors">
      <span class="faint">With</span>
      {#each coauthors as c (c.email)}
        <span class="chip" title="Co-authored-by: {c.name} <{c.email}>">{c.name}
          <button onclick={() => (coauthors = coauthors.filter((x) => x !== c))} aria-label="Remove {c.name}"><Icon name="x" size={10} /></button></span>
      {/each}
    </div>
  {/if}
  <div class="row">
    <label title="Replace the last commit with these staged changes and message"><input type="checkbox" checked={amend} onchange={toggleAmend} disabled={!st?.head || merging} /> Amend</label>
    <label title="Commit without running the repository's hooks (pre-commit, commit-msg and the others)"><input type="checkbox" bind:checked={skipHooks} /> Skip hooks</label>
    {#if app.signing?.enabled || app.signing?.key}
      <label title={sign ? `Sign with ${app.signing.format === "ssh" ? "SSH" : app.signing.format === "x509" ? "X.509" : "GPG"}${app.signing.key ? ` key ${app.signing.key}` : ""}. Set up in Preferences → Commits.` : "Commit without a signature"}>
        <input type="checkbox" bind:checked={sign} /> Sign</label>
    {/if}
  </div>
  <!-- Full width, as in GitHub Desktop: it doesn't jump about as its label
       changes ("Commit 3 files", "Amend last commit"). -->
  <div class="commitbtn">
    <button class="btn primary main" disabled={!canCommit} onclick={() => commit()} title={keyText("Ctrl+Enter")}>{label}</button>
    <button class="btn primary more" disabled={!canCommit} onclick={commitMenu} aria-label="More ways to commit" title={keyText("Commit and push (Ctrl+Shift+Enter)")}><Icon name="down" size={12} /></button>
  </div>
</div>

<style>
  .composer { border-top: 0; padding: 10px; display: flex; flex-direction: column; gap: 6px; background: var(--surface-2); }
  textarea { flex: 1 1 auto; min-height: 3.6em; resize: none; }
  .subject { position: relative; }
  .subject input { font-weight: 600; padding-right: 36px; }
  .len { position: absolute; right: 9px; top: 50%; translate: 0 -50%; font-size: calc(var(--fs) * 11); color: var(--ink-3); font-variant-numeric: tabular-nums; }
  .len.over { color: var(--danger); font-weight: 700; }
  .row { display: flex; align-items: center; gap: 6px 10px; flex-wrap: wrap; font-size: calc(var(--fs) * 12); color: var(--ink-2); }
  label { display: flex; align-items: center; gap: 4px; white-space: nowrap; }
  .commitbtn { display: flex; }
  .commitbtn .main { flex: 1; min-width: 0; justify-content: center; border-top-right-radius: 0; border-bottom-right-radius: 0; }
  .commitbtn .more { border-top-left-radius: 0; border-bottom-left-radius: 0; padding: 0 6px; margin-left: 1px; }
  .coauthors { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 6px; font-size: calc(var(--fs) * 12); }
  .chip {
    display: inline-flex; align-items: center; gap: 2px; height: 22px; padding: 0 2px 0 8px; border-radius: 11px;
    background: var(--surface-3); color: var(--ink-2); font-weight: 600;
  }
  .chip button { display: grid; place-items: center; width: 18px; height: 18px; border-radius: 50%; color: var(--ink-3); }
  .chip button:hover { background: var(--surface); color: var(--ink); }
  .sp { flex: 1; }
  .meta { display: flex; align-items: center; gap: 8px; font-size: calc(var(--fs) * 11.5); color: var(--ink-3); margin: -2px 0 0; }
  .who, .tplbtn { display: inline-flex; align-items: center; gap: 5px; min-width: 0; padding: 2px 6px; margin-left: -6px; border-radius: 5px; color: var(--ink-3); }
  .tplbtn { margin: 0 -6px 0 0; flex: none; }
  .tplbtn.icon { margin: 0; padding: 3px 5px; }
  .tplbtn:disabled { opacity: 0.45; }
  .spinner { --d: 11px; margin: 1px; }
  .who:hover, .tplbtn:hover:not(:disabled) { background: var(--surface-3); color: var(--ink-2); }
  .who.missing { color: var(--warn); }
  /* One line. An address that would come down to a few letters goes to the
     next, out of sight. */
  .names { flex: 0 1 auto; min-width: 0; display: flex; flex-wrap: wrap; column-gap: 5px; height: 1lh; overflow: hidden; }
  .wname, .wmail { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .wname { flex: 0 1 auto; max-width: 100%; font-weight: 600; color: var(--ink-2); }
  .wname :global(svg) { vertical-align: middle; }
  .wmail { flex: 1 1 8em; max-width: max-content; }
</style>
