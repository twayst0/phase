// The window has a FIXED size (W × FIXED_H, the bar at its bottom) and never resizes while the
// page changes: the page reports its rounded "surfaces" (the bar + every visible card) with
// `set_shape {w, h, rects}` and the shell only clips the window to those rects (SetWindowRgn),
// so everything else is click-through. Resizing a WebView window while it paints made the bar
// jump up for a frame whenever a card opened or closed (v0.6 bug) — a region change is atomic.
// The height only ever grows (a state taller than FIXED_H), never shrinks.

import { host } from './host';

export const W = 880; // window width (CSS px)
export const M = 20; // margin around the bar
export const BAR_H = 76;
export const GAP = 14; // bar ↔ first card, card ↔ card
export const TOPM = 22; // free space above the top card (its shadow)
export const SH = 18; // shadow margin included in each rect
export const MIN_H = M + BAR_H + M; // 116 — bar only
export const FIXED_H = 720; // the window's height: tall enough for the tallest stack (activity panel)

export interface ShapeRect { x: number; y: number; w: number; h: number; r: number }
export interface Shape { w: number; h: number; rects: ShapeRect[]; flip?: boolean }

/** v1.4: where the bar rests (from the shell): on which side of it the cards belong, how many CSS
 *  px of screen there are left and right of its middle and on the cards' side. */
export interface Dock { flip: boolean; left: number; right: number; height: number }
export const dock: Dock = { flip: false, left: 9999, right: 9999, height: 9999 };
const EDGE = 10; // free space kept at the edge of the screen (EDGE_GAP in shell_core.rs)

/** The logo rests near an edge: cards slide sideways inside the window so that they are on the
 *  screen without the logo having to move. */
function shiftCards(els: HTMLElement[]): void {
  const deck = document.querySelector<HTMLElement>('.deck');
  if (!deck) return;
  const folded = document.querySelector<HTMLElement>('.bar')?.dataset.surface === 'off';
  let s = 0;
  if (folded) {
    for (const el of els) {
      if (!deck.contains(el)) continue;
      const half = el.offsetWidth / 2;
      const room = Math.max(0, W / 2 - EDGE - half); // never out of the window
      const lo = Math.max(-room, half + EDGE - dock.left);
      const hi = Math.min(room, dock.right - EDGE - half);
      const want = lo > hi ? (dock.right < dock.left ? -room : room) : Math.min(hi, Math.max(lo, 0));
      if (Math.abs(want) > Math.abs(s)) s = want;
    }
  }
  deck.style.setProperty('--shift', `${Math.round(s)}px`);
}

const listeners = new Set<(s: Shape) => void>();
export function onShape(f: (s: Shape) => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

let last = '';
let wantH = MIN_H;
let grown = FIXED_H; // only grows

function surfaces(): HTMLElement[] {
  return Array.from(document.querySelectorAll<HTMLElement>('[data-surface]')).filter(
    el => el.offsetParent !== null && el.dataset.surface !== 'off',
  );
}

/** Layout box ignoring transforms (animations must not change the window). */
function box(el: HTMLElement): { top: number; left: number; w: number; h: number } {
  let top = 0, left = 0;
  let n: HTMLElement | null = el;
  while (n) {
    top += n.offsetTop;
    left += n.offsetLeft;
    n = n.offsetParent as HTMLElement | null;
  }
  return { top, left, w: el.offsetWidth, h: el.offsetHeight };
}

export function compute(): Shape {
  const vh = window.innerHeight;
  const els = surfaces();
  shiftCards(els);
  let need = MIN_H;
  const items = els.map(el => {
    const b = box(el);
    // distance from the bar's side of the window to the far side of the element
    const fromBottom = dock.flip ? b.top + b.h : vh - b.top;
    need = Math.max(need, Math.ceil(fromBottom + TOPM));
    return { el, b, fromBottom };
  });
  grown = Math.max(grown, Math.min(1400, need));
  const H = grown;
  const rects: ShapeRect[] = items.map(({ el, b, fromBottom }) => {
    const r = Number(el.dataset.radius || 20);
    return {
      x: Math.round(b.left - SH),
      y: Math.round((dock.flip ? b.top : H - fromBottom) - SH),
      w: Math.round(b.w + 2 * SH),
      h: Math.round(b.h + 2 * SH),
      r: Math.round(r + SH),
    };
  });
  return { w: W, h: H, rects, flip: dock.flip };
}

/** Send the shape if it changed; when the window must grow, resolve once it did (≤ 600 ms). */
export async function reshape(): Promise<void> {
  const s = compute();
  const key = JSON.stringify(s);
  if (key !== last) {
    last = key;
    wantH = s.h;
    host.call('set_shape', s as unknown as Record<string, unknown>);
    listeners.forEach(f => f(s));
  }
  if (!host.native || window.innerHeight >= wantH - 1) return;
  const t0 = performance.now();
  while (window.innerHeight < wantH - 1 && performance.now() - t0 < 600) {
    await new Promise(r => requestAnimationFrame(() => r(null)));
  }
}

let q = 0;
export function reshapeSoon(): void {
  if (q) return;
  q = requestAnimationFrame(() => {
    q = 0;
    void reshape();
  });
}

export function watchResizes(root: HTMLElement): void {
  if (!('ResizeObserver' in window)) return;
  const ro = new ResizeObserver(() => reshapeSoon());
  ro.observe(root);
  // also watch each surface (cards change height without changing the root)
  const mo = new MutationObserver(() => {
    for (const el of surfaces()) ro.observe(el);
    reshapeSoon();
  });
  mo.observe(root, { childList: true, subtree: true, attributes: true, attributeFilter: ['data-surface', 'hidden'] });
  for (const el of surfaces()) ro.observe(el);
}
