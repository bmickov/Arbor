/**
 * Arbor's own tooltips, for every element with a `title`. The system draws
 * its tooltips at its own size and colours, so they ignored the interface
 * zoom and the theme; these are part of the page.
 *
 * While an element is hovered its title is set aside (so the system's
 * tooltip doesn't show as well) and put back when the pointer leaves, so
 * the markup stays as written. A title that changes meanwhile (a "fetched
 * 2 min ago" ticking over) updates the tooltip.
 */

const DELAY = 500;
/** Moving straight on to another titled element shows its tooltip at once. */
const WARM = 300;
const GAP = 6;

let tip: HTMLDivElement | null = null;
let owner: Element | null = null;
let text = "";
let timer: ReturnType<typeof setTimeout> | undefined;
let hiddenAt = 0;
const watcher = typeof MutationObserver !== "undefined" ? new MutationObserver(onTitleChange) : null;

function element(): HTMLDivElement {
  if (!tip) {
    tip = document.createElement("div");
    tip.className = "arbor-tip";
    tip.setAttribute("role", "tooltip");
    document.body.appendChild(tip);
  }
  return tip;
}

function place() {
  if (!owner || !tip) return;
  const r = owner.getBoundingClientRect();
  const t = tip.getBoundingClientRect();
  const vw = document.documentElement.clientWidth;
  const vh = document.documentElement.clientHeight;
  // Below, centred on the element; above if there's no room below.
  let x = r.left + r.width / 2 - t.width / 2;
  let y = r.bottom + GAP;
  if (y + t.height > vh - GAP) y = Math.max(GAP, r.top - GAP - t.height);
  x = Math.min(Math.max(GAP, x), vw - t.width - GAP);
  tip.style.translate = `${Math.round(x)}px ${Math.round(y)}px`;
}

function show() {
  if (!owner || !text || !owner.isConnected) return hide();
  const el = element();
  el.textContent = text;
  el.classList.add("on");
  place();
}

function hide() {
  clearTimeout(timer);
  if (tip?.classList.contains("on")) hiddenAt = performance.now();
  tip?.classList.remove("on");
  watcher?.disconnect();
  // Give the element its title back.
  if (owner && text && !owner.hasAttribute("title")) owner.setAttribute("title", text);
  owner = null;
  text = "";
}

function onTitleChange() {
  if (!owner) return;
  const t = owner.getAttribute("title");
  if (t === null) return; // our own removal
  text = t;
  owner.removeAttribute("title");
  if (tip?.classList.contains("on")) {
    if (!text) return hide();
    tip.textContent = text;
    place();
  }
}

function over(e: PointerEvent) {
  const target = e.target as Element | null;
  const el = target?.closest?.("[title]") ?? null;
  if (el === owner) return;
  // Still inside the element whose tooltip this is (its own title is set
  // aside, so the nearest title now may be an outer one's).
  if (owner && target && owner.contains(target) && (!el || el.contains(owner))) return;
  hide();
  const t = el?.getAttribute("title");
  if (!el || !t || e.pointerType === "touch") return;
  owner = el;
  text = t;
  el.removeAttribute("title");
  watcher?.observe(el, { attributes: true, attributeFilter: ["title"] });
  const warm = performance.now() - hiddenAt < WARM;
  timer = setTimeout(show, warm ? 0 : DELAY);
}

function out(e: PointerEvent) {
  if (!owner) return;
  const to = e.relatedTarget as Node | null;
  if (to && owner.contains(to)) return;
  hide();
}

export function initTooltips() {
  if (typeof document === "undefined") return;
  document.addEventListener("pointerover", over, true);
  document.addEventListener("pointerout", out, true);
  for (const ev of ["pointerdown", "keydown", "wheel", "blur"]) window.addEventListener(ev, hide, true);
  document.addEventListener("scroll", hide, true);
  // An element can go away under the pointer (a button that disappears).
  setInterval(() => owner && !owner.isConnected && hide(), 500);
}
