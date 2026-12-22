// Bridge to the phase shell (wry IPC) + "app, not a browser" guards.

declare global {
  interface Window {
    ipc?: { postMessage(msg: string): void };
    __PHASE_SHELL__?: { version?: string; host?: string; shape?: boolean; background?: boolean };
    __phaseShell?: (info: Record<string, unknown>) => void;
    __phaseExit?: (cmd?: string) => Promise<void> | void;
    __phase?: PhaseTestHooks;
  }
}

export interface PhaseTestHooks {
  emit(ev: Record<string, unknown>): void;
  sent: Record<string, unknown>[];
  shapes: Record<string, unknown>[];
  state(): unknown;
}

export const host = {
  get native(): boolean {
    return !!(window.__PHASE_SHELL__ || window.ipc);
  },
  call(cmd: string, args: Record<string, unknown> = {}): void {
    try {
      window.ipc?.postMessage(JSON.stringify({ cmd, args }));
    } catch {
      /* shell gone */
    }
  },
};

/** No browser behaviour: no context menu (except the edit menu in fields), no selection outside
 *  fields, no zoom, no drag-out, no browser shortcuts. The shell injects the same guards; this
 *  copy makes the page safe in any host. */
export function installGuards(): void {
  const editable = (t: EventTarget | null) =>
    t instanceof Element && !!t.closest('input, textarea, [contenteditable="true"]');
  document.addEventListener('contextmenu', e => { if (!editable(e.target)) e.preventDefault(); }, true);
  document.addEventListener('dragstart', e => { if (!editable(e.target)) e.preventDefault(); }, true);
  document.addEventListener('selectstart', e => { if (!editable(e.target)) e.preventDefault(); }, true);
  document.addEventListener('wheel', e => { if (e.ctrlKey) e.preventDefault(); }, { capture: true, passive: false });
  document.addEventListener('keydown', e => {
    const k = (e.key || '').toLowerCase();
    const inField = editable(e.target);
    const fkeys = ['f1', 'f3', 'f5', 'f7', 'f11', 'f12'];
    const ctrlBlocked = ['p', 'f', 'r', 'u', 's', 'o', 'j', 'h', 'g', 'n', 't', 'w', '+', '-', '=', '0', 'd', 'e', 'k', 'l'];
    const editKeys = ['a', 'c', 'v', 'x', 'z', 'y'];
    if (fkeys.includes(k)) { e.preventDefault(); return; }
    if (e.ctrlKey && e.shiftKey && ['i', 'j', 'c', 'n', 'delete'].includes(k)) { e.preventDefault(); return; }
    if (e.ctrlKey && !e.altKey && ctrlBlocked.includes(k)) {
      if (!(inField && editKeys.includes(k))) e.preventDefault();
    }
    if (e.altKey && (k === 'arrowleft' || k === 'arrowright' || k === 'home')) e.preventDefault();
    if (!inField && (k === 'backspace')) e.preventDefault();
  }, true);
  // middle-click autoscroll / paste, back/forward mouse buttons
  document.addEventListener('mousedown', e => { if (e.button === 1 || e.button === 3 || e.button === 4) e.preventDefault(); }, true);
  document.addEventListener('auxclick', e => e.preventDefault(), true);
}

/** Drag the window by any non-interactive part of a surface. */
export function dragFrom(e: PointerEvent): void {
  if (e.button !== 0) return;
  const t = e.target as Element | null;
  if (t?.closest('button, input, textarea, select, a, [data-nodrag]')) return;
  host.call('start_drag');
  onHold(true);
}

/** v1.4: the bar is in the user's hand (it lifts a little) — ends with the button. */
let held: (on: boolean) => void = () => {};
export function onHeld(f: (on: boolean) => void): void { held = f; }
export function onHold(on: boolean): void {
  held(on);
  if (on) {
    const up = () => { removeEventListener('pointerup', up, true); held(false); };
    addEventListener('pointerup', up, true);
  }
}
