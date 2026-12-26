// The history keeps its place: see src/lib/place.ts. Run with `npm test`.
import assert from "node:assert/strict";
import { test } from "node:test";
import { placeAt, placeFrom, successor, topFor } from "../src/lib/place.ts";

const H = 24;
const VIEW = 240;
/** Commits numbered from `from` down to `to`, newest first; `gen` tells rewritten copies apart. */
const commits = (from: number, to: number, gen = "a") => {
  const out = [];
  for (let n = from; n >= to; n--) out.push({ oid: `${gen}${n}`, time: 1000 + n, email: "me@example.org" });
  return out;
};
const topOf = (rows: { oid: string }[], y: number) => rows[Math.floor(y / H + 0.02)]?.oid;

test("new commits on top leave the commits on screen where they were", () => {
  const before = commits(100, 1);
  const place = placeAt(before, H, 30 * H + 7, VIEW);
  const after = commits(103, 1);
  const y = topFor(after, H, place);
  assert.equal(topOf(after, y), "a70");
  assert.equal(y, 33 * H + 7);
});

test("at the very top the list stays at the top, so new commits show", () => {
  const place = placeAt(commits(100, 1), H, 5, VIEW);
  assert.equal(place, null);
  assert.equal(topFor(commits(101, 1), H, place), 0);
});

test("placing the list again and again doesn't creep", () => {
  const rows = commits(300, 1);
  let y = 100 * H + 11;
  for (let i = 0; i < 50; i++) {
    // The browser rounds to device pixels (here, at 110% zoom).
    y = Math.round(y * 1.1) / 1.1;
    y = topFor(rows, H, placeAt(rows, H, y, VIEW));
  }
  assert.ok(Math.abs(y - (100 * H + 11)) < 1, `ended at ${y}`);
  // Exactly on a row's edge, give or take the rounding, it's that row.
  assert.equal(placeAt(rows, H, 100 * H - 0.4, VIEW)?.oids[0], rows[100].oid);
});

test("when the top commit goes, the next one on screen holds the place", () => {
  const before = commits(100, 1);
  const place = placeAt(before, H, 30 * H, VIEW);
  // a70 (at the top) and a69 are dropped.
  const after = before.filter((r) => r.oid !== "a70" && r.oid !== "a69");
  const y = topFor(after, H, place);
  // a68 was two rows down and still is.
  assert.equal(after[y / H + 2].oid, "a68");
});

test("a rebase that rewrites everything on screen keeps the same commits there", () => {
  const before = commits(100, 1);
  const place = placeAt(before, H, 30 * H + 3, VIEW);
  // Everything down to 20 rewritten, and two commits above squashed into one.
  const after = [...commits(100, 90, "b"), ...commits(88, 20, "b"), ...commits(19, 1)];
  const y = topFor(after, H, place);
  assert.equal(topOf(after, y), "b70");
  assert.equal(y, 29 * H + 3);
});

test("with nothing left of what was on screen, the row number is kept", () => {
  const place = placeAt(commits(100, 1), H, 30 * H, VIEW);
  const other = commits(500, 401, "z");
  assert.equal(topFor(other, H, place), 30 * H);
  // …within the list.
  assert.equal(topFor(commits(410, 401, "z"), H, place), 9 * H);
});

test("a change of row height (text size) keeps the commit and how far into it", () => {
  const rows = commits(100, 1);
  const place = placeAt(rows, H, 30 * H + 12, VIEW);
  assert.equal(topFor(rows, 30, place), 30 * 30 + 15);
});

test("a selected commit follows its rewritten copy, or the row it was in", () => {
  const before = commits(10, 1);
  const after = [...commits(10, 5, "b"), ...commits(4, 1)];
  assert.equal(successor(before, after, "a7")?.oid, "b7");
  // Removed altogether: whatever took its row.
  const without = before.filter((r) => r.oid !== "a7");
  assert.equal(successor(before, without, "a7")?.oid, "a6");
  assert.equal(successor(before, after, "unknown"), null);
});

test("a place saved by an older version still finds its commit", () => {
  const rows = commits(100, 1);
  const y = topFor(rows, H, placeFrom({ oid: "a70", offset: 12 }));
  assert.equal(topOf(rows, y), "a70");
  assert.equal(placeFrom(null), null);
});
