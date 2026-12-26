// The places visited in a repository, for Back and Forward (nav.svelte.ts).

/** Somewhere you've been: only what matters to that view is kept. */
export interface Spot {
  view: string;
  /** History: which branch (or all of them), and the commit. */
  scope?: string;
  commit?: string | null;
  stash?: string | null;
  compare?: { base: string; target: string };
  browse?: { rev: string; label: string };
  /** The file whose history covers the view. */
  file?: string | null;
  /** …on its Blame side. */
  blame?: boolean;
}
export interface Trail {
  spots: Spot[];
  at: number;
}

const key = (s: Spot) => JSON.stringify(s);
/** The list a spot is in, without the row chosen there. */
const list = (s: Spot) => JSON.stringify({ ...s, commit: undefined, stash: undefined });
const row = (s: Spot) => s.commit ?? s.stash ?? null;
const MOST = 100;

/**
 * Add a spot to a trail. `step`: it replaces the last one when it's only
 * another row of the same list (arrow keys passing through commits, or a
 * selection Arbor moved by itself).
 */
export function visit(t: Trail, s: Spot, step: boolean): boolean {
  const cur = t.spots[t.at];
  if (cur && key(cur) === key(s)) return false;
  // Its history or its blame: the same place, found again as it was left.
  if (cur && key({ ...cur, blame: undefined }) === key({ ...s, blame: undefined })) {
    t.spots[t.at] = s;
    return false;
  }
  if (cur && list(cur) === list(s) && (step || row(cur) === null)) {
    t.spots[t.at] = s;
    return true;
  }
  t.spots.splice(t.at + 1, Infinity, s);
  if (t.spots.length > MOST) t.spots.shift();
  t.at = t.spots.length - 1;
  return true;
}
