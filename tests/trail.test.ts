import assert from "node:assert/strict";
import { test } from "node:test";
import { visit, type Spot, type Trail } from "../src/lib/trail.ts";

const at = (commit: string | null, scope = "all"): Spot => ({ view: "history", scope, commit });
const start = (): Trail => ({ spots: [], at: -1 });
const commits = (t: Trail) => t.spots.map((s) => s.commit ?? s.view);

test("each place is remembered, passing through isn't", () => {
  const t = start();
  visit(t, { view: "changes" }, false);
  visit(t, at(null), false);
  visit(t, at("a"), false); // the list picks its first row
  visit(t, at("b"), false); // a click
  visit(t, at("c"), true); // arrow keys
  visit(t, at("d"), true);
  assert.deepEqual(commits(t), ["changes", "a", "d"]);
  assert.equal(visit(t, at("d"), false), false);
  assert.equal(t.at, 2);
});

test("another branch or view is a new place, however quick", () => {
  const t = start();
  visit(t, at("a"), false);
  visit(t, at("a", "main"), true);
  visit(t, { view: "stashes", stash: "s" }, true);
  assert.equal(t.spots.length, 3);
});

test("going somewhere new drops what was ahead", () => {
  const t = start();
  for (const c of ["a", "b", "c"]) visit(t, at(c), false);
  t.at = 0;
  visit(t, at("x"), false);
  assert.deepEqual(commits(t), ["a", "x"]);
});

test("a trail doesn't grow forever", () => {
  const t = start();
  for (let i = 0; i < 250; i++) visit(t, at(String(i)), false);
  assert.equal(t.spots.length, 100);
  assert.equal(t.at, 99);
  assert.equal(t.spots[99].commit, "249");
});

test("a file's history and its blame are one place", () => {
  const t: Trail = { spots: [], at: -1 };
  visit(t, { view: "history", commit: "a" }, false);
  visit(t, { view: "history", commit: "a", file: "x" }, false);
  visit(t, { view: "history", commit: "a", file: "x", blame: true }, false);
  assert.equal(t.spots.length, 2);
  assert.equal(t.spots[1].blame, true);
});
