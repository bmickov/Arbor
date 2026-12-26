// Questions from ssh and git while they talk to a server: the passphrase of
// a key, whether to trust a server seen for the first time, a security key
// waiting to be touched. They come from the backend (src-tauri/src/ask.rs),
// which hands the answers back.

import { listen } from "@tauri-apps/api/event";
import { api } from "./api";
import { app } from "./state.svelte";
import { dialog, toasts, type DialogSpec } from "./ui.svelte";

interface Question {
  id: number;
  repo: string;
  kind: "secret" | "text" | "trust" | "confirm" | "notice";
  /** ssh's own words. */
  prompt: string;
  /** The key file or server it's about. */
  about: string | null;
  /** The last answer didn't work. */
  again: boolean;
}

const file = (path: string) => path.split(/[\\/]/).pop() ?? path;

/** The dialog for a question, with its answer in the field "v" (if it has one). */
export function dialogFor(q: Question): DialogSpec {
  if (q.kind === "trust") {
    // "github.com (140.82.121.4)", or just the address when that's all there is.
    const [name, address] = (q.about ?? "this server").split(/ (?=\()/);
    const server = address && address !== `(${name})` ? `${name} ${address}` : name;
    const key = /(\S+) key fingerprint is:?\s*(\S+?)\.?(?:\s|$)/.exec(q.prompt);
    return {
      title: `Trust ${name}?`,
      body: `This computer hasn't connected to ${server} over SSH before.${key ? ` Its ${key[1]} key is:\n\n${key[2]}\n\nIf the site publishes its fingerprints (GitHub, GitLab and Bitbucket do), check that this is one of them.` : ""}`,
      confirm: "Trust and connect",
    };
  }
  if (q.kind === "confirm") return { title: "Allow this?", body: q.prompt, confirm: "Allow" };
  const key = q.kind === "secret" && /passphrase/i.test(q.prompt) && q.about;
  const server = !key && /password/i.test(q.prompt) && q.about;
  const wrong = key ? "That passphrase isn't right. Try again." : "That didn't work. Try again.";
  return {
    title: key ? `Passphrase for ${file(key)}` : server ? `Password for ${server}` : "The server has a question",
    body: [q.again && wrong, key ? `Your SSH key ${key} is locked with a passphrase.` : !server && q.prompt].filter(Boolean).join("\n\n") || undefined,
    fields: [{ key: "v", label: key ? "Passphrase" : server ? "Password" : "Answer", type: q.kind === "secret" ? "password" : "text", hint: q.kind === "secret" ? "Remembered until you quit Arbor. To enter it once per login, add the key to ssh-agent." : undefined }],
    confirm: key ? "Unlock" : "Continue",
  };
}

export async function answerQuestions() {
  const open = new Map<number, () => void>();
  await listen<Question>("ask", async ({ payload: q }) => {
    if (q.kind === "notice") {
      const key = `ask-${q.id}`;
      toasts.push("info", app.where(q.repo, "Touch your security key to go on."), undefined, 120_000, key);
      open.set(q.id, () => toasts.drop(key));
      return;
    }
    const spec = dialogFor(q);
    open.set(q.id, () => dialog.withdraw(spec));
    const r = await dialog.show(spec);
    // Not there any more: ssh gave up waiting, and withdrew it.
    if (!open.delete(q.id)) return;
    const yes = q.kind === "trust" || q.kind === "confirm" ? "yes" : String(r.values.v ?? "");
    api.askReply(q.id, r.button === "confirm" ? yes : null);
  });
  await listen<number>("ask-done", ({ payload: id }) => {
    const close = open.get(id);
    open.delete(id);
    close?.();
  });
}
