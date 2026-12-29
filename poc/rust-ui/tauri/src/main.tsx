import { useCallback, useEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { terminalFontsReady } from '../../../../src/renderer/features/terminal/theme';
import { invoke, report, type Bench } from './bridge';
import { panes, remove, split, type Node } from './layout';
import { createPane, type TerminalPane } from './term';
import './styles.css';

interface Tab {
  id: number;
  root: Node;
  focused: number;
}

let nextId = 1;
const hosts = new Map<number, TerminalPane>();

function firstDraw(bench: Bench) {
  return (term: TerminalPane['term']) => {
    void invoke('ready');
    const renderer = term.element?.querySelector('.xterm-screen canvas') ? 'webgl' : 'dom';
    report(`renderer=${renderer} cols=${term.cols} rows=${term.rows}`);
    setTimeout(() => void selfTest(bench, term), 1000);
  };
}

const pause = (ms = 600) => new Promise((resolve) => setTimeout(resolve, ms));

/** Debug aid for machines where the screen cannot be driven: see `ARCTRI_BENCH_TYPE` and `ARCTRI_BENCH_KEYS`. */
async function selfTest(bench: Bench, term: TerminalPane['term']): Promise<void> {
  // xterm's own input path: what is typed takes it after the keyboard and IME handling, which this does not exercise
  const lines = (bench.type_text ?? '').replaceAll('\\r', '\r').replaceAll('\\b', '\x7f').split(/(?<=\r)/);
  for (const line of lines.filter(Boolean)) {
    // a shell that is still starting echoes what arrives early, so wait before each line
    await pause(3000);
    for (const char of line) term.input(char);
  }
  for (const key of bench.keys ?? '') {
    await pause();
    const code = /\d/.test(key) ? `Digit${key}` : `Key${key.toUpperCase()}`;
    window.dispatchEvent(new KeyboardEvent('keydown', { code, metaKey: true, shiftKey: key !== key.toLowerCase() }));
  }
  if (bench.type_text) {
    await pause(3000);
    // a copy event of our own, so the selection is checked without touching the user's clipboard
    const data = new DataTransfer();
    term.selectAll();
    term.textarea?.dispatchEvent(new ClipboardEvent('copy', { clipboardData: data, bubbles: true, cancelable: true }));
    const copied = data.getData('text/plain');
    report(`selected=${term.getSelection().length} copied=${copied.length} thai=${/[\u0e00-\u0e7f]/.test(copied)}`);
  }
  if (bench.keys) {
    await pause();
    const all = [...document.querySelectorAll('.pane')];
    report(`tabs=${document.querySelectorAll('[role="tab"]').length} panes=${hosts.size} focused=${all.findIndex((p) => p.contains(document.activeElement))}`);
    report(`window=${innerWidth}x${innerHeight} root=${document.getElementById('root')!.clientHeight} views=${document.querySelector('.views')!.clientHeight}`);
  }
}

function Pane({ pane, active, focused, onFocus }: { pane: number; active: boolean; focused: boolean; onFocus: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => hosts.get(pane)?.mount(ref.current!), [pane]);
  useEffect(() => hosts.get(pane)?.setActive(active), [pane, active]);
  useEffect(() => {
    if (focused) hosts.get(pane)?.term.focus();
  }, [pane, focused]);
  return <div ref={ref} className="pane" onMouseDown={onFocus} />;
}

function Tree({ node, active, focused, onFocus }: { node: Node; active: boolean; focused: number; onFocus: (pane: number) => void }) {
  if ('pane' in node) return <Pane key={node.pane} pane={node.pane} active={active} focused={node.pane === focused} onFocus={() => onFocus(node.pane)} />;
  return (
    <div className="split" style={{ flexDirection: node.direction }}>
      {node.children.map((child) => (
        <Tree key={panes(child)[0]} node={child} active={active} focused={focused} onFocus={onFocus} />
      ))}
    </div>
  );
}

function App({ bench }: { bench: Bench }) {
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [active, setActive] = useState(0);
  const state = useRef({ tabs, active });
  state.current = { tabs, active };

  const closePane = useCallback((pane: number) => {
    hosts.get(pane)?.dispose();
    hosts.delete(pane);
    setTabs((all) =>
      all.flatMap((tab) => {
        const root = remove(tab.root, pane);
        return root ? [{ ...tab, root, focused: tab.focused === pane ? panes(root)[0]! : tab.focused }] : [];
      })
    );
  }, []);

  const newPane = useCallback(
    (onFirstDraw?: (term: TerminalPane['term']) => void) => {
      const id = nextId++;
      hosts.set(id, createPane(() => closePane(id), onFirstDraw));
      return id;
    },
    [closePane]
  );

  const newTab = useCallback(
    (onFirstDraw?: (term: TerminalPane['term']) => void) => {
      const pane = newPane(onFirstDraw);
      setTabs((all) => [...all, { id: pane, root: { pane }, focused: pane }]);
      return pane;
    },
    [newPane]
  );

  const started = useRef(false);
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    for (let i = 0; i < bench.tabs; i++) newTab(i === 0 ? firstDraw(bench) : undefined);
  }, [bench, newTab]);

  // the active tab may have been closed
  const shown = tabs.find((t) => t.id === active) ?? tabs[0];

  useEffect(() => {
    if (!bench.switch_ms) return;
    const timer = setInterval(() => {
      const { tabs: all, active: current } = state.current;
      const index = Math.max(0, all.findIndex((t) => t.id === current));
      setActive(all[(index + 1) % all.length]?.id ?? 0);
    }, bench.switch_ms);
    return () => clearInterval(timer);
  }, [bench.switch_ms]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.metaKey) return;
      const tab = state.current.tabs.find((t) => t.id === state.current.active) ?? state.current.tabs[0];
      const digit = /^Digit([1-9])$/.exec(e.code)?.[1];
      if (e.code === 'KeyT') setActive(newTab());
      else if (digit) {
        const target = state.current.tabs[Number(digit) - 1];
        if (target) setActive(target.id);
      } else if (e.code === 'KeyD' && tab) {
        const added = newPane();
        const direction = e.shiftKey ? 'column' : 'row';
        setTabs((all) => all.map((t) => (t.id === tab.id ? { ...t, root: split(t.root, t.focused, added, direction), focused: added } : t)));
      } else if (e.code === 'KeyW' && tab) closePane(tab.focused);
      else return;
      e.preventDefault();
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [closePane, newPane, newTab]);

  return (
    <>
      <div className="tabs" role="tablist">
        {tabs.map((tab, i) => (
          <button key={tab.id} role="tab" aria-selected={tab.id === shown?.id} onClick={() => setActive(tab.id)}>
            Terminal {i + 1}
          </button>
        ))}
        <button aria-label="New tab" onClick={() => setActive(newTab())}>
          +
        </button>
      </div>
      <div className="views">
        {tabs.map((tab) => (
          <div key={tab.id} className="view" style={tab.id === shown?.id ? undefined : bench.hide === 'display' ? { display: 'none' } : { visibility: 'hidden' }}>
            <Tree
              node={tab.root}
              active={tab.id === shown?.id}
              focused={tab.id === shown?.id ? tab.focused : 0}
              onFocus={(pane) => setTabs((all) => all.map((t) => (t.id === tab.id ? { ...t, focused: pane } : t)))}
            />
          </div>
        ))}
      </div>
    </>
  );
}

window.addEventListener('error', (e) => report(`error: ${e.message}`));
window.addEventListener('unhandledrejection', (e) => report(`rejection: ${String(e.reason)}`));
// xterm measures the cell when it opens, so the faces must be there first or the grid takes a fallback's width
void Promise.all([invoke<Bench>('bench'), terminalFontsReady()]).then(([bench]) =>
  createRoot(document.getElementById('root')!).render(<App bench={bench} />)
);
