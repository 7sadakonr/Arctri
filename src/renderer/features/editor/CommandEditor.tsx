import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { CompletionItem } from '@shared/types/completion';
import { api } from '@/lib/api';
import { FOCUS_SESSION_EVENT } from '@/lib/focus';
import { tNow, useT } from '@/lib/i18n';
import { useBlocks } from '@/stores/blocks';
import { useSessions } from '@/stores/sessions';
import { getHost } from '../terminal/xterm-host';
import { useUi } from '@/stores/ui';
import { INSERT_EVENT } from '../agents/insert';
import { SnapshotView } from '../blocks/styled-lines';
import { AutocompleteOverlay } from './AutocompleteOverlay';
import { visibleGhost } from './ghost';
import { deleteBackward } from './thai';

const drafts = new Map<string, string>();
let requestSeq = 0;

export function applyCompletion(line: string, item: CompletionItem): { text: string; caret: number } {
  const [start, end] = item.replace;
  const text = line.slice(0, start) + item.insertText + line.slice(end);
  return { text, caret: start + item.insertText.length };
}

export function CommandEditor({ sessionId, focused }: { sessionId: string; focused: boolean }) {
  const t = useT();
  const prompt = useSessions((s) => s.prompt[sessionId]);
  const dark = useUi((s) => s.prefs.theme === 'dark');
  const [text, setText] = useState(() => drafts.get(sessionId) ?? '');
  const [items, setItems] = useState<CompletionItem[]>([]);
  const [selected, setSelected] = useState(-1);
  const [ghostFull, setGhostFull] = useState('');
  const [caretAtEnd, setCaretAtEnd] = useState(true);
  const [open, setOpen] = useState(false);
  const area = useRef<HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const latest = useRef(0);
  const history = useRef<{ list: string[] | undefined; index: number; draft: string }>({ list: undefined, index: -1, draft: '' });
  const caretAfter = useRef<number | undefined>(undefined);
  const itemsRef = useRef<CompletionItem[]>([]);
  itemsRef.current = items;
  const selectedRef = useRef(-1);
  selectedRef.current = selected;
  const ghost = visibleGhost(text, ghostFull, caretAtEnd);

  useEffect(() => {
    drafts.set(sessionId, text);
  }, [sessionId, text]);

  useEffect(() => {
    if (focused) area.current?.focus();
  }, [focused]);

  // The file panel and the changes list put a path into the line being written.
  useEffect(() => {
    const h = (e: Event) => {
      const d = (e as CustomEvent<{ sessionId: string; text: string; handled?: boolean }>).detail;
      if (d.sessionId !== sessionId) return;
      d.handled = true;
      const el = area.current;
      const at = el?.selectionStart ?? text.length;
      const next = text.slice(0, at) + d.text + ' ' + text.slice(el?.selectionEnd ?? at);
      caretAfter.current = at + d.text.length + 1;
      setText(next);
      el?.focus();
    };
    window.addEventListener(INSERT_EVENT, h);
    return () => window.removeEventListener(INSERT_EVENT, h);
  }, [sessionId, text]);

  useEffect(() => {
    if (!focused) return;
    const h = () => area.current?.focus();
    window.addEventListener(FOCUS_SESSION_EVENT, h);
    return () => window.removeEventListener(FOCUS_SESSION_EVENT, h);
  }, [focused]);

  useLayoutEffect(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 168)}px`;
    if (caretAfter.current !== undefined) {
      el.setSelectionRange(caretAfter.current, caretAfter.current);
      caretAfter.current = undefined;
    }
  }, [text]);

  const root = useRef<HTMLDivElement>(null);
  // If the drawn prompt is wider than the room it has, its right edge (the closing corner of a framed theme) is cut off: tell the terminal.
  useLayoutEffect(() => {
    let cut = 0;
    root.current?.querySelectorAll<HTMLElement>('.block-grid').forEach((el) => {
      cut = Math.max(cut, el.scrollWidth - el.clientWidth);
    });
    if (cut > 0) {
      const info = useSessions.getState().infos[sessionId];
      if (info) getHost(info).reportPromptOverflow(cut);
    }
  }, [prompt, sessionId]);

  const query = useCallback(
    (line: string, cursor: number) => {
      clearTimeout(timer.current);
      if (!line.trim() || composing.current) {
        setItems([]);
        setGhostFull('');
        setOpen(false);
        return;
      }
      timer.current = setTimeout(async () => {
        const id = ++requestSeq;
        latest.current = id;
        try {
          const r = await api.completion.query({ requestId: id, sessionId, line, cursor });
          if (latest.current !== id) return; // a newer keystroke superseded this request
          // Keep the highlighted row when it is still offered, so the list does not jump back while typing.
          const keep = itemsRef.current[selectedRef.current]?.insertText;
          setSelected(keep === undefined ? -1 : r.items.findIndex((x) => x.insertText === keep));
          setItems(r.items);
          setOpen(r.items.length > 0);
          setGhostFull(r.ghost && cursor === line.length && !line.includes('\n') && r.ghost.startsWith(line) ? r.ghost : '');
        } catch {
          setItems([]);
          setGhostFull('');
        }
      }, 30);
    },
    [sessionId]
  );

  const change = (value: string, cursor: number) => {
    setText(value);
    setCaretAtEnd(cursor === value.length);
    history.current.index = -1;
    query(value, cursor);
  };

  const accept = (item: CompletionItem) => {
    const el = area.current;
    const r = applyCompletion(text, item);
    caretAfter.current = r.caret;
    setText(r.text);
    setOpen(false);
    setItems([]);
    setGhostFull('');
    // Paths keep suggesting inside the directory that was just completed. Done at once (not deferred)
    // so it can never overwrite the suggestions of text typed afterwards.
    if (item.kind === 'dir') query(r.text, r.caret);
    el?.focus();
  };

  const submit = async () => {
    const command = text.replace(/\s+$/, '');
    if (!command.trim()) return;
    // a completion still on its way belongs to the line being sent: it must not open over the empty input
    clearTimeout(timer.current);
    latest.current = ++requestSeq;
    const res = await api.sessions.submit(sessionId, command);
    if (res.ok) {
      setText('');
      setItems([]);
      setGhostFull('');
      setOpen(false);
      history.current = { list: undefined, index: -1, draft: '' };
    } else {
      useUi.getState().toast(tNow(res.reason === 'not-at-prompt' ? 'editor.notReady' : 'editor.sendFailed'), 'error');
    }
  };

  const navigateHistory = async (dir: -1 | 1) => {
    const h = history.current;
    if (!h.list) {
      const rows = await api.history.search(sessionId, '', 200);
      h.list = rows.map((r) => r.command);
    }
    if (dir === -1) {
      if (h.index === -1) h.draft = text;
      const next = Math.min(h.list.length - 1, h.index + 1);
      if (next < 0 || next === h.index && h.index === h.list.length - 1) return;
      h.index = next;
      const v = h.list[next] ?? '';
      caretAfter.current = v.length;
      setText(v);
    } else {
      if (h.index === -1) return;
      const next = h.index - 1;
      h.index = next;
      const v = next === -1 ? h.draft : (h.list[next] ?? '');
      caretAfter.current = v.length;
      setText(v);
    }
    setOpen(false);
    setGhostFull('');
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    // Never act on keys that belong to an input method.
    if (e.nativeEvent.isComposing || composing.current || e.keyCode === 229) return;
    const el = e.currentTarget;
    const atEnd = el.selectionStart === text.length && el.selectionEnd === text.length;

    if (e.key === 'Enter' && !e.shiftKey && !e.ctrlKey) {
      e.preventDefault();
      if (open && selected >= 0 && items[selected]) accept(items[selected]!);
      else void submit();
    } else if (e.key === 'Backspace' && !e.ctrlKey && !e.metaKey && !e.altKey && el.selectionStart === el.selectionEnd) {
      const r = deleteBackward(text, el.selectionStart);
      if (r) {
        e.preventDefault();
        caretAfter.current = r.caret;
        change(r.text, r.caret);
      }
    } else if (e.key === 'Tab' && !e.shiftKey) {
      e.preventDefault();
      if (open && items.length > 0) accept(items[Math.max(0, selected)]!);
      else if (ghost && atEnd) change(text + ghost, text.length + ghost.length);
    } else if (e.key === 'Escape') {
      if (open || ghost) {
        e.preventDefault();
        setOpen(false);
        setGhostFull('');
      }
    } else if ((e.key === 'ArrowRight' || e.key === 'End') && ghost && atEnd) {
      e.preventDefault();
      caretAfter.current = text.length + ghost.length;
      change(text + ghost, text.length + ghost.length);
    } else if (e.key === 'ArrowDown' && open && items.length > 0) {
      e.preventDefault();
      setSelected((s) => (s + 1) % items.length);
    } else if (e.key === 'ArrowUp' && open && items.length > 0) {
      e.preventDefault();
      setSelected((s) => (s <= 0 ? items.length - 1 : s - 1));
    } else if (e.key === 'ArrowUp' && !e.ctrlKey && !e.metaKey && !text.slice(0, el.selectionStart).includes('\n')) {
      e.preventDefault();
      void navigateHistory(-1);
    } else if (e.key === 'ArrowDown' && !e.ctrlKey && !e.metaKey && !text.slice(el.selectionEnd).includes('\n')) {
      e.preventDefault();
      void navigateHistory(1);
    } else if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === 'c' && el.selectionStart === el.selectionEnd) {
      e.preventDefault();
      change('', 0);
    } else if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === 'l') {
      e.preventDefault();
      useBlocks.getState().drop(sessionId);
    }
  };

  const head = prompt && prompt.lines.length > 1 ? { ...prompt, lines: prompt.lines.slice(0, -1) } : undefined;
  const tail = prompt ? { ...prompt, lines: prompt.lines.slice(-1) } : undefined;
  const fontSize = { fontSize: 'var(--ad-term-size, 13px)' } as const;

  return (
    <div
      ref={root}
      className="relative cursor-text border-t border-border px-4 py-3"
      onClick={(e) => {
        // a click anywhere on the bar types into the input, except on the input itself, the suggestions, or while selecting text
        const target = e.target as HTMLElement;
        if (target.closest('textarea, [role="listbox"]')) return;
        if (window.getSelection()?.isCollapsed === false) return;
        area.current?.focus();
      }}
    >
      {open && <AutocompleteOverlay items={items} selected={selected} onPick={(i) => items[i] && accept(items[i]!)} />}
      {head && (
        <div className="font-mono" style={fontSize}>
          <SnapshotView snapshot={head} dark={dark} grid />
        </div>
      )}
      {/* wraps: a prompt that takes (nearly) the whole pane, as in a narrow split, sends the input to its own line instead of squeezing it out of sight */}
      <div className="flex flex-wrap items-start gap-x-2">
        <div className="min-w-0 max-w-full shrink-0 overflow-hidden whitespace-pre font-mono leading-[1.45]" style={fontSize}>
          {tail ? <SnapshotView snapshot={tail} dark={dark} grid /> : <span className="text-fg-muted">›</span>}
        </div>
        <div className="relative min-w-[12ch] flex-[1_1_12ch] font-mono" style={fontSize}>
          <div
            aria-hidden
            className="pointer-events-none absolute inset-0 overflow-hidden whitespace-pre-wrap break-words font-mono leading-[1.45]"
            style={fontSize}
          >
            <span className="invisible">{text}</span>
            <span className="text-fg-muted/60">{ghost}</span>
          </div>
          <textarea
            ref={area}
            data-testid="command-editor"
            value={text}
            rows={1}
            spellCheck={false}
            autoComplete="off"
            autoCorrect="off"
            aria-label={t('editor.label')}
            style={fontSize}
            onChange={(e) => change(e.target.value, e.target.selectionStart)}
            onKeyDown={onKeyDown}
            onSelect={(e) => setCaretAtEnd(e.currentTarget.selectionStart === e.currentTarget.value.length && e.currentTarget.selectionEnd === e.currentTarget.value.length)}
            onCompositionStart={() => {
              composing.current = true;
            }}
            onCompositionEnd={(e) => {
              composing.current = false;
              query(e.currentTarget.value, e.currentTarget.selectionStart);
            }}
            onBlur={() => setOpen(false)}
            className="relative block max-h-[168px] w-full resize-none overflow-auto bg-transparent p-0 font-mono leading-[1.45] text-fg outline-none"
          />
        </div>
        {prompt?.tailSuffix && (
          <div className="min-w-0 max-w-full shrink-0 overflow-hidden whitespace-pre font-mono leading-[1.45]" style={fontSize}>
            <SnapshotView snapshot={prompt.tailSuffix} dark={dark} grid />
          </div>
        )}
      </div>
    </div>
  );
}
