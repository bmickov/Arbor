/**
 * The time that relative dates ("5 min ago") are worked out from. It moves
 * on by itself, so anything showing one updates while you just look at it,
 * without waiting for something else to redraw.
 *
 * It ticks on the minute's half (the finest a relative date shows), and not
 * at all while the window is hidden: coming back moves it on at once.
 */
export const clock = $state({ now: Date.now() });

const TICK = 30_000;
let timer: ReturnType<typeof setTimeout> | undefined;

function tick() {
  clock.now = Date.now();
  clearTimeout(timer);
  if (typeof document !== "undefined" && document.hidden) return;
  // Line up with the tick, so "1 min ago" turns into "2 min ago" together everywhere.
  timer = setTimeout(tick, TICK - (clock.now % TICK) + 50);
}

if (typeof document !== "undefined") {
  document.addEventListener("visibilitychange", tick);
  window.addEventListener("focus", tick);
  tick();
}
