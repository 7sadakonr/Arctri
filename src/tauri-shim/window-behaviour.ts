/**
 * What Electron does for the page and a system webview does not: dragging the window by the title bar, no browser
 * context menu, no navigating to a dropped file, a clipboard that does not ask, and caption buttons on Windows.
 */
import { call } from './transport';

/** Parts of the title bar that take the click themselves (`.no-drag` of the page, and anything interactive). */
const INTERACTIVE = '.no-drag, button, input, textarea, select, a, [role="button"], [role="menuitem"], [contenteditable="true"]';

const windowAction = (action: 'drag' | 'toggleMaximize' | 'minimize' | 'close') => void call('shell:window', { action });

function dragRegion(): void {
  window.addEventListener('mousedown', (e) => {
    const target = e.target instanceof Element ? e.target : null;
    if (e.button !== 0 || !target?.closest('.drag') || target.closest(INTERACTIVE)) return;
    e.preventDefault(); // the focus stays in the terminal
    windowAction(e.detail === 2 ? 'toggleMaximize' : 'drag');
  });
}

function browserDefaults(): void {
  // the page's own menus have already handled theirs
  window.addEventListener('contextmenu', (e) => e.preventDefault());
  const hasFiles = (e: DragEvent) => !!e.dataTransfer?.types.includes('Files');
  window.addEventListener('dragover', (e) => hasFiles(e) && e.preventDefault());
  window.addEventListener('drop', (e) => hasFiles(e) && e.preventDefault());
}

/** `navigator.clipboard` of a system webview shows a "Paste" prompt to read; the shell reads without one. */
function clipboard(): void {
  const readImage = async (): Promise<ClipboardItem[]> => {
    const image = (await call('shell:clipboard', { op: 'readImage' })) as string | null;
    if (!image) return [];
    const blob = new Blob([Uint8Array.from(atob(image), (c) => c.charCodeAt(0))], { type: 'image/png' });
    return [{ types: ['image/png'], getType: async () => blob } as unknown as ClipboardItem];
  };
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: {
      writeText: async (text: string) => void (await call('shell:clipboard', { op: 'writeText', text })),
      readText: async () => (await call('shell:clipboard', { op: 'readText' })) as string,
      read: readImage
    }
  });
}

/** Windows has no traffic lights and Tauri draws nothing over the page, so the page gets its own three buttons. */
function captionButtons(): void {
  if (window.__ARCTRI_PLATFORM__ !== 'win32') return;
  const style = document.createElement('style');
  style.textContent = `
    .drag { padding-right: 138px !important; }
    #arctri-caption { position: fixed; top: 0; right: 0; z-index: 40; display: flex; height: 35px; }
    #arctri-caption button { width: 46px; border: 0; background: transparent; color: var(--ad-fg); font: 10px "Segoe Fluent Icons", "Segoe MDL2 Assets"; }
    #arctri-caption button:hover { background: var(--ad-border); }
    #arctri-caption button:last-child:hover { background: #c42b1c; color: #fff; }`;
  const bar = document.createElement('div');
  bar.id = 'arctri-caption';
  for (const [glyph, label, action] of [
    ['\uE921', 'Minimize', 'minimize'],
    ['\uE922', 'Maximize', 'toggleMaximize'],
    ['\uE8BB', 'Close', 'close']
  ] as const) {
    const button = document.createElement('button');
    button.textContent = glyph;
    button.setAttribute('aria-label', label);
    button.tabIndex = -1;
    button.addEventListener('click', () => windowAction(action));
    bar.append(button);
  }
  const add = () => {
    document.head.append(style);
    document.body.append(bar);
  };
  if (document.body) add();
  else window.addEventListener('DOMContentLoaded', add, { once: true });
}

export function installWindowBehaviour(): void {
  dragRegion();
  browserDefaults();
  clipboard();
  captionButtons();
}
