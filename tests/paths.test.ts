import assert from "node:assert/strict";
import { test } from "node:test";
import { byName, fullPath } from "../src/lib/paths.ts";

test("folders as people type them", () => {
  const at = (t: string, base?: string) => fullPath(t, "/home/me", base);
  assert.equal(at("~/code/app"), "/home/me/code/app");
  assert.equal(at("~"), "/home/me");
  assert.equal(at(" /srv/app "), "/srv/app");
  assert.equal(at("C:\\code\\app"), "C:\\code\\app");
  assert.equal(at("app"), null);
  assert.equal(at("~other/app"), null);
  assert.equal(at("../app-fix", "/home/me/code/app"), "/home/me/code/app-fix");
  assert.equal(at("./wt//a", "/home/me/code/app/"), "/home/me/code/app/wt/a");
});

test("names sort the way people read them", () => {
  assert.deepEqual(["file10", "b", "File2", "a", "file1"].sort(byName), ["a", "b", "file1", "File2", "file10"]);
});
