import { defaultKeymap, history, historyKeymap } from '@codemirror/commands';
import { MergeView, unifiedMergeView } from '@codemirror/merge';
import { search, searchKeymap } from '@codemirror/search';
import { Compartment, EditorState, type Extension } from '@codemirror/state';
import { drawSelection, EditorView, highlightActiveLine, keymap, lineNumbers } from '@codemirror/view';
import { AtSign, Code2, Columns2, Eye, FileDiff, FileText, List, Rows2, Save, WrapText } from 'lucide-react';
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { SessionInfo } from '@shared/types/session';
import { Button } from '@/components/ui/button';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { api } from '@/lib/api';
import { cn } from '@/lib/cn';
import { useT } from '@/lib/i18n';
import { kbd } from '@/lib/platform';
import { useEditors, parkedText } from '@/stores/editors';
import { useGitEpoch, useGitExternalEpoch } from '@/stores/git-sync';
import { useLayout, type FileTab } from '@/stores/layout';
import { useUi } from '@/stores/ui';
import { insertText, refOf } from '../agents/insert';
import { refreshChanges, useChanges } from '../agents/useChanges';
import { requestCloseTab } from '../layout/actions';
import { editorHighlight, editorTheme, defaultHighlightStyle, syntaxHighlighting } from './editor-theme';
import { isImage, isMarkdown, isPdf } from './file-kind';
import { ImageView } from './ImageView';
import { languageFor } from './language';
import { extractHeadings } from './markdown-utils';

const LazyMarkdownView = lazy(() => import('./MarkdownView').then((m) => ({ default: m.MarkdownView })));
const LazyPdfView = lazy(() => import('./PdfView').then((m) => ({ default: m.PdfView })));

const baseName = (rel: string) => rel.replace(/\\/g, '/').split('/').at(-1) ?? rel;

type MdViewMode = 'preview' | 'split' | 'source';

type Doc =
  | { state: 'loading' }
  | { state: 'error'; error: 'too-large' | 'binary' | 'not-found' | 'denied' | 'failed' }
  | { state: 'ready'; eol: 'lf' | 'crlf'; bom: boolean; mtimeMs: number };

/**
 * One file of a session's folder as a tab of the grid: as it is (and editable, or rendered for Markdown/PDF/images)
 * or as the difference against HEAD. A file an agent is changing is reloaded when it changes on disk, unless it has
 * unsaved edits here. Unsaved text survives the tab being moved to another group or hidden behind another tab.
 */
