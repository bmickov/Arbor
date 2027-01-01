import { test } from "node:test";
import assert from "node:assert/strict";
import { THEMES } from "../src/lib/themes.ts";

type Rgb = [number, number, number];

/** A token's colour as it looks over `under`. */
function over(c: string, under: Rgb = [255, 255, 255]): Rgb {
  if (c.startsWith("#")) return [1, 3, 5].map((i) => parseInt(c.slice(i, i + 2), 16)) as Rgb;
  const [r, g, b, a] = c.match(/[\d.]+/g)!.map(Number);
  return [r, g, b].map((v, i) => v * a + under[i] * (1 - a)) as Rgb;
}

/** WCAG's contrast ratio. */
function contrast(a: Rgb, b: Rgb): number {
  const light = (c: Rgb) => {
    const [r, g, b] = c.map((v) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const [x, y] = [light(a), light(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

test("every theme sets every colour", () => {
  const all = Object.keys(THEMES[0].tokens).sort();
  for (const t of THEMES) assert.deepEqual(Object.keys(t.tokens).sort(), all, t.name);
  assert.equal(new Set(THEMES.map((t) => t.id)).size, THEMES.length);
});

test("text can be read in every theme", () => {
  const worst: [string, number][] = [];
  for (const t of THEMES) {
    const k = t.tokens;
    const surface = over(k.surface);
    const grounds = { surface, bg: over(k.bg), "surface-2": over(k["surface-2"]), sel: over(k.sel, surface) };
    const check = (ink: string, ground: Rgb, name: string, least: number) => {
      const c = contrast(over(k[ink], ground), ground);
      if (c < least) worst.push([`${t.name}: ${ink} on ${name}`, +c.toFixed(2)]);
    };
    for (const [name, ground] of Object.entries(grounds)) {
      check("ink", ground, name, 7);
      check("ink-2", ground, name, 4.5);
      check("ink-3", ground, name, 2.5);
    }
    for (const ink of ["accent", "danger", "warn"]) check(ink, surface, "surface", 4.2);
    check("accent-ink", over(k.accent), "accent", 3.4);
    for (const s of ["add", "del"]) {
      const line = over(k[`${s}-bg`], surface);
      check(`${s}-ink`, line, `${s}-bg`, 4.4);
      check("ink", over(k[`${s}-bg-strong`], line), `${s}-bg-strong`, 4.5);
      for (const ink of Object.keys(k).filter((n) => n.startsWith("syn-"))) check(ink, line, `${s}-bg`, ink === "syn-comment" ? 2.6 : 3.5);
    }
    for (let i = 0; i < 8; i++) check(`lane-${i}`, surface, "surface", 2);
  }
  assert.deepEqual(worst, []);
});
