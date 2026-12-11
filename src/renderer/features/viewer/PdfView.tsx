import {
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  ExternalLink,
  Maximize2,
  Minus,
  Plus,
  RotateCw,
  Search,
  X
} from 'lucide-react';
import {
  getDocument,
  GlobalWorkerOptions,
  PasswordException,
  RenderingCancelledException,
  setLayerDimensions,
  TextLayer,
  type PDFDocumentProxy,
  type PDFPageProxy
} from 'pdfjs-dist';
import PdfWorker from 'pdfjs-dist/build/pdf.worker.min.mjs?worker&inline';
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from 'react';
import { Button } from '@/components/ui/button';
import { api } from '@/lib/api';
import { cn } from '@/lib/cn';
import { useT } from '@/lib/i18n';
import './pdf.css';

let workerStarted = false;
function ensurePdfWorker(): void {
  if (workerStarted) return;
  workerStarted = true;
  GlobalWorkerOptions.workerPort = new PdfWorker({ name: 'arctri-pdf-worker' });
}

class IpcBinaryDataFactory {
  async fetch({ kind, filename }: { kind: string; filename: string }): Promise<Uint8Array> {
    const bucket = kind === 'cMapUrl' ? 'cmap' : kind === 'standardFontDataUrl' ? 'font' : 'wasm';
    const bytes = await api.files.pdfAsset(bucket, filename);
    if (!bytes) throw new Error(`Missing PDF asset ${bucket}/${filename}`);
    return bytes;
  }
}

