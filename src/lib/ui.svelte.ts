// Dialogs, context menus and toasts. Each is a small piece of global state
// rendered once by App.svelte; callers just await a promise.

export interface MenuItem {
  label?: string;
  hint?: string;
  danger?: boolean;
  disabled?: boolean;
  separator?: boolean;
  /** A group's name, above its items (not something to choose). */
  header?: boolean;
  /** The current choice, in a list of choices (a Select). */
  checked?: boolean;
  action?: () => void;
}

export interface MenuOptions {
  /** At least this wide (a Select's list is as wide as its box). */
  minWidth?: number;
  /** Called however the menu closes: chosen, Escape, or a click outside. */
  onClose?: () => void;
  /** Without room below, the menu's bottom goes here (the top of the button
   *  it opened from) rather than over the button. */
  flipY?: number;
}

class MenuState {
  items = $state<MenuItem[]>([]);
  x = $state(0);
  y = $state(0);
  title = $state<string | null>(null);
  minWidth = $state(0);
  flipY = $state<number | null>(null);
  private onClose: (() => void) | undefined;
  /** What had the keyboard before: it gets it back, so arrow keys go on in
   *  the list a menu was opened from. */
  private from: HTMLElement | null = null;
  open(x: number, y: number, items: MenuItem[], title: string | null = null, opts: MenuOptions = {}) {
    if (!this.items.length) this.from = document.activeElement as HTMLElement | null;
    this.onClose?.();
    this.items = items;
    this.title = title;
    this.x = x;
    this.y = y;
    this.minWidth = opts.minWidth ?? 0;
    this.flipY = opts.flipY ?? null;
    this.onClose = opts.onClose;
  }
  /** Open under a button (`r`, its box), or above it where there's no room below. */
  under(r: DOMRect, items: MenuItem[], title: string | null = null, opts: MenuOptions = {}) {
    this.open(r.left, r.bottom + 4, items, title, { ...opts, flipY: r.top - 4 });
  }
  fromEvent(e: MouseEvent, items: MenuItem[], title: string | null = null) {
    e.preventDefault();
    e.stopPropagation();
    this.open(e.clientX, e.clientY, items, title);
  }
  close() {
    this.items = [];
    this.title = null;
    const done = this.onClose;
    this.onClose = undefined;
    done?.();
    const from = this.from;
    this.from = null;
    if (from && from !== document.body && from.isConnected) from.focus({ preventScroll: true });
  }
}
export const menu = new MenuState();

export interface Field {
  key: string;
  label: string;
  value?: string;
  placeholder?: string;
  type?: "text" | "password" | "textarea" | "checkbox";
  checked?: boolean;
  hint?: string;
}

export interface DialogSpec {
  title: string;
  body?: string;
  /** What a program printed, shown as it was, in a box that scrolls. */
  output?: string;
  /** A short scrollable list shown under the body (what's about to be deleted, say).
   *  Items with a key can be ticked: `values` says which are. */
  items?: { text: string; note?: string; warn?: boolean; detail?: string; key?: string; checked?: boolean }[];
  fields?: Field[];
  confirm: string;
  cancel?: string | null;
  danger?: boolean;
  /** Extra buttons that resolve with their id. */
  extra?: { id: string; label: string; danger?: boolean }[];
  validate?: (values: Record<string, string | boolean>) => string | null;
}

export interface DialogResult {
  button: string; // "confirm", "cancel" or an extra id
  values: Record<string, string | boolean>;
}

class DialogState {
  // Raw: replaced whole, and `withdraw` compares it by identity.
  spec = $state.raw<DialogSpec | null>(null);
  private resolve: ((r: DialogResult) => void) | null = null;
  /** Asked while another dialog is open (a passphrase for a fetch in the
   *  background, while you type a branch name): shown once that one closes. */
  private waiting: { spec: DialogSpec; resolve: (r: DialogResult) => void }[] = [];

