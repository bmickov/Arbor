import assert from "node:assert/strict";
import { test } from "node:test";
import { score } from "../src/lib/match.ts";

const best = (texts: string[], q: string) =>
  texts.map((t) => ({ t, s: score(t.toLowerCase(), q) })).filter((x) => x.s >= 0).sort((a, b) => b.s - a.s).map((x) => x.t);

test("what's typed comes first, at the start of a word before the middle of one", () => {
  assert.deepEqual(best(["catalogin", "fix/login", "login"], "login"), ["login", "fix/login", "catalogin"]);
});

test("words in any order, first letters, and letters close together", () => {
  const commands = ["New branch…", "Delete a branch…", "Rename this branch…", "Stash changes…", "Create a pull request…"];
  assert.deepEqual(best(commands, "branch delete"), ["Delete a branch…"]);
  assert.deepEqual(best(commands, "nb"), ["New branch…"]);
  assert.deepEqual(best(commands, "cpr"), ["Create a pull request…"]);
  assert.deepEqual(best(["feature/radar", "main"], "frad"), ["feature/radar"]);
});

test("letters scattered across a long path match nothing", () => {
  assert.equal(score("/home/maya/code/a-very-long-repository-name", "merge"), -1);
  assert.equal(score("feature/radar", "frz"), -1);
});

test("in sentences, only words count", () => {
  assert.equal(score("fix the login form", "ftl", true), -1);
  assert.ok(score("fix the login form", "form login", true) > 0);
});
