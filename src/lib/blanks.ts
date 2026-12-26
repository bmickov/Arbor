// Characters you can't see in a line of code: spaces and tabs, when asked
// for, and always the ones that shouldn't be there (zero-width characters,
// and those that turn text around, which can make code read differently
// from what it does). They're drawn over the text, so copying a line still
// copies just the line.

import { escapeHtml } from "./worddiff.ts";

const NAMES: Record<string, string> = {
  "\u00ad": "SHY", "\u200b": "ZWSP", "\u200c": "ZWNJ", "\u200d": "ZWJ", "\u200e": "LRM", "\u200f": "RLM",
  "\u202a": "LRE", "\u202b": "RLE", "\u202c": "PDF", "\u202d": "LRO", "\u202e": "RLO", "\u2060": "WJ",
  "\u2066": "LRI", "\u2067": "RLI", "\u2068": "FSI", "\u2069": "PDI", "\ufeff": "BOM",
};
const ODD = /[\u00ad\u200b\u200c\u200e\u200f\u202a-\u202e\u2060\u2066-\u2069\ufeff]/;
const ODD_ALL = new RegExp(ODD, "g");

/**
 * Mark the invisible characters in a line. `html` is its highlighted HTML
 * (tags and escaped text), or null for plain text; null comes back when
 * there's nothing to mark and it was plain.
 */
export function showBlanks(html: string | null, text: string, blanks: boolean): string | null {
  const odd = ODD.test(text);
  if (!odd && !(blanks && /[ \t\u00a0]/.test(text))) return html;
  const mark = (s: string) => {
    if (odd) s = s.replace(ODD_ALL, (c) => `<span class="odd" data-c="${NAMES[c]}">${c}</span>`);
    if (blanks) {
      // Not the spaces inside the tags just added.
      s = s.replace(/<[^>]*>|\t| +|\u00a0/g, (m) =>
        m[0] === "<" ? m : m === "\t" ? '<span class="tab">\t</span>' : m === "\u00a0" ? '<span class="odd" data-c="NBSP">\u00a0</span>' : `<span class="sp">${m}</span>`);
    }
    return s;
  };
  return (html ?? escapeHtml(text)).replace(/<[^>]*>|[^<]+/g, (m) => (m[0] === "<" ? m : mark(m)));
}