function formatBytes(size: number): string {
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${Math.round(size / 1024)} KB`;
  return `${(size / (1024 * 1024)).toFixed(1)} MB`;
}

const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n));

interface SearchMatch {
  page: number;
  indexOnPage: number;
}

function highlightTextLayer(container: HTMLElement, query: string, activeIndexOnPage: number | undefined): void {
  const spans = [...container.querySelectorAll('span')].filter((s) => s.childElementCount === 0 || s.dataset.origText !== undefined);
  const needle = query.trim().toLowerCase();
  let seenOnPage = 0;

  for (const span of spans) {
    const orig = span.dataset.origText ?? span.textContent ?? '';
    if (span.dataset.origText === undefined) span.dataset.origText = orig;
    if (!needle) {
      if (span.childElementCount > 0) span.textContent = orig;
      continue;
    }
    const lower = orig.toLowerCase();
    let pos = lower.indexOf(needle);
    if (pos < 0) {
      if (span.childElementCount > 0) span.textContent = orig;
      continue;
    }
    const frag = document.createDocumentFragment();
    let cursor = 0;
    while (pos >= 0) {
      if (pos > cursor) frag.append(document.createTextNode(orig.slice(cursor, pos)));
      const mark = document.createElement('mark');
      const isCurrent = activeIndexOnPage !== undefined && seenOnPage === activeIndexOnPage;
      mark.className = isCurrent ? 'ad-pdf-match ad-pdf-match-active' : 'ad-pdf-match';
      mark.textContent = orig.slice(pos, pos + needle.length);
      frag.append(mark);
      seenOnPage++;
      cursor = pos + needle.length;
      pos = lower.indexOf(needle, cursor);
    }
    if (cursor < orig.length) frag.append(document.createTextNode(orig.slice(cursor)));
    span.replaceChildren(frag);
  }
}

function PdfPageCard({
  doc,
  pageNumber,
  scale,
  rotation,
  defaultSize,
  stageEl,
  searchQuery,
  activeMatchIndex
}: {
  doc: PDFDocumentProxy;
  pageNumber: number;
  scale: number;
  rotation: number;
  defaultSize: { w: number; h: number };
  stageEl: HTMLDivElement | null;
  searchQuery: string;
  activeMatchIndex: number | undefined;
}) {
  const cardRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const textRef = useRef<HTMLDivElement>(null);
  const [near, setNear] = useState(pageNumber <= 2);
  const [baseSize, setBaseSize] = useState<{ w: number; h: number } | undefined>();
  const [rendered, setRendered] = useState(false);

  useEffect(() => {
    const el = cardRef.current;
    if (!el || !stageEl) return;
    const obs = new IntersectionObserver(
      (entries) => {
        for (const e of entries) setNear(e.isIntersecting);
      },
      { root: stageEl, rootMargin: '520px 0px' }
    );
    obs.observe(el);
    return () => obs.disconnect();
  }, [stageEl]);

  useEffect(() => {
    if (!near) {
      setRendered(false);
      return;
    }
    let cancelled = false;
    let renderTask: ReturnType<PDFPageProxy['render']> | undefined;
    let textLayer: TextLayer | undefined;

    void (async () => {
      try {
        const page = await doc.getPage(pageNumber);
        if (cancelled) return;
        const unit = page.getViewport({ scale: 1, rotation: (page.rotate + rotation) % 360 });
        setBaseSize((prev) => (prev && prev.w === unit.width && prev.h === unit.height ? prev : { w: unit.width, h: unit.height }));

        const viewport = page.getViewport({ scale, rotation: (page.rotate + rotation) % 360 });
        const canvas = canvasRef.current;
        const textContainer = textRef.current;
        if (!canvas || !textContainer) return;

        const dpr = Math.min(window.devicePixelRatio || 1, 2.5);
        const cssW = Math.max(1, Math.floor(viewport.width));
        const cssH = Math.max(1, Math.floor(viewport.height));
        canvas.width = Math.max(1, Math.floor(viewport.width * dpr));
        canvas.height = Math.max(1, Math.floor(viewport.height * dpr));
        canvas.style.width = `${cssW}px`;
        canvas.style.height = `${cssH}px`;

        renderTask = page.render({
          canvas,
          viewport,
          ...(dpr !== 1 ? { transform: [dpr, 0, 0, dpr, 0, 0] } : {})
        });
        await renderTask.promise;
        if (cancelled) return;

        textContainer.replaceChildren();
        setLayerDimensions(textContainer, viewport);
        const textContent = await page.getTextContent();
        if (cancelled) return;
        textLayer = new TextLayer({
          textContentSource: textContent,
          container: textContainer,
          viewport
        });
        await textLayer.render();
        if (cancelled) return;
        if (searchQuery.trim()) highlightTextLayer(textContainer, searchQuery, activeMatchIndex);
        setRendered(true);
      } catch (err) {
        if (err instanceof RenderingCancelledException || (err as { name?: string })?.name === 'AbortException') return;
      }
    })();

    return () => {
      cancelled = true;
      renderTask?.cancel();
      textLayer?.cancel();
    };
  }, [doc, pageNumber, scale, rotation, near]);

  useEffect(() => {
    if (!rendered || !textRef.current) return;
    highlightTextLayer(textRef.current, searchQuery, activeMatchIndex);
    if (activeMatchIndex !== undefined) {
      const mark = textRef.current.querySelector('mark.ad-pdf-match-active');
      mark?.scrollIntoView({ behavior: 'smooth', block: 'center' });
    }
  }, [rendered, searchQuery, activeMatchIndex]);

  const raw = baseSize ?? (rotation % 180 === 0 ? defaultSize : { w: defaultSize.h, h: defaultSize.w });
  const width = Math.max(1, Math.floor(raw.w * scale));
  const height = Math.max(1, Math.floor(raw.h * scale));

  return (
    <div
      ref={cardRef}
      data-page={pageNumber}
      data-testid={`pdf-page-${pageNumber}`}
      className="ad-pdf-page"
      style={{ width, height, '--total-scale-factor': String(scale) } as CSSProperties}
    >
      {near && (
        <>
          <canvas ref={canvasRef} />
          <div ref={textRef} data-testid="pdf-text-layer" className="textLayer" />
        </>
      )}
    </div>
  );
}

type PdfLoadState =
  | { state: 'loading' }
  | { state: 'error'; kind: 'too-large' | 'not-found' | 'password' | 'failed' }
  | { state: 'ready'; doc: PDFDocumentProxy; size: number; mtimeMs: number; firstPageSize: { w: number; h: number } };

export function PdfView({ sessionId, rel, active }: { sessionId: string; rel: string; active: boolean }) {
  const t = useT();
  const [pdf, setPdf] = useState<PdfLoadState>({ state: 'loading' });
  const [nonce, setNonce] = useState(0);
  const [currentPage, setCurrentPage] = useState(1);
  const [pageDraft, setPageDraft] = useState('1');
  const [fitWidth, setFitWidth] = useState(true);
  const [manualScale, setManualScale] = useState(1);
  const [rotation, setRotation] = useState(0);
  const [stageWidth, setStageWidth] = useState(0);
  const [stageEl, setStageEl] = useState<HTMLDivElement | null>(null);

  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [matches, setMatches] = useState<SearchMatch[]>([]);
  const [activeMatch, setActiveMatch] = useState(0);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const pageTextsRef = useRef<Map<number, string>>(new Map());
  /** Modification time of the bytes last read, whether or not they could be rendered. */
  const readMtime = useRef(0);

  // Measure the scroll stage width for Fit Width scaling
  useEffect(() => {
    if (!stageEl) return;
    setStageWidth(stageEl.clientWidth);
    const ro = new ResizeObserver(() => setStageWidth(stageEl.clientWidth));
    ro.observe(stageEl);
    return () => ro.disconnect();
  }, [stageEl]);

  // Load PDF bytes from main process and parse with PDF.js worker
  useEffect(() => {
    let dead = false;
    let loadingTask: ReturnType<typeof getDocument> | undefined;
    pageTextsRef.current.clear();

    void (async () => {
      const r = await api.files.readPdf(sessionId, rel);
      if (dead) return;
      if (!r.ok) {
        setPdf({
          state: 'error',
          kind: r.error === 'too-large' ? 'too-large' : r.error === 'not-found' ? 'not-found' : 'failed'
        });
        return;
      }
      readMtime.current = r.mtimeMs;
      try {
        ensurePdfWorker();
        // PDF.js transfers ownership of the TypedArray buffer to the worker, so pass an independent copy.
        const bytes = new Uint8Array(r.data.byteLength);
        bytes.set(r.data);
        loadingTask = getDocument({
          data: bytes,
          useWorkerFetch: false,
          // otherwise PDF.js also points a CSS @font-face at standardFontDataUrl, which the CSP blocks
          useSystemFonts: false,
          cMapUrl: 'ipc://cmap/',
          cMapPacked: true,
          standardFontDataUrl: 'ipc://font/',
          wasmUrl: 'ipc://wasm/',
          BinaryDataFactory: IpcBinaryDataFactory,
          disableWorkerRendering: true
        });
        const doc = await loadingTask.promise;
        if (dead) return;
        const first = await doc.getPage(1);
        const vp = first.getViewport({ scale: 1 });
        if (dead) return;
        setPdf({
          state: 'ready',
          doc,
          size: r.size,
          mtimeMs: r.mtimeMs,
          firstPageSize: { w: vp.width, h: vp.height }
        });
        setCurrentPage((p) => clamp(p, 1, doc.numPages));
      } catch (err) {
        if (dead) return;
        const isPw = err instanceof PasswordException || (err as { name?: string })?.name === 'PasswordException';
        setPdf({ state: 'error', kind: isPw ? 'password' : 'failed' });
      }
    })();

    return () => {
      dead = true;
      // destroying the loading task also releases the document it produced
      void loadingTask?.destroy();
    };
  }, [sessionId, rel, nonce]);

  // Auto-reload when the PDF changes on disk (e.g. regenerated by Typst, LaTeX or an agent). Also after a failed
  // load: the file may have been read while it was still being written.
  useEffect(() => {
    if (!active || pdf.state === 'loading') return;
    const timer = setInterval(() => {
      void api.files.stat(sessionId, rel).then(
        (s) => s && s.mtimeMs !== readMtime.current && setNonce((n) => n + 1),
        () => undefined
      );
    }, 1500);
    return () => clearInterval(timer);
  }, [sessionId, rel, active, pdf.state]);

  const effectiveScale = useMemo(() => {
    if (pdf.state !== 'ready') return 1;
    if (!fitWidth) return manualScale;
    const baseW = rotation % 180 === 0 ? pdf.firstPageSize.w : pdf.firstPageSize.h;
    if (!stageWidth || !baseW) return 1;
    return clamp((stageWidth - 40) / baseW, 0.25, 2.5);
  }, [pdf, fitWidth, manualScale, stageWidth, rotation]);

  useEffect(() => {
    setPageDraft(String(currentPage));
  }, [currentPage]);

  const jumpToPage = useCallback(
    (target: number) => {
      if (pdf.state !== 'ready') return;
      const n = clamp(target, 1, pdf.doc.numPages);
      setCurrentPage(n);
      setPageDraft(String(n));
      const el = stageEl?.querySelector<HTMLElement>(`[data-page="${n}"]`);
      el?.scrollIntoView({ behavior: 'auto', block: 'start' });
    },
    [pdf, stageEl]
  );

  // Track current visible page while scrolling
  const onScroll = () => {
    if (!stageEl || pdf.state !== 'ready') return;
    const mid = stageEl.scrollTop + stageEl.clientHeight * 0.35;
    const cards = stageEl.querySelectorAll<HTMLElement>('[data-page]');
    let best = 1;
    for (const card of cards) {
      const n = Number(card.dataset.page);
      if (card.offsetTop <= mid) best = n;
      else break;
    }
    if (best !== currentPage) setCurrentPage(best);
  };

  // Ctrl/Cmd + wheel zooms smoothly inside the PDF viewport
  useEffect(() => {
    if (!stageEl) return;
    const onWheel = (e: WheelEvent) => {
      if (!(e.ctrlKey || e.metaKey)) return;
      e.preventDefault();
      const factor = e.deltaY < 0 ? 1.12 : 1 / 1.12;
      setFitWidth(false);
      setManualScale((prev) => clamp(Number(((fitWidth ? effectiveScale : prev) * factor).toFixed(3)), 0.25, 4));
    };
    stageEl.addEventListener('wheel', onWheel, { passive: false });
    return () => stageEl.removeEventListener('wheel', onWheel);
  }, [stageEl, fitWidth, effectiveScale]);

  // Search across all pages
  useEffect(() => {
    if (pdf.state !== 'ready') return;
    const needle = searchQuery.trim().toLowerCase();
    if (!needle) {
      setMatches([]);
      setActiveMatch(0);
      return;
    }
    let cancelled = false;
    const doc = pdf.doc;
    const timer = setTimeout(() => {
      void (async () => {
        const found: SearchMatch[] = [];
        for (let p = 1; p <= doc.numPages; p++) {
          let pageStr = pageTextsRef.current.get(p);
          if (pageStr === undefined) {
            const page = await doc.getPage(p);
            if (cancelled) return;
            const tc = await page.getTextContent();
            if (cancelled) return;
            // Join items individually with a delimiter so matches count per-span accurately like highlightTextLayer
            pageStr = tc.items
              .map((it) => ('str' in it ? it.str : ''))
              .join('\u0000')
              .toLowerCase();
            pageTextsRef.current.set(p, pageStr);
          }
          let occ = 0;
          for (const segment of pageStr.split('\u0000')) {
            let pos = segment.indexOf(needle);
            while (pos >= 0) {
              found.push({ page: p, indexOnPage: occ++ });
              pos = segment.indexOf(needle, pos + needle.length);
            }
          }
        }
        if (cancelled) return;
        setMatches(found);
        setActiveMatch(0);
        if (found[0]) jumpToPage(found[0].page);
      })();
    }, 150);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [pdf, searchQuery, jumpToPage]);

  const stepMatch = (dir: 1 | -1) => {
    if (matches.length === 0) return;
    const next = (activeMatch + dir + matches.length) % matches.length;
    setActiveMatch(next);
    const target = matches[next];
    if (target) jumpToPage(target.page);
  };

  const adjustZoom = (delta: number) => {
    const next = clamp(Math.round((effectiveScale + delta) * 20) / 20, 0.25, 4);
    setFitWidth(false);
    setManualScale(next);
  };

  if (pdf.state === 'loading') {
    return (
      <div data-testid="pdf-loading" className="absolute inset-0 flex items-center justify-center text-[12px] text-fg-muted">
        {t('viewer.loading')}
      </div>
    );
  }

  if (pdf.state === 'error') {
    const msgKey =
      pdf.kind === 'too-large'
        ? 'viewer.tooLarge'
        : pdf.kind === 'not-found'
          ? 'viewer.notFound'
          : pdf.kind === 'password'
            ? 'viewer.pdfPassword'
            : 'viewer.pdfFailed';
    return (
      <div data-testid="pdf-error" className="absolute inset-0 flex flex-col items-center justify-center gap-3 p-6 text-center text-[12px] text-fg-muted">
        <span>{t(msgKey)}</span>
        {pdf.kind !== 'not-found' && (
          <Button variant="outline" size="sm" onClick={() => void api.files.openExternal(sessionId, rel)}>
            <ExternalLink size={12} />
            {t('viewer.openExternal')}
          </Button>
        )}
      </div>
    );
  }

  const numPages = pdf.doc.numPages;
  const pages = Array.from({ length: numPages }, (_, i) => i + 1);
  const currentMatchObj = matches[activeMatch];

  return (
    <div
      data-testid="pdf-view"
      tabIndex={-1}
      onKeyDown={(e) => {
        if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'f') {
          e.preventDefault();
          setSearchOpen(true);
          requestAnimationFrame(() => searchInputRef.current?.focus());
        }
      }}
      className="absolute inset-0 flex flex-col bg-bg outline-none"
    >
      {/* PDF control strip */}
      {/* wraps rather than clips: a split pane can be far narrower than the window */}
      <div className="@container flex min-h-8 shrink-0 flex-wrap items-center gap-x-0.5 gap-y-1 border-b border-border bg-panel px-2 py-0.5 text-[12px]">
        <Button
          variant="ghost"
          size="sm"
          data-testid="pdf-prev-page"
          disabled={currentPage <= 1}
          title={t('viewer.pdfPrevPage')}
          aria-label={t('viewer.pdfPrevPage')}
          onClick={() => jumpToPage(currentPage - 1)}
        >
          <ChevronLeft size={13} />
        </Button>
        <input
          data-testid="pdf-page-input"
          value={pageDraft}
          aria-label={t('viewer.pdfPage')}
          onChange={(e) => setPageDraft(e.currentTarget.value)}
          onBlur={() => setPageDraft(String(currentPage))}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              const parsed = Number.parseInt(pageDraft, 10);
              if (Number.isFinite(parsed)) jumpToPage(parsed);
              e.currentTarget.blur();
            }
          }}
          className="h-5 w-10 rounded border border-border bg-bg text-center font-mono text-[11.5px] text-fg outline-none focus:border-accent/60"
        />
        <span data-testid="pdf-page-count" className="whitespace-nowrap font-mono text-[11.5px] text-fg-muted">
          / {numPages}
        </span>
        <Button
          variant="ghost"
          size="sm"
          data-testid="pdf-next-page"
          disabled={currentPage >= numPages}
          title={t('viewer.pdfNextPage')}
          aria-label={t('viewer.pdfNextPage')}
          onClick={() => jumpToPage(currentPage + 1)}
        >
          <ChevronRight size={13} />
        </Button>

        <span className="mx-1 h-3.5 w-px bg-border" />

        <Button
          variant="ghost"
          size="sm"
          data-testid="pdf-zoom-out"
          disabled={effectiveScale <= 0.26}
          title={t('viewer.pdfZoomOut')}
          aria-label={t('viewer.pdfZoomOut')}
          onClick={() => adjustZoom(-0.2)}
        >
          <Minus size={12} />
        </Button>
        <span data-testid="pdf-zoom-label" className="min-w-[44px] text-center font-mono text-[11.5px] text-fg">
          {Math.round(effectiveScale * 100)}%
        </span>
        <Button
          variant="ghost"
          size="sm"
          data-testid="pdf-zoom-in"
          disabled={effectiveScale >= 3.99}
          title={t('viewer.pdfZoomIn')}
          aria-label={t('viewer.pdfZoomIn')}
          onClick={() => adjustZoom(0.2)}
        >
          <Plus size={12} />
        </Button>
        <Button
          variant="ghost"
          size="sm"
          data-testid="pdf-fit-width"
          aria-pressed={fitWidth}
          title={t('viewer.pdfFitWidth')}
          aria-label={t('viewer.pdfFitWidth')}
          onClick={() => setFitWidth(true)}
          className={cn(fitWidth && 'bg-hover text-fg')}
        >
          <Maximize2 size={12} />
          <span className="hidden whitespace-nowrap @[34rem]:inline">{t('viewer.pdfFitWidth')}</span>
        </Button>

        <Button
          variant="ghost"
          size="sm"
          data-testid="pdf-rotate"
          title={t('viewer.pdfRotate')}
          aria-label={t('viewer.pdfRotate')}
          onClick={() => setRotation((r) => (r + 90) % 360)}
        >
          <RotateCw size={12} />
        </Button>

        <div className="flex-1" />

        {searchOpen ? (
          <div className="ml-auto flex items-center gap-0.5">
            <input
              ref={searchInputRef}
              data-testid="pdf-search-input"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  e.preventDefault();
                  stepMatch(e.shiftKey ? -1 : 1);
                } else if (e.key === 'Escape') {
                  e.preventDefault();
                  e.stopPropagation();
                  setSearchOpen(false);
                  setSearchQuery('');
                }
              }}
              placeholder={t('viewer.pdfSearchPlaceholder')}
              aria-label={t('viewer.pdfSearch')}
              className="h-6 w-36 rounded border border-border bg-bg px-2 text-[11.5px] text-fg outline-none focus:border-accent/60 @[34rem]:w-44"
            />
            {searchQuery.trim() && (
              <span data-testid="pdf-search-status" className="px-1 font-mono text-[11px] text-fg-muted">
                {matches.length === 0 ? t('viewer.pdfNoMatches') : `${activeMatch + 1}/${matches.length}`}
              </span>
            )}
            <Button variant="ghost" size="sm" aria-label={t('viewer.pdfPrevMatch')} disabled={matches.length === 0} onClick={() => stepMatch(-1)}>
              <ChevronUp size={12} />
            </Button>
            <Button variant="ghost" size="sm" aria-label={t('viewer.pdfNextMatch')} disabled={matches.length === 0} onClick={() => stepMatch(1)}>
              <ChevronDown size={12} />
            </Button>
            <Button
              variant="ghost"
              size="sm"
              aria-label={t('common.close')}
              onClick={() => {
                setSearchOpen(false);
                setSearchQuery('');
              }}
            >
              <X size={12} />
            </Button>
          </div>
        ) : (
          <Button
            variant="ghost"
            size="sm"
            data-testid="pdf-search-toggle"
            title={t('viewer.pdfSearch')}
            aria-label={t('viewer.pdfSearch')}
            onClick={() => {
              setSearchOpen(true);
              requestAnimationFrame(() => searchInputRef.current?.focus());
            }}
          >
            <Search size={12} />
          </Button>
        )}

        <Button
          variant="ghost"
          size="sm"
          data-testid="pdf-open-external"
          title={t('viewer.openExternalHint')}
          aria-label={t('viewer.openExternal')}
          onClick={() => void api.files.openExternal(sessionId, rel)}
        >
          <ExternalLink size={12} />
        </Button>
      </div>

      {/* Scrollable page stage */}
      <div
        ref={setStageEl}
        data-testid="pdf-stage"
        onScroll={onScroll}
        className="ad-pdf-stage flex min-h-0 flex-1 flex-col items-center gap-4 overflow-auto p-4"
      >
        {pages.map((p) => (
          <PdfPageCard
            key={p}
            doc={pdf.doc}
            pageNumber={p}
            scale={effectiveScale}
            rotation={rotation}
            defaultSize={pdf.firstPageSize}
            stageEl={stageEl}
            searchQuery={searchOpen ? searchQuery : ''}
            activeMatchIndex={currentMatchObj?.page === p ? currentMatchObj.indexOnPage : undefined}
          />
        ))}
      </div>

      {/* Footer status bar matching ImageView */}
      <div data-testid="pdf-footer" className="shrink-0 border-t border-border bg-panel px-3 py-1 text-[11px] text-fg-muted">
        {numPages === 1 ? t('viewer.pdfPageOne') : t('viewer.pdfPages', { n: numPages })} · {formatBytes(pdf.size)}
      </div>
    </div>
  );
}
