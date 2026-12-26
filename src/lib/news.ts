// What a fetch brought in, put into words the way Tower does: new commits
// on any remote branch, and new branches, whichever branch is checked out.
import type { BranchNews } from "./api";

/** Counting stops at this many (the backend's NEWS_CAP). */
const CAP = 1000;

const count = (n: number, word: string) => `${n >= CAP ? `${CAP}+` : n} ${word}${n === 1 ? "" : "s"}`;

/** One line, or null when the fetch found nothing new. */
export function newsText(news: BranchNews[]): string | null {
  if (!news.length) return null;
  if (news.length === 1) {
    const b = news[0];
    if (b.created) return b.commits ? `New branch ${b.name}, with ${count(b.commits, "commit")}` : `New branch ${b.name}`;
    if (!b.commits) return `${b.name} was force-pushed`;
    return `${count(b.commits, "new commit")} on ${b.name}${b.forced ? " (force-pushed)" : ""}`;
  }
  const moved = news.filter((b) => !b.created);
  const created = news.filter((b) => b.created);
  const total = moved.reduce((n, b) => n + b.commits, 0);
  const parts: string[] = [];
  if (moved.length) parts.push(`${count(total, "new commit")} on ${moved.length === 1 ? moved[0].name : `${moved.length} branches`}`);
  if (created.length) parts.push(created.length === 1 ? `new branch ${created[0].name}` : `${created.length} new branches`);
  const line = parts.join(" and ");
  return line[0].toUpperCase() + line.slice(1);
}

/** The branch names, most commits first, for a tooltip or a desktop notification body. */
export function newsDetail(news: BranchNews[], max = 4): string {
  const names = news.slice(0, max).map((b) => (b.created ? `${b.name} (new)` : `${b.name} +${b.commits >= CAP ? `${CAP}+` : b.commits}`));
  return names.join(", ") + (news.length > max ? `, and ${news.length - max} more` : "");
}
