// Keyboard for lists of rows: files of a commit, stashes, the reflog.

/**
 * Arrow keys in a list: up and down, Page Up and Down, Home and End go to
 * another row and choose it, as clicking it does (`choose: false`: only go
 * there; Enter does the rest). `rows` is the rows' selector. Use it on the
 * element around them.
 */
export function arrows(node: HTMLElement, opts: string | { rows: string; choose?: boolean }) {
  const { rows: selector, choose = true } = typeof opts === "string" ? { rows: opts } : opts;
  const onkeydown = (e: KeyboardEvent) => {
    if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
    const at = (e.target as HTMLElement).closest<HTMLElement>(selector);
    if (!at) return;
    const list = [...node.querySelectorAll<HTMLElement>(selector)];
    const i = list.indexOf(at);
    const page = Math.max(1, Math.floor((scroller(node)?.clientHeight ?? 400) / Math.max(1, at.offsetHeight)) - 1);
    const to: Record<string, number> = { ArrowDown: i + 1, ArrowUp: i - 1, PageDown: i + page, PageUp: i - page, Home: 0, End: list.length - 1 };
    if (!(e.key in to)) return;
    e.preventDefault();
    const next = list[Math.max(0, Math.min(list.length - 1, to[e.key]))];
    if (!next || next === at) return;
    next.focus({ preventScroll: true });
    next.scrollIntoView({ block: "nearest" });
    if (choose) next.click();
  };
  node.addEventListener("keydown", onkeydown);
  return {
    destroy: () => node.removeEventListener("keydown", onkeydown),
  };
}

/** The element that scrolls `el` (itself, or the nearest one around it). */
function scroller(el: HTMLElement | null): HTMLElement | null {
  for (let n = el; n; n = n.parentElement) {
    if (n.scrollHeight > n.clientHeight && /auto|scroll/.test(getComputedStyle(n).overflowY)) return n;
  }
  return null;
}

/**
 * Which file to go on with when the chosen one has left its list (it was
 * staged, say): the next one below it, or above if it was the last.
 * `before`: the list as it was; `still`: whether a file is still in it.
 */
export function neighbour(before: string[], gone: string, still: (path: string) => boolean): string | null {
  const i = before.indexOf(gone);
  if (i < 0) return null;
  return before.slice(i + 1).find(still) ?? before.slice(0, i).reverse().find(still) ?? null;
}

/** The rows from one to another, both included, whichever comes first. */
export function range(order: string[], from: string, to: string): string[] {
  const a = order.indexOf(from), b = order.indexOf(to);
  if (a < 0 || b < 0) return [to];
  return order.slice(Math.min(a, b), Math.max(a, b) + 1);
}

/** A filter typed above a list of files: every word has to be in the path. */
export function pathFilter(text: string): ((path: string) => boolean) | null {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return null;
  return (path) => {
    const p = path.toLowerCase();
    return words.every((w) => p.includes(w));
  };
}
