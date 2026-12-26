import assert from "node:assert/strict";
import { test } from "node:test";
import { hostOf, requestNumber, requestRef } from "../src/lib/hosting.ts";

test("requests by number or address", () => {
  for (const t of ["12", "#12", " !12 ", "https://github.com/o/r/pull/12", "https://github.com/o/r/pull/12/files", "https://gitlab.com/g/p/-/merge_requests/12?x=1", "https://codeberg.org/o/r/pulls/12"]) {
    assert.equal(requestNumber(t), 12, t);
  }
  for (const t of ["", "abc", "12a", "https://github.com/o/r/issues/12"]) assert.equal(requestNumber(t), null, t);
});

test("where servers keep requests", () => {
  const at = (url: string) => requestRef(hostOf(url)!, 7);
  assert.deepEqual(at("git@github.com:o/r.git"), { ref: "refs/pull/7/head", branch: "pr/7" });
  assert.deepEqual(at("https://gitlab.com/g/p.git"), { ref: "refs/merge-requests/7/head", branch: "mr/7" });
  assert.equal(at("https://bitbucket.org/o/r"), null);
});