  show(spec: DialogSpec): Promise<DialogResult> {
    return new Promise((resolve) => {
      this.waiting.push({ spec, resolve });
      if (!this.resolve) this.next();
    });
  }
  private next() {
    const n = this.waiting.shift();
    this.resolve = n?.resolve ?? null;
    this.spec = n?.spec ?? null;
  }
  finish(r: DialogResult) {
    const done = this.resolve;
    this.next();
    done?.(r);
  }
  /** Take a dialog back: nobody is waiting for its answer any more. */
  withdraw(spec: DialogSpec) {
    if (this.spec === spec) return this.finish({ button: "cancel", values: {} });
    const i = this.waiting.findIndex((w) => w.spec === spec);
    if (i >= 0) this.waiting.splice(i, 1)[0].resolve({ button: "cancel", values: {} });
  }

  async confirm(title: string, body: string, confirm: string, danger = false): Promise<boolean> {
    const r = await this.show({ title, body, confirm, danger });
    return r.button === "confirm";
  }

  async prompt(title: string, label: string, opts: { value?: string; confirm: string; placeholder?: string; body?: string; validate?: (v: string) => string | null }): Promise<string | null> {
    const r = await this.show({
      title,
      body: opts.body,
      confirm: opts.confirm,
      fields: [{ key: "v", label, value: opts.value ?? "", placeholder: opts.placeholder }],
      validate: opts.validate ? (v) => opts.validate!(String(v.v ?? "")) : undefined,
    });
    return r.button === "confirm" ? String(r.values.v ?? "").trim() : null;
  }
}
export const dialog = new DialogState();

export interface Toast {
  id: number;
  kind: "info" | "success" | "error";
  text: string;
  action?: { label: string; run: () => void };
  key?: string;
}

const MAX_TOASTS = 4;

class ToastState {
  list = $state<Toast[]>([]);
  private n = 0;
  private timers = new Map<number, { handle: ReturnType<typeof setTimeout>; life: number }>();
  /** `key`: a message that replaces the last one with the same key (the zoom
   *  level, as it changes), rather than stacking. */
  push(kind: Toast["kind"], text: string, action?: Toast["action"], ms?: number, key?: string) {
    const life = ms ?? (kind === "error" ? 9000 : action ? 7000 : 3500);
    // The same message again (a retried action, a repeated error) refreshes
    // the one on screen instead of stacking a copy.
    const same = this.list.find((t) => (key ? t.key === key : t.kind === kind && t.text === text));
    if (same) {
      this.list = [...this.list.filter((t) => t !== same), { ...same, kind, text, action }];
      this.start(same.id, life);
      return;
    }
    const id = ++this.n;
    const list = [...this.list, { id, kind, text, action, key }];
    // Keep a handful: the oldest go first, errors last.
    while (list.length > MAX_TOASTS) {
      const i = list.findIndex((t) => t.kind !== "error");
      const [gone] = list.splice(i >= 0 ? i : 0, 1);
      this.stop(gone.id);
    }
    this.list = list;
    this.start(id, life);
  }
  private start(id: number, life: number) {
    this.stop(id);
    this.timers.set(id, { handle: setTimeout(() => this.dismiss(id), life), life });
  }
  private stop(id: number) {
    const t = this.timers.get(id);
    if (t) clearTimeout(t.handle);
    this.timers.delete(id);
  }
  /** While the pointer is on a toast it stays, so a long message can be read. */
  hold(id: number) {
    const t = this.timers.get(id);
    if (t) clearTimeout(t.handle);
  }
  release(id: number) {
    const t = this.timers.get(id);
    if (t) this.start(id, Math.min(t.life, 3000));
  }
  dismiss(id: number) {
    this.stop(id);
    this.list = this.list.filter((t) => t.id !== id);
  }
  /** Dismiss the message with this key, if it's still up. */
  drop(key: string) {
    const t = this.list.find((t) => t.key === key);
    if (t) this.dismiss(t.id);
  }
}
export const toasts = new ToastState();
