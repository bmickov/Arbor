import assert from "node:assert/strict";
import { test } from "node:test";
import { suggest } from "../src/lib/complete.ts";

const files = ["README.md", "src/lib/state.svelte.ts", "src/components/State.svelte", "a/index.ts", "b/index.ts"];
const inserts = (before: string) => suggest(before, files)?.items.map((i) => i.insert) ?? null;

test("a gitmoji after a colon", () => {
  assert.equal(inserts(":bug")![0], "🐛 ");
  assert.equal(suggest(":", files)!.items.length, 7);
  // By what it's for, too.
  assert.ok(inserts(":typo")!.includes("✏️ "));
  assert.deepEqual([suggest("Fix it :zap", files)!.length, suggest("Fix it :zap", files)!.ready], [4, true]);
});

test("a colon that is only a colon", () => {
  for (const s of ["fix:", "fix: ", "at 10:30", "https://x", "Nice :D", "well :", ":bug:", ":nosuchthing"]) assert.equal(suggest(s, files), null, s);
});

test("names of changed files", () => {
  assert.deepEqual(inserts("Update READ"), ["README.md"]);
  assert.deepEqual(inserts("Tidy stat"), ["state.svelte.ts", "State.svelte"]);
  assert.equal(suggest("Update READ", files)!.ready, false);
  // Two of the same name: their paths.
  assert.deepEqual(inserts("Split index"), ["a/index.ts", "b/index.ts"]);
  assert.deepEqual(inserts("In src/lib/"), ["src/lib/state.svelte.ts"]);
  // Nothing left to complete, or too short to say.
  assert.equal(inserts("Update README.md"), null);
  assert.equal(inserts("Up"), null);
});
