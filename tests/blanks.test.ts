import assert from "node:assert/strict";
import { test } from "node:test";
import { showBlanks } from "../src/lib/blanks.ts";

test("spaces and tabs are marked when asked for", () => {
  assert.equal(showBlanks(null, "a b", false), null);
  assert.equal(showBlanks(null, "\ta  <b", true), '<span class="tab">\t</span>a<span class="sp">  </span>&lt;b');
  // Inside highlighted code, only its text.
  assert.equal(showBlanks('<span class="hljs-keyword">let</span> x', "let x", true), '<span class="hljs-keyword">let</span><span class="sp"> </span>x');
  assert.equal(showBlanks("<i>x</i>", "x", true), "<i>x</i>");
});

test("characters that hide are always shown", () => {
  assert.equal(showBlanks(null, "a\u200bb", false), 'a<span class="odd" data-c="ZWSP">\u200b</span>b');
  assert.match(showBlanks(null, "if (x) \u202e", true)!, /<span class="sp"> <\/span><span class="odd" data-c="RLO">/);
  // An emoji's joiner belongs there.
  assert.equal(showBlanks(null, "👩‍💻", false), null);
});
