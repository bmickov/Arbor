// Pieces of a path as git writes it (forward slashes).

export function basename(p: string): string {
  const i = p.lastIndexOf("/");
  return i < 0 ? p : p.slice(i + 1);
}
export function dirname(p: string): string {
  const i = p.lastIndexOf("/");
  return i < 0 ? "" : p.slice(0, i + 1);
}

/**
 * A folder someone typed, as a full path: "~/code" is in the home folder,
 * and "../other" starts from `base`. Null when it's relative to nothing.
 */
export function fullPath(text: string, home: string, base?: string): string | null {
  let p = text.trim();
  if (home && /^~(?=[\\/]|$)/.test(p)) p = home + p.slice(1);
  if (/^(?:[\\/]|[A-Za-z]:[\\/])/.test(p)) return p;
  if (!base) return null;
  const at = base.replace(/[\\/]+$/, "").split(/[\\/]/);
  for (const part of p.split(/[\\/]+/)) {
    if (part === "..") at.length > 1 && at.pop();
    else if (part && part !== ".") at.push(part);
  }
  return at.join("/");
}

// Kept: making one for each comparison makes sorting twenty times slower.
const NAMES = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
/** Names in the order people expect: "file2" before "file10", whatever their case. */
export const byName = (a: string, b: string) => NAMES.compare(a, b);

/** How many files these lists hold. One that's partly staged is in two of them, and is still one file. */
export function countFiles(...lists: ({ path: string }[] | undefined)[]): number {
  const filled = lists.filter((l) => l?.length);
  if (filled.length < 2) return filled[0]?.length ?? 0;
  return new Set(filled.flatMap((l) => l!.map((f) => f.path))).size;
}
