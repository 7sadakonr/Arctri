import { FitAddon } from '@xterm/addon-fit';
import { Unicode11Addon } from '@xterm/addon-unicode11';
import { WebglAddon } from '@xterm/addon-webgl';
import { Terminal } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';
import { TERMINAL_FONT, TERMINAL_LETTER_SPACING, terminalTheme } from '../../../../src/renderer/features/terminal/theme';
import { Channel, invoke, report } from './bridge';

export interface TerminalPane {
  readonly term: Terminal;
  mount(parent: HTMLElement): void;
  setActive(active: boolean): void;
  dispose(): void;
}

/**
 * One xterm on one PTY, set up as `xterm-host.ts` sets up Arctri's terminals. It lives outside React, so splitting
 * or switching tabs moves the element and keeps the terminal.
 */
export function createPane(onExit: () => void, onFirstDraw?: (term: Terminal) => void): TerminalPane {
  const element = document.createElement('div');
  element.className = 'xterm-host';
  const term = new Terminal({
    allowProposedApi: true,
    customGlyphs: true,
    rescaleOverlappingGlyphs: true,
    fontFamily: TERMINAL_FONT,
    fontSize: 14,
    letterSpacing: TERMINAL_LETTER_SPACING,
    scrollback: 10_000,
    cursorBlink: true,
    cursorStyle: 'bar',
    cursorInactiveStyle: 'none',
    theme: terminalTheme(true),
    macOptionIsMeta: false,
    rightClickSelectsWord: false,
    allowTransparency: false
  });
  const fit = new FitAddon();
  term.loadAddon(fit);
  term.loadAddon(new Unicode11Addon());
  term.unicode.activeVersion = '11';

  let id: number | undefined;
  let disposed = false;
  let first = onFirstDraw;
  let webgl: WebglAddon | undefined;
  let idle: ReturnType<typeof setTimeout> | undefined;

  const fitNow = () => {
    if (element.clientWidth > 0 && element.clientHeight > 0) fit.fit();
  };

  const start = async () => {
    const channel = new Channel<ArrayBuffer>();
    // output can arrive before the call that opens the PTY has returned its id; those acks wait for it
    let unacked = 0;
    channel.onmessage = (message) => {
      const bytes = new Uint8Array(message);
      if (bytes.length === 0) return onExit();
      term.write(bytes, () => {
        if (id === undefined) unacked += bytes.length;
        else void invoke('pty_ack', { id, len: bytes.length });
        if (first) {
          const drawn = first;
          first = undefined;
          const once = term.onRender(() => {
            once.dispose();
            drawn(term);
          });
          term.refresh(0, term.rows - 1);
        }
      });
    };
    const opened = await invoke<number>('pty_spawn', { cols: term.cols, rows: term.rows, onData: channel });
    if (disposed) return void invoke('pty_kill', { id: opened });
    id = opened;
    if (unacked) void invoke('pty_ack', { id, len: unacked });
    // the size may have changed while the PTY was opening
    void invoke('pty_resize', { id, cols: term.cols, rows: term.rows });
  };

  term.onData((data) => {
    if (id !== undefined) void invoke('pty_write', { id, data });
  });
  term.onResize(({ cols, rows }) => {
    if (id !== undefined) void invoke('pty_resize', { id, cols, rows });
  });
  const observer = new ResizeObserver(fitNow);
  observer.observe(element);

  const enableWebgl = () => {
    try {
      const addon = new WebglAddon();
      addon.onContextLoss(() => {
        report('webgl context lost, drawing with the DOM renderer');
        addon.dispose();
        webgl = undefined;
      });
      term.loadAddon(addon);
      webgl = addon;
    } catch (e) {
      report(`webgl unavailable, drawing with the DOM renderer: ${String(e)}`);
    }
  };

  return {
    term,
    mount(parent) {
      parent.appendChild(element);
      if (term.element) return fitNow();
      term.open(element);
      enableWebgl();
      // Cmd+key belongs to the app and the menu (copy, paste), not to the program
      term.attachCustomKeyEventHandler((e) => !e.metaKey);
      fitNow();
      void start().catch((e) => report(`could not open a terminal: ${String(e)}`));
    },
    // as Arctri does: a tab left in the background for a minute gives up its WebGL context
    setActive(active) {
      clearTimeout(idle);
      if (!active) {
        idle = setTimeout(() => {
          webgl?.dispose();
          webgl = undefined;
        }, 60_000);
      } else if (term.element && !webgl) enableWebgl();
    },
    dispose() {
      disposed = true;
      clearTimeout(idle);
      observer.disconnect();
      if (id !== undefined) void invoke('pty_kill', { id });
      term.dispose();
      element.remove();
    }
  };
}
