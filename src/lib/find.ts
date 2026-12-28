// Finding text in the lines of a diff or a file.

import type { Range } from "./worddiff.ts";

export interface Hit { line: number; range: Range }

/** Past this many, going through them one by one is no use to anyone. */
export const MOST = 20_000;

/** Every place `text` is in the lines `each` goes through. */
export function findIn(each: (see: (line: string, i: number) => boolean) => void, text: string, matchCase: boolean): Hit[] {
  const hits: Hit[] = [];
  if (!text) return hits;
  const what = new RegExp(text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), matchCase ? "g" : "gi");
  each((line, i) => {
    what.lastIndex = 0;
    for (let m = what.exec(line); m; m = what.exec(line)) {
      hits.push({ line: i, range: [m.index, m.index + m[0].length] });
      if (hits.length === MOST) return false;
    }
    return true;
  });
  return hits;
}

/** The first hit from `line` on, going round to the first one. */
export function hitFrom(hits: Hit[], line: number): number {
  if (!hits.length) return -1;
  let lo = 0, hi = hits.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (hits[mid].line < line) lo = mid + 1;
    else hi = mid;
  }
  return lo === hits.length ? 0 : lo;
}
