import assert from "node:assert/strict";
import { test } from "node:test";
import { neighbour, pathFilter, range } from "../src/lib/rows.ts";

test("staging a file goes on with the next one", () => {
  const before = ["a", "b", "c", "d"];
  const left = (...x: string[]) => (p: string) => x.includes(p);
  assert.equal(neighbour(before, "b", left("a", "c", "d")), "c");
  assert.equal(neighbour(before, "d", left("a", "b", "c")), "c");
  // Several at once: the first one left below, or above.
  assert.equal(neighbour(before, "b", left("a", "d")), "d");
  assert.equal(neighbour(before, "c", left("a")), "a");
  assert.equal(neighbour(before, "a", left()), null);
  assert.equal(neighbour(before, "x", left("a")), null);
});

test("ranges run either way", () => {
  const order = ["a", "b", "c", "d"];
  assert.deepEqual(range(order, "b", "d"), ["b", "c", "d"]);
  assert.deepEqual(range(order, "d", "b"), ["b", "c", "d"]);
  assert.deepEqual(range(order, "gone", "b"), ["b"]);
});

test("the file filter wants every word", () => {
  const m = pathFilter("comp Diff")!;
  assert.ok(m("src/components/DiffView.svelte"));
  assert.ok(!m("src/components/Icon.svelte"));
  assert.equal(pathFilter("  "), null);
});
