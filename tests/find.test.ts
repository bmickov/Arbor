import assert from "node:assert/strict";
import { test } from "node:test";
import { findIn, hitFrom, MOST } from "../src/lib/find.ts";
import { markRanges } from "../src/lib/worddiff.ts";

const LINES = ["let total = 0;", "// TOTAL (a.b)", "", "total += total;"];
const each = (lines: string[]) => (see: (l: string, i: number) => boolean) => void lines.every(see);

test("every match, in order", () => {
  const at = (text: string, matchCase = false) => findIn(each(LINES), text, matchCase).map((h) => [h.line, ...h.range]);
  assert.deepEqual(at("total"), [[0, 4, 9], [1, 3, 8], [3, 0, 5], [3, 9, 14]]);
  assert.deepEqual(at("TOTAL", true), [[1, 3, 8]]);
  assert.deepEqual(at("(a.b)"), [[1, 9, 14]]);
  assert.deepEqual(at("a+b"), []);
  assert.deepEqual(at(""), []);
});

test("a letter in every line of a huge file stops somewhere", () => {
  assert.equal(findIn(each(Array(MOST + 5).fill("x")), "x", false).length, MOST);
});

test("the next match from a line goes round", () => {
  const hits = findIn(each(LINES), "total", false);
  assert.equal(hitFrom(hits, 0), 0);
  assert.equal(hitFrom(hits, 2), 2);
  assert.equal(hitFrom(hits, 4), 0);
  assert.equal(hitFrom([], 0), -1);
});

test("marks go inside the colours that are there", () => {
  const html = '<span class="k">let</span> a &lt; b';
  assert.equal(markRanges(html, "let a < b", [[2, 7]], "find"), '<span class="k">le<mark class="find">t</mark></span><mark class="find"> a &lt;</mark> b');
});
