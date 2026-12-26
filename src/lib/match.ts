// How well a name or a label answers what's typed in a search box (Quick
// actions, the branch switcher). Both in lower case.

/** Characters a new word starts after. */
const BREAKS = " /-_.:(";

/**
 * Higher is better; -1 is no match. Best is the text as typed ("login"), then
 * its words in any order ("delete branch" for "Delete a branch…"), then the
 * first letters of its words ("nb" for "New branch…"), then letters in order
 * and close together ("frad" for "feature/radar"). In whole sentences the
 * last two find nearly anything: `words` leaves them out.
 */
export function score(text: string, query: string, words = false): number {
  if (!query) return 0;
  const length = (text.length - query.length) * 0.05;
  const at = text.indexOf(query);
  if (at >= 0) return 1000 - at * 2 - length + (at === 0 || BREAKS.includes(text[at - 1]) ? 80 : 0);

  const parts = query.split(/\s+/).filter(Boolean);
  if (parts.length > 1 && parts.every((w) => text.includes(w))) return 800 - text.indexOf(parts[0]) - length;
  if (words) return -1;

  const letters = parts.join("");
  let found = 0;
  for (let i = 0; i < text.length && found < letters.length; i++) {
    if (text[i] === letters[found] && (i === 0 || BREAKS.includes(text[i - 1]))) found++;
  }
  if (found === letters.length && found > 1) return 700 - length;

  let pos = 0, gaps = 0, first = -1;
  for (const ch of letters) {
    const next = text.indexOf(ch, pos);
    if (next < 0) return -1;
    if (first < 0) first = next;
    else gaps += next - pos;
    pos = next + 1;
  }
  return gaps > letters.length * 2 + 2 ? -1 : 500 - gaps - first;
}
