// What the commit message fields offer while you type: a gitmoji after ":",
// and the names of the files you've changed.

import { basename } from "./paths.ts";

export interface Suggestion {
  /** What goes into the message. */
  insert: string;
  /** A picture to show before it. */
  picture?: string;
  label: string;
  hint: string;
}
export interface Suggestions {
  items: Suggestion[];
  /** How much of the text before the caret they replace. */
  length: number;
  /** The first one is ready to take with Enter or Tab. Not for something
   *  that may well be prose: there the arrow keys choose one first. */
  ready: boolean;
}

// https://gitmoji.dev: name, picture, when to use it.
const EMOJI: [string, string, string][] = [
  ["art", "🎨", "Tidy the code's structure or format"],
  ["zap", "⚡️", "Make something faster"],
  ["fire", "🔥", "Remove code or files"],
  ["bug", "🐛", "Fix a bug"],
  ["ambulance", "🚑️", "Fix something critical"],
  ["sparkles", "✨", "Add a feature"],
  ["memo", "📝", "Write or update documentation"],
  ["rocket", "🚀", "Deploy"],
  ["lipstick", "💄", "Change the interface or styles"],
  ["tada", "🎉", "Start a project"],
  ["white_check_mark", "✅", "Add, change or fix tests"],
  ["lock", "🔒️", "Fix a security or privacy problem"],
  ["closed_lock_with_key", "🔐", "Add or change secrets"],
  ["bookmark", "🔖", "Release a version"],
  ["rotating_light", "🚨", "Fix compiler or linter warnings"],
  ["construction", "🚧", "Work in progress"],
  ["green_heart", "💚", "Fix the CI build"],
  ["arrow_down", "⬇️", "Downgrade dependencies"],
  ["arrow_up", "⬆️", "Upgrade dependencies"],
  ["pushpin", "📌", "Pin dependencies to a version"],
  ["construction_worker", "👷", "Change the CI setup"],
  ["chart_with_upwards_trend", "📈", "Add or change analytics"],
  ["recycle", "♻️", "Refactor code"],
  ["heavy_plus_sign", "➕", "Add a dependency"],
  ["heavy_minus_sign", "➖", "Remove a dependency"],
  ["wrench", "🔧", "Change configuration"],
  ["hammer", "🔨", "Change development scripts"],
  ["globe_with_meridians", "🌐", "Translate, or prepare for it"],
  ["pencil2", "✏️", "Fix a typo"],
  ["poop", "💩", "Write bad code that needs work"],
  ["rewind", "⏪️", "Revert changes"],
  ["twisted_rightwards_arrows", "🔀", "Merge branches"],
  ["package", "📦️", "Change packages or built files"],
  ["alien", "👽️", "Follow a change in someone else's API"],
  ["truck", "🚚", "Move or rename things"],
  ["page_facing_up", "📄", "Add or change the license"],
  ["boom", "💥", "Break compatibility"],
  ["bento", "🍱", "Add or change assets"],
  ["wheelchair", "♿️", "Improve accessibility"],
  ["bulb", "💡", "Write or change code comments"],
  ["beers", "🍻", "Write code drunkenly"],
  ["speech_balloon", "💬", "Change text people read"],
  ["card_file_box", "🗃️", "Change the database"],
  ["loud_sound", "🔊", "Add or change logging"],
  ["mute", "🔇", "Remove logging"],
  ["busts_in_silhouette", "👥", "Add or change contributors"],
  ["children_crossing", "🚸", "Make something easier to use"],
  ["building_construction", "🏗️", "Change the architecture"],
  ["iphone", "📱", "Work on small screens"],
  ["clown_face", "🤡", "Mock things"],
  ["egg", "🥚", "Add an easter egg"],
  ["see_no_evil", "🙈", "Change .gitignore"],
  ["camera_flash", "📸", "Update snapshots"],
  ["alembic", "⚗️", "Try something out"],
  ["mag", "🔍️", "Help search engines"],
  ["label", "🏷️", "Add or change types"],
  ["seedling", "🌱", "Add or change seed data"],
  ["triangular_flag_on_post", "🚩", "Add, change or remove feature flags"],
  ["goal_net", "🥅", "Catch errors"],
  ["dizzy", "💫", "Add or change animations"],
  ["wastebasket", "🗑️", "Deprecate something"],
  ["passport_control", "🛂", "Change permissions or roles"],
  ["adhesive_bandage", "🩹", "Fix something minor"],
  ["monocle_face", "🧐", "Explore data"],
  ["coffin", "⚰️", "Remove dead code"],
  ["test_tube", "🧪", "Add a failing test"],
  ["necktie", "👔", "Change business logic"],
  ["stethoscope", "🩺", "Add or change a health check"],
  ["bricks", "🧱", "Change infrastructure"],
  ["technologist", "🧑‍💻", "Make development easier"],
  ["money_with_wings", "💸", "Add sponsoring"],
  ["thread", "🧵", "Change threading or concurrency"],
  ["safety_vest", "🦺", "Change validation"],
  ["airplane", "✈️", "Work without a connection"],
];

const MOST = 7;

/** What to offer for the text before the caret, or null. `files`: the paths
 *  of what's changed. */
export function suggest(before: string, files: string[]): Suggestions | null {
  // ":bu" at the start of a word (not the ":" of "fix: …", "10:30" or a URL).
  const colon = /(^|\s):([a-z0-9_+-]*)$/i.exec(before);
  if (colon) {
    const q = colon[2].toLowerCase();
    // Further on, ":D" is a face, and ":" alone is a colon.
    if (q.length < 2 && colon.index + colon[1].length > 0) return null;
    const rank = ([name, , use]: [string, string, string]) =>
      name.startsWith(q) ? 0 : use.toLowerCase().split(/\W+/).some((w) => w.startsWith(q)) ? 1 : name.includes(q) ? 2 : 3;
    const items = EMOJI.map((e, i) => ({ e, i, r: rank(e) }))
      .filter((x) => x.r < 3)
      .sort((a, b) => a.r - b.r || a.i - b.i)
      .slice(0, MOST)
      .map(({ e: [name, picture, use] }) => ({ insert: `${picture} `, picture, label: use, hint: `:${name}:` }));
    return items.length ? { items, length: q.length + 1, ready: true } : null;
  }
  // The start of a changed file's name.
  const word = /(?:^|[\s("'`])([\w.@/-]{3,})$/.exec(before)?.[1];
  if (!word) return null;
  const q = word.toLowerCase();
  const slash = q.includes("/");
  const items: Suggestion[] = [];
  for (const f of files) {
    const base = basename(f);
    if (base === word || f === word) continue;
    if (!base.toLowerCase().startsWith(q) && !(slash && f.toLowerCase().startsWith(q))) continue;
    // Two files of one name: the path tells which.
    const insert = slash || files.some((o) => o !== f && basename(o) === base) ? f : base;
    if (items.some((i) => i.insert === insert)) continue;
    items.push({ insert, label: insert, hint: insert === f ? "" : f.slice(0, -base.length - 1) });
    if (items.length === MOST) break;
  }
  return items.length ? { items, length: word.length, ready: false } : null;
}
