// The search box over a diff or a file: one for each of those on screen,
// opened by Ctrl+F after a click in it, or by its own shortcut.

import { findIn, hitFrom, MOST, type Hit } from "./find.ts";
import { markRanges, type Range } from "./worddiff.ts";

/** What a diff or file viewer does for the search in it. */
interface Viewer {
  count: () => number;
  each: (see: (line: string, i: number) => boolean) => void;
  /** The first line in view. */
  top: () => number;
  /** Bring a line (and the match in it) into view. */
  show: (line: number) => void;
}

// What was searched for last, to go on with in another file.
const last = { text: "", matchCase: false };

export class Finder {
  open = $state(false);
  /** Asked for again while open: the box takes the keyboard. */
  asked = $state(0);
  typed = $state("");
  text = $state("");
  matchCase = $state(false);
  /** Which one is current (-1: none yet, in a file just opened). */
  at = $state(-1);
  private timer = 0;
  private v: Viewer;

  constructor(v: Viewer) {
    this.v = v;
  }

  readonly hits: Hit[] = $derived.by(() => (this.open && this.text ? findIn(this.v.each, this.text, this.matchCase) : []));
  private lines = $derived.by(() => {
    const m = new Map<number, Range[]>();
    for (const h of this.hits) {
      const l = m.get(h.line);
      if (l) l.push(h.range);
      else m.set(h.line, [h.range]);
    }
    return m;
  });
  readonly current: Hit | null = $derived(this.hits[this.at] ?? null);
  /** "3 of 12", "12 found", "Not found". */
  readonly said = $derived.by(() => {
    const n = this.hits.length;
    if (!this.text) return "";
    if (!n) return "Not found";
    const all = `${n.toLocaleString()}${n === MOST ? "+" : ""}`;
    return this.current ? `${(this.at + 1).toLocaleString()} of ${all}` : `${all} found`;
  });

  /** A line's HTML (null: it's plain text) with the matches in it marked. */
  mark(html: string | null, text: string, line: number): string | null {
    const found = this.lines.get(line);
    if (!found) return html;
    html = markRanges(html, text, found, "find");
    return this.current?.line === line ? markRanges(html, text, [this.current.range], "find now") : html;
  }

  start(selection = "") {
    const pick = selection && !selection.includes("\n") && selection.length <= 200 ? selection : "";
    if (!this.open) {
      this.matchCase = last.matchCase;
      this.typed = this.text = last.text;
      this.at = -1;
    }
    if (pick && pick !== this.text) {
      this.typed = this.text = last.text = pick;
      this.at = -1;
    }
    this.open = true;
    this.asked++;
    if (this.text && !this.current) this.seek();
  }

  type(text: string) {
    this.typed = text;
    clearTimeout(this.timer);
    const go = () => {
      const from = this.current?.line;
      this.text = last.text = text;
      this.seek(from);
    };
    // Millions of lines take a moment: wait for a pause in typing.
    if (this.v.count() > 50_000) this.timer = window.setTimeout(go, 180);
    else go();
  }

  toggleCase() {
    const from = this.current?.line;
    this.matchCase = last.matchCase = !this.matchCase;
    this.seek(from);
  }

  /** Go to the next one from where you're reading (or the one you were at). */
  private seek(from = this.v.top()) {
    this.at = hitFrom(this.hits, from);
    this.reveal();
  }

  step(by: 1 | -1) {
    const n = this.hits.length;
    if (!n) return;
    if (this.current) this.at = (this.at + by + n) % n;
    else {
      const next = hitFrom(this.hits, this.v.top());
      this.at = by > 0 ? next : (next - 1 + n) % n;
    }
    this.reveal();
  }

  /** Another file is shown: its matches are marked, and it stays at its top. */
  moved() {
    this.at = -1;
  }

  close() {
    clearTimeout(this.timer);
    this.open = false;
    this.at = -1;
  }

  private reveal() {
    if (this.current) this.v.show(this.current.line);
  }
}

// ------------------------------------------------- which one a shortcut means

const shown: { node: HTMLElement; finder: Finder }[] = [];
let clicked: Finder | null = null;

/** On a viewer's element: its search is the one shortcuts mean after a click in it. */
export function searchable(node: HTMLElement, finder: Finder) {
  const entry = { node, finder };
  shown.push(entry);
  const down = (e: PointerEvent) => {
    if (node.contains(e.target as Node)) clicked = finder;
    else if (clicked === finder) clicked = null;
  };
  window.addEventListener("pointerdown", down, true);
  return {
    destroy() {
      window.removeEventListener("pointerdown", down, true);
      shown.splice(shown.indexOf(entry), 1);
      if (clicked === finder) clicked = null;
    },
  };
}

/** The newest one that's on screen (a view can be there, hidden). */
const visible = (ok = (_: Finder) => true) => [...shown].reverse().find((e) => ok(e.finder) && e.node.getClientRects().length > 0);

function start(e: { node: HTMLElement; finder: Finder }) {
  const s = getSelection();
  e.finder.start(s && s.anchorNode && e.node.contains(s.anchorNode) ? s.toString() : "");
  return true;
}

export const finding = {
  /** Ctrl+F: in the diff or file you clicked in last. False when it wasn't one. */
  here(): boolean {
    const e = shown.find((e) => e.node.contains(document.activeElement)) ?? shown.find((e) => e.finder === clicked);
    return !!e && start(e);
  },
  /** In the diff or file on screen, wherever you are. */
  any(): boolean {
    const e = shown.find((e) => e.finder === clicked) ?? visible();
    return !!e && start(e);
  },
  step(by: 1 | -1) {
    const e = shown.find((e) => e.finder === clicked && e.finder.open) ?? visible((f) => f.open);
    e?.finder.step(by);
  },
};
