// Branch names with slashes, shown as folders in the sidebar, as Tower does:
// "feature/login" and "feature/signup" go under a "feature" folder. A prefix
// only one branch has stays in its name (a folder of one is just noise).

export type TreeRow<T> =
  | { kind: "folder"; key: string; label: string; depth: number; count: number; open: boolean; items: T[] }
  | { kind: "leaf"; key: string; label: string; depth: number; item: T };

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

/**
 * Rows for `items`, folders first and then branches, each level sorted
 * naturally. `key` prefixes the folder keys (one namespace per list), and
 * `isOpen` says whether a folder is expanded.
 */
export function branchTree<T>(items: T[], name: (t: T) => string, key: string, isOpen: (folderKey: string) => boolean): TreeRow<T>[] {
  const out: TreeRow<T>[] = [];
  const level = (list: T[], prefix: string, depth: number) => {
    const folders = new Map<string, T[]>();
    const leaves: T[] = [];
    for (const t of list) {
      const rest = name(t).slice(prefix.length);
      const i = rest.indexOf("/");
      if (i <= 0 || i === rest.length - 1) leaves.push(t);
      else folders.set(rest.slice(0, i), [...(folders.get(rest.slice(0, i)) ?? []), t]);
    }
    // Folders of one go back among the branches, with the rest of their name.
    for (const [f, ts] of folders) if (ts.length < 2) (leaves.push(...ts), folders.delete(f));
    for (const f of [...folders.keys()].sort(collator.compare)) {
      const ts = folders.get(f)!;
      const k = `${key}${prefix}${f}/`;
      const open = isOpen(k);
      out.push({ kind: "folder", key: k, label: f, depth, count: ts.length, open, items: ts });
      if (open) level(ts, `${prefix}${f}/`, depth + 1);
    }
    leaves.sort((a, b) => collator.compare(name(a), name(b)));
    for (const t of leaves) out.push({ kind: "leaf", key: name(t), label: name(t).slice(prefix.length), depth, item: t });
  };
  level(items, "", 0);
  return out;
}
