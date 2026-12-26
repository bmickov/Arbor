/**
 * Drawing the whole window again.
 *
 * WebKitGTK keeps what it has drawn in video memory, in tiles, and draws a
 * tile again only when something on it changes. Some graphics drivers lose
 * part of that memory while the computer sleeps. Rows and buttons are soon
 * drawn again, but the plain background behind them never changes, so the
 * lost pieces stayed behind as black patches until the window was resized.
 *
 * So everything is drawn again after a sleep, and on coming back to a window
 * that was out of use for a while.
 */

let on = false;

/** Draw every part of the window again (a few milliseconds' work). */
export function repaint() {
  on = !on;
  // An inherited property marks every element for drawing when it changes.
  // This one, between these values, looks the same either way.
  document.documentElement.style.imageRendering = on ? "optimizeQuality" : "";
}

const TICK = 5_000;
const AWAY = 60_000;

export function repaintAfterSleep() {
  let last = Date.now();
  let leftAt = 0;
  // Repainted on waking, and once more when you're back at the window: the
  // screen may still have been off, or the driver not done.
  let owed = false;
  const settle = () => {
    owed = false;
    repaint();
  };
  // Timers stand still while the computer sleeps; the clock doesn't.
  setInterval(() => {
    const now = Date.now();
    if (now - last > TICK * 4) {
      repaint();
      owed = true;
    }
    last = now;
  }, TICK);

  const leave = () => (leftAt ||= Date.now());
  const back = () => {
    if (owed || (leftAt && Date.now() - leftAt > AWAY)) settle();
    leftAt = 0;
  };
  window.addEventListener("blur", leave);
  window.addEventListener("focus", back);
  document.addEventListener("visibilitychange", () => (document.hidden ? leave() : back()));
  window.addEventListener("pointermove", () => owed && settle(), { capture: true, passive: true });
}