export function FileTabView({ tab, info }: { tab: FileTab; info: SessionInfo }) {
  const t = useT();
  const { key, rel, mode, rev } = tab;
  const path = tab.path ?? rel;
  const host = useRef<HTMLDivElement>(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const previewScrollRef = useRef<HTMLDivElement>(null);
  const editor = useRef<EditorView | undefined>(undefined);
  const split = useRef<MergeView | undefined>(undefined);
  const [sideBySide, setSideBySide] = useState(false);
  const [mdMode, setMdMode] = useState<MdViewMode>('preview');
  const [mdSplitRatio, setMdSplitRatio] = useState(0.5);
  const [liveText, setLiveText] = useState('');
  const liveDebounce = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const lang = useRef(new Compartment());
  const wrapC = useRef(new Compartment());
  const [doc, setDoc] = useState<Doc>({ state: 'loading' });
  const [dirty, setDirty] = useState(false);
  const [stale, setStale] = useState(false);
  const [noHead, setNoHead] = useState(false);
  const [noChange, setNoChange] = useState(false);
  const [wrap, setWrap] = useState(true);
  const wrapRef = useRef(true);
  wrapRef.current = wrap;
  const [nonce, setNonce] = useState(0); // bumped to load the file again
  const mtime = useRef(0);
  const dirtyRef = useRef(false);
  const modeRef = useRef(mode);
  modeRef.current = mode;
  const parked = parkedText.get(key);
  // unsaved text carried over when only the mode changes, or when this tab was moved or hidden
  const textRef = useRef<string | undefined>(parked && parked.mode === mode ? parked.text : undefined);
  const changes = useChanges(info.id, true);

  const image = !rev && isImage(path);
  const pdf = !rev && isPdf(path);
  const binaryMedia = image || pdf;
  const mdFileMode = !rev && mode === 'file' && isMarkdown(path);

  const setDirtyBoth = (on: boolean) => {
    dirtyRef.current = on;
    setDirty(on);
    useEditors.getState().setDirty(key, on);
  };
  const reload = () => setNonce((n) => n + 1);

  const toggleMdMode = useCallback(() => {
    setMdMode((cur) => {
      const next: MdViewMode = cur === 'preview' ? 'source' : 'preview';
      if (editor.current) {
        clearTimeout(liveDebounce.current);
        setLiveText(editor.current.state.doc.toString());
      }
      return next;
    });
  }, []);
  const toggleMdRef = useRef(toggleMdMode);
  toggleMdRef.current = toggleMdMode;

  // the repository moved on (a switch, pull or reset here or elsewhere): a file without edits is read again, one with edits is kept
  const gitEpoch = useGitEpoch(info.id);
  const externalEpoch = useGitExternalEpoch(info.id);
  const seenEpoch = useRef({ any: gitEpoch, external: externalEpoch });
  useEffect(() => {
    const external = externalEpoch !== seenEpoch.current.external;
    if (gitEpoch === seenEpoch.current.any && !external) return;
    seenEpoch.current = { any: gitEpoch, external: externalEpoch };
    if (rev) return; // a commit's own view never changes
    if (!dirtyRef.current) reload();
    else if (external) setStale(true); // the text on screen may not match the new branch; it stays as it is
  }, [gitEpoch, externalEpoch]);

  const saveRef = useRef<() => Promise<void>>(async () => undefined);
  const docRef = useRef(doc);
  docRef.current = doc;

  // (re)load the file and build the editor
  useEffect(() => {
    if (!rev && (isImage(path) || isPdf(path))) return;
    let dead = false;
    // Keep existing ready state while quietly refreshing on disk change so Markdown preview keeps its scroll position
    setDoc((prev) => (prev.state === 'ready' ? prev : { state: 'loading' }));
    void (async () => {
      let r: Awaited<ReturnType<typeof api.files.read>>;
      if (rev) {
        const at = await api.files.revText(info.id, path, rev);
        const before = at === null ? await api.files.revText(info.id, path, `${rev}^`) : null;
        r = at !== null || before !== null
          ? { ok: true, text: at ?? '', eol: 'lf', bom: false, mtimeMs: 0, size: (at ?? '').length }
          : { ok: false, error: 'not-found' };
      } else r = await api.files.read(info.id, path);
      if (dead) return;
      if (!r.ok && !(r.error === 'not-found' && (mode === 'diff' || !!rev))) {
        setDoc({ state: 'error', error: r.error });
        return;
      }
      if (!r.ok) r = { ok: true, text: '', eol: 'lf', bom: false, mtimeMs: 0, size: 0 };
      const head = rev
        ? await api.files.revText(info.id, path, `${rev}^`)
        : mode === 'diff'
          ? await api.files.headText(info.id, path)
          : undefined;
      const base = head === undefined ? undefined : (head ?? '').replace(/\r\n/g, '\n');
      const language = await languageFor(baseName(path));
      if (dead || !host.current) return;
      const carried = textRef.current;
      textRef.current = undefined;
      parkedText.delete(key);
      const text = carried ?? r.text;
      mtime.current = r.mtimeMs;
      setLiveText(text);
      setNoHead(head === null);
      setNoChange(base !== undefined && head !== null && base === text.replace(/\r\n/g, '\n'));
      setDirtyBoth(carried !== undefined && carried !== r.text);
      setStale(false);
      const extensions: Extension[] = [
        lineNumbers(), history(), drawSelection(), highlightActiveLine(), search({ top: true }),
        editorTheme, syntaxHighlighting(editorHighlight), syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
        // a diff is for reading: editing happens in the whole file ("Open file")
        ...(rev || mode === 'diff' ? [EditorState.readOnly.of(true), EditorView.editable.of(false)] : []),
        lang.current.of(language ?? []),
        wrapC.current.of(wrapRef.current ? EditorView.lineWrapping : []),
        keymap.of([
          { key: 'Mod-s', run: () => (void saveRef.current(), true) },
          { key: 'Mod-Shift-v', run: () => (isMarkdown(path) && !rev && mode === 'file' ? (toggleMdRef.current(), true) : false) },
          { key: 'Escape', run: () => (requestCloseTab(key), true) },
          { key: 'Mod-w', run: () => (requestCloseTab(key), true) },
          ...searchKeymap, ...historyKeymap, ...defaultKeymap
        ]),
        EditorView.updateListener.of((u) => {
          if (!u.docChanged) return;
          setDirtyBoth(true);
          useLayout.getState().pinFile(key); // someone is editing it: it stays
          if (isMarkdown(path)) {
            clearTimeout(liveDebounce.current);
            liveDebounce.current = setTimeout(() => {
              setLiveText(u.state.doc.toString());
            }, 160);
          }
        }),
        ...(base !== undefined && !sideBySide ? [unifiedMergeView({ original: base, mergeControls: false, gutter: true, collapseUnchanged: { margin: 3, minSize: 6 } })] : [])
      ];
      const state = EditorState.create({ doc: text, extensions });
      if (split.current) {
        split.current.destroy();
        split.current = undefined;
        editor.current = undefined;
      }
      if (sideBySide && base !== undefined) {
        editor.current?.destroy();
        editor.current = undefined;
        split.current = new MergeView({
          parent: host.current,
          a: { doc: base, extensions: [lineNumbers(), editorTheme, syntaxHighlighting(editorHighlight), syntaxHighlighting(defaultHighlightStyle, { fallback: true }), lang.current.of(language ?? []), EditorState.readOnly.of(true), EditorView.editable.of(false)] },
          b: { doc: text, extensions },
          gutter: true,
          collapseUnchanged: { margin: 3, minSize: 6 }
        });
        editor.current = split.current.b;
      } else if (editor.current) editor.current.setState(state);
      else editor.current = new EditorView({ parent: host.current, state });
      setDoc({ state: 'ready', eol: r.eol, bom: r.bom, mtimeMs: r.mtimeMs });
    })();
    return () => {
      dead = true;
    };
  }, [info.id, rel, mode, nonce, sideBySide]);

  // Re-measure CodeMirror when switching back from Markdown Preview to Split or Source
  useEffect(() => {
    if (!mdFileMode || mdMode === 'preview') return;
    const id = requestAnimationFrame(() => editor.current?.requestMeasure());
    return () => cancelAnimationFrame(id);
  }, [mdFileMode, mdMode]);

  // leaving the screen (tab moved, hidden or closed): unsaved text is kept for the next time, unless the tab is gone
  useEffect(() => () => {
    clearTimeout(liveDebounce.current);
    const open = !!useLayout.getState().tabs[key] && !!useEditors.getState().dirty[key];
    if (open && editor.current) parkedText.set(key, { text: editor.current.state.doc.toString(), mode: modeRef.current });
    if (split.current) split.current.destroy();
    else editor.current?.destroy();
  }, []);

  // soft wrap follows the toggle
  useEffect(() => {
    editor.current?.dispatch({ effects: wrapC.current.reconfigure(wrap ? EditorView.lineWrapping : []) });
  }, [wrap]);

  const save = useCallback(async () => {
    if (rev || mode === 'diff') return;
    const ev = editor.current;
    if (!ev) return;
    const d = docRef.current;
    if (d.state !== 'ready') return;
    const currentText = ev.state.doc.toString();
    const r = await api.files.write(info.id, path, currentText, d.eol, d.bom, mtime.current);
    if (r.ok) {
      mtime.current = r.mtimeMs;
      setLiveText(currentText);
      setDirtyBoth(false);
      setStale(false);
      refreshChanges(info.id); // the "Changes" button appears once the saved file differs from HEAD
      useUi.getState().toast(t('viewer.saved'));
    } else if (r.error === 'conflict') {
      setStale(true);
      useUi.getState().toast(t('viewer.conflict'), 'error');
    } else useUi.getState().toast(t('viewer.failed'), 'error');
  }, [info.id, key, path, rev, mode, t]);
  saveRef.current = save;

  // follow the file on disk (an agent keeps editing it)
  useEffect(() => {
    if (doc.state !== 'ready' || rev || binaryMedia) return;
    const i = setInterval(() => {
      void api.files.stat(info.id, path).then((s) => {
        if (!s || s.mtimeMs === mtime.current) return;
        if (dirtyRef.current) setStale(true);
        else reload();
      }, () => undefined);
    }, 1500);
    return () => clearInterval(i);
  }, [info.id, path, doc.state, rev, binaryMedia]);

  const switchMode = (m: 'file' | 'diff') => {
    if (m === mode) return;
    if (dirtyRef.current && editor.current) textRef.current = editor.current.state.doc.toString();
    if (m === 'file') useLayout.getState().pinFile(key);
    useLayout.getState().setMode(key, m);
  };
  const switchLayout = (splitView: boolean) => {
    if (splitView === sideBySide) return;
    if (dirtyRef.current && editor.current) textRef.current = editor.current.state.doc.toString();
    setSideBySide(splitView);
  };
  const selectMdMode = (next: MdViewMode) => {
    if (next === mdMode) return;
    if (editor.current) {
      clearTimeout(liveDebounce.current);
      setLiveText(editor.current.state.doc.toString());
    }
    setMdMode(next);
  };

  const unchanged = !binaryMedia && mode === 'diff' && noChange && !stale;
  const errorText = doc.state === 'error'
    ? t(doc.error === 'binary' ? 'viewer.binary' : doc.error === 'too-large' ? 'viewer.tooLarge' : doc.error === 'not-found' ? 'viewer.notFound' : 'viewer.failed')
    : '';

  const norm = (p: string) => p.replace(/\\/g, '/');
  const fileChange = changes?.files.find((f) => norm(f.path) === norm(path));

  const showMarkdownPane = mdFileMode && doc.state === 'ready' && (mdMode === 'preview' || mdMode === 'split');
  const showEditorPane = !binaryMedia && !unchanged && doc.state === 'ready' && (!mdFileMode || mdMode === 'source' || mdMode === 'split');
  const headings = useMemo(() => (showMarkdownPane ? extractHeadings(liveText) : []), [showMarkdownPane, liveText]);

  const jumpToHeading = (id: string) => {
    const root = previewScrollRef.current;
    if (!root) return;
    const escaped = typeof CSS !== 'undefined' && CSS.escape ? CSS.escape(id) : id.replace(/"/g, '\\"');
    const el = root.querySelector(`#${escaped}`) ?? root.querySelector(`[data-heading-id="${escaped}"]`);
    el?.scrollIntoView({ behavior: 'smooth', block: 'start' });
  };

  const dividerStart = useRef<{ x: number; startRatio: number; width: number } | undefined>(undefined);

  return (
    <div
      data-testid="file-viewer"
      tabIndex={-1}
      onKeyDown={(e) => {
        const mod = e.metaKey || e.ctrlKey;
        const tag = (e.target as HTMLElement | null)?.tagName;
        const inField = tag === 'INPUT' || tag === 'TEXTAREA';
        if (mod && e.key.toLowerCase() === 's') {
          e.preventDefault();
          void saveRef.current();
        } else if (mod && e.shiftKey && e.key.toLowerCase() === 'v' && mdFileMode) {
          e.preventDefault();
          toggleMdMode();
        } else if ((e.key === 'Escape' || (mod && e.key.toLowerCase() === 'w')) && !inField) {
          e.preventDefault();
          requestCloseTab(key);
        }
      }}
      className="flex h-full min-h-0 min-w-0 flex-col bg-bg outline-none"
    >
      <div className="@container flex h-8 shrink-0 items-center gap-1 border-b border-border bg-panel px-2 text-[12px]">
        <span className="min-w-0 flex-1 truncate font-mono text-fg" title={path}>
          {path}
          {rev && <span className="ml-1 text-fg-muted">@{rev.slice(0, 7)}</span>}
          {dirty && !binaryMedia && <span className="ml-1 text-warn">●</span>}
        </span>
        {mode === 'diff' && !rev && !binaryMedia && (
          <Button variant="ghost" size="sm" data-testid="open-file" title={t('viewer.openFileHint')} onClick={() => switchMode('file')}>
            <FileText size={12} />
            {t('viewer.openFile')}
          </Button>
        )}
        {mode === 'file' && !rev && !binaryMedia && fileChange && (
          <Button variant="ghost" size="sm" data-testid="view-changes" title={t('viewer.viewChangesHint')} onClick={() => switchMode('diff')} className="text-warn">
            <FileDiff size={12} />
            {t('viewer.viewChanges')}
            {(fileChange.added > 0 || fileChange.deleted > 0) && (
              <span className="font-mono text-[10px]">
                <span className="text-ok">+{fileChange.added}</span> <span className="text-danger">−{fileChange.deleted}</span>
              </span>
            )}
          </Button>
        )}
        {mdFileMode && (
          <div role="group" aria-label={t('viewer.mdMode')} className="flex shrink-0 items-center rounded border border-border p-0.5">
            {(
              [
                { id: 'preview', label: t('viewer.mdPreview'), icon: Eye },
                { id: 'split', label: t('viewer.mdSplit'), icon: Columns2 },
                { id: 'source', label: t('viewer.mdSource'), icon: Code2 }
              ] as const
            ).map(({ id, label, icon: Icon }) => (
              <button
                key={id}
                type="button"
                data-testid={`md-mode-${id}`}
                aria-label={label}
                aria-pressed={mdMode === id}
                title={`${label} (${kbd('Mod+Shift+V')})`}
                onClick={() => selectMdMode(id)}
                className={cn(
                  'inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px]',
                  mdMode === id ? 'bg-hover font-medium text-fg' : 'text-fg-muted hover:text-fg'
                )}
              >
                <Icon size={12} />
                <span className="hidden @[34rem]:inline">{label}</span>
              </button>
            ))}
          </div>
        )}
        {showMarkdownPane && headings.length >= 2 && (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="sm" data-testid="md-outline" title={t('viewer.mdOutline')} aria-label={t('viewer.mdOutline')}>
                <List size={12} />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="max-w-[300px]">
              {headings.map((h) => (
                <DropdownMenuItem
                  key={h.id}
                  onSelect={() => jumpToHeading(h.id)}
                  style={{ paddingLeft: `${8 + (h.level - 1) * 10}px` }}
                >
                  <span className="truncate">{h.text}</span>
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        )}
        {(mode === 'diff' || !!rev) && !binaryMedia && (
          <div role="group" aria-label={t('viewer.layout')} className="flex shrink-0 items-center rounded border border-border p-0.5">
            {([false, true] as const).map((side) => (
              <button
                key={String(side)}
                type="button"
                data-testid={side ? 'layout-side-by-side' : 'layout-inline'}
                aria-label={t(side ? 'viewer.sideBySide' : 'viewer.inline')}
                aria-pressed={sideBySide === side}
                title={t(side ? 'viewer.sideBySide' : 'viewer.inline')}
                onClick={() => switchLayout(side)}
                className={cn('rounded p-1', sideBySide === side ? 'bg-hover text-fg' : 'text-fg-muted hover:text-fg')}
              >
                {side ? <Columns2 size={13} /> : <Rows2 size={13} />}
              </button>
            ))}
          </div>
        )}
        <Button variant="ghost" size="sm" title={t('viewer.insertPath')} aria-label={t('viewer.insertPath')} onClick={() => insertText(info.id, refOf(path.replace(/\\/g, '/')))}>
          <AtSign size={12} />
        </Button>
        {!binaryMedia && mode === 'file' && !rev && (!mdFileMode || mdMode !== 'preview' || dirty) && (
          <Button variant="ghost" size="sm" disabled={!dirty} title={`${t('viewer.save')} (${kbd('Mod+S')})`} aria-label={t('viewer.save')} onClick={() => void save()}>
            <Save size={12} />
          </Button>
        )}
        {!binaryMedia && (!mdFileMode || mdMode !== 'preview') && (
          <Button variant="ghost" size="sm" title={t('viewer.wrap')} aria-label={t('viewer.wrap')} aria-pressed={wrap} onClick={() => setWrap((v) => !v)} className={cn(wrap && 'bg-hover')}>
            <WrapText size={12} />
          </Button>
        )}
      </div>
      {!binaryMedia && (stale || noHead) && (
        <div className="flex shrink-0 items-center gap-2 border-b border-border bg-panel px-3 py-1 text-[11px] text-warn">
          <span className="flex-1">{stale ? t('viewer.changed') : t('viewer.noHead')}</span>
          {stale && (
            <Button variant="outline" size="sm" onClick={() => { setDirtyBoth(false); reload(); }}>
              {t('viewer.reload')}
            </Button>
          )}
        </div>
      )}
      <div ref={bodyRef} className="relative flex min-h-0 flex-1">
        <div
          ref={host}
          style={
            mdFileMode && mdMode === 'split' && showEditorPane
              ? { width: `${(mdSplitRatio * 100).toFixed(2)}%`, flexShrink: 0 }
              : undefined
          }
          className={cn(
            'min-h-0 overflow-auto [&_.cm-mergeView]:h-full [&_.cm-mergeView]:min-w-[560px]',
            mdFileMode && mdMode === 'split' ? 'relative h-full' : 'absolute inset-0',
            !showEditorPane && 'invisible pointer-events-none'
          )}
        />
        {mdFileMode && mdMode === 'split' && doc.state === 'ready' && (
          <div
            role="separator"
            aria-orientation="vertical"
            data-testid="md-split-divider"
            className="relative z-10 w-px shrink-0 cursor-col-resize bg-border hover:bg-accent/60"
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              const rect = bodyRef.current?.getBoundingClientRect();
              dividerStart.current = { x: e.clientX, startRatio: mdSplitRatio, width: rect?.width || 1 };
            }}
            onPointerMove={(e) => {
              const s = dividerStart.current;
              if (!s) return;
              const next = Math.min(0.8, Math.max(0.2, s.startRatio + (e.clientX - s.x) / s.width));
              setMdSplitRatio(next);
            }}
            onPointerUp={() => {
              dividerStart.current = undefined;
            }}
            onDoubleClick={() => setMdSplitRatio(0.5)}
          />
        )}
        {showMarkdownPane && (
          <div
            ref={previewScrollRef}
            data-testid="markdown-scroll"
            className={cn(
              'min-h-0 min-w-0 overflow-auto bg-bg',
              mdMode === 'split' ? 'relative h-full flex-1' : 'absolute inset-0 z-[1]'
            )}
          >
            <Suspense
              fallback={
                <div className="flex h-full items-center justify-center text-[12px] text-fg-muted">
                  {t('viewer.loading')}
                </div>
              }
            >
              <LazyMarkdownView sessionId={info.id} rel={path} text={liveText} scrollRef={previewScrollRef} />
            </Suspense>
          </div>
        )}
        {image && <ImageView key={rel} sessionId={info.id} rel={path} active />}
        {pdf && (
          <Suspense
            fallback={
              <div className="absolute inset-0 flex items-center justify-center text-[12px] text-fg-muted">
                {t('viewer.loading')}
              </div>
            }
          >
            <LazyPdfView key={rel} sessionId={info.id} rel={path} active />
          </Suspense>
        )}
        {unchanged && <div className="absolute inset-0 flex items-center justify-center text-[12px] text-fg-muted">{t('viewer.noChanges')}</div>}
        {!binaryMedia && doc.state === 'loading' && <div className="absolute inset-0 flex items-center justify-center text-[12px] text-fg-muted">{t('viewer.loading')}</div>}
        {!binaryMedia && doc.state === 'error' && <div className="absolute inset-0 flex items-center justify-center text-[12px] text-fg-muted">{errorText}</div>}
      </div>
    </div>
  );
}
