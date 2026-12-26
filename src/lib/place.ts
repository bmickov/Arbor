// Where a list of commits is scrolled, kept as the commits on screen rather
// than as a number of pixels.
//
// The list is rebuilt after every change (a commit, a fetch, a rebase, a
// switch of branches or tabs), and a pixel offset means something else in
// each new list. The commits on screen don't: whatever was added above them,
// the list goes back to showing them where they were.

/** The part of a commit row a place needs. */
export interface PlaceRow {
  oid: string;
  /** Author's time and address: they survive a rebase, an amend or a new message. */
  time: number;
  email: string;
}

export interface Place {
  /** The commits on screen, from the top one down. */
  oids: string[];
  /** The same commits as they'd be recognised after being rewritten. */
  keys: string[];
  /** How much of the top row is scrolled out of view: 0 to 1. */
  into: number;
  /** The top row's number, for when none of the commits is left. */
  row: number;
}

const keyOf = (r: PlaceRow) => `${r.time} ${r.email}`;

/**
 * The place of a list scrolled to `top`. Null at the very top: a list there
 * stays there, so commits that come in show up.
 */
export function placeAt(rows: readonly PlaceRow[], rowH: number, top: number, viewH: number): Place | null {
  if (!rows.length || top < rowH / 2) return null;
  // A hair under a whole row is that row: positions come back from the
  // browser rounded to device pixels.
  const row = Math.min(rows.length - 1, Math.floor(top / rowH + 0.02));
  const seen = rows.slice(row, row + Math.max(1, Math.ceil(viewH / rowH)));
  return { oids: seen.map((r) => r.oid), keys: seen.map(keyOf), into: Math.max(0, top / rowH - row), row };
}

/** Where to scroll `rows` so that it shows what `place` was showing. */
export function topFor(rows: readonly PlaceRow[], rowH: number, place: Place | null): number {
  if (!place || !rows.length) return 0;
  const at = find(rows, place.oids, (r) => r.oid) ?? find(rows, place.keys, keyOf) ?? { i: Math.min(place.row, rows.length - 1), k: 0 };
  return Math.max(0, Math.round((at.i - at.k + place.into) * rowH * 100) / 100);
}

/** The first of `wanted` that's in the list: its row `i`, and which one it is, `k`. */
function find(rows: readonly PlaceRow[], wanted: readonly string[], id: (r: PlaceRow) => string): { i: number; k: number } | null {
  if (!wanted.length) return null;
  const order = new Map<string, number>();
  wanted.forEach((w, k) => order.has(w) || order.set(w, k));
  let best: { i: number; k: number } | null = null;
  for (let i = 0; i < rows.length; i++) {
    const k = order.get(id(rows[i]));
    if (k === undefined || (best && k >= best.k)) continue;
    best = { i, k };
    if (k === 0) break;
  }
  return best;
}

/**
 * What a commit that left the list turned into: the same commit rewritten
 * (a rebase, a new message, an amend), or else whatever is in its row now.
 */
export function successor<T extends PlaceRow>(before: readonly T[], after: readonly T[], oid: string): T | null {
  const was = before.findIndex((r) => r.oid === oid);
  if (was < 0 || !after.length) return null;
  const old = new Set(before.map((r) => r.oid));
  const key = keyOf(before[was]);
  return after.find((r) => keyOf(r) === key && !old.has(r.oid)) ?? after[Math.min(was, after.length - 1)];
}

/** A place saved by an older version: one commit and how many pixels into it. */
export function placeFrom(anchor: { oid: string; offset: number } | null | undefined): Place | null {
  return anchor?.oid ? { oids: [anchor.oid], keys: [], into: Math.min(0.99, Math.max(0, anchor.offset / 24)), row: 0 } : null;
}
