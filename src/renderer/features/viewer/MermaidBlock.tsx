import { AlertTriangle, Check, Copy } from 'lucide-react';
import { memo, useEffect, useId, useRef, useState } from 'react';
import { copyText } from '@/lib/clipboard';
import { useT } from '@/lib/i18n';

let mermaidLoader: Promise<typeof import('mermaid').default> | undefined;
const loadMermaid = () => (mermaidLoader ??= import('mermaid').then((m) => m.default));

// Mermaid uses global configuration and scratch DOM state during render; serialising calls prevents multi-diagram races.
let renderQueue: Promise<unknown> = Promise.resolve();
let configuredTheme: 'dark' | 'light' | undefined;

function currentTheme(): 'dark' | 'light' {
  return document.documentElement.dataset.theme === 'light' ? 'light' : 'dark';
}

function sanitizeSvg(svgMarkup: string): SVGSVGElement | null {
  const doc = new DOMParser().parseFromString(svgMarkup, 'image/svg+xml');
  const svg = doc.documentElement;
  if (!svg || svg.tagName.toLowerCase() !== 'svg' || doc.querySelector('parsererror')) return null;
  for (const el of svg.querySelectorAll('script')) el.remove();
  for (const el of [svg, ...svg.querySelectorAll('*')]) {
    for (const attr of [...el.attributes]) {
      const name = attr.name.toLowerCase();
      if (name.startsWith('on')) el.removeAttribute(attr.name);
      if ((name === 'href' || name === 'xlink:href') && /^\s*javascript:/i.test(attr.value)) {
        el.removeAttribute(attr.name);
      }
    }
  }
  return document.importNode(svg, true) as unknown as SVGSVGElement;
}

function renderDiagram(id: string, code: string, theme: 'dark' | 'light'): Promise<string> {
  const next = renderQueue.then(async () => {
    const mermaid = await loadMermaid();
    if (configuredTheme !== theme) {
      const dark = theme === 'dark';
      mermaid.initialize({
        startOnLoad: false,
        securityLevel: 'strict',
        theme: 'base',
        fontFamily: 'Roboto, "Arctri Thai", -apple-system, system-ui, sans-serif',
        themeVariables: dark
          ? {
              darkMode: true,
              background: '#121212',
              primaryColor: '#1e1e1e',
              primaryTextColor: '#ededed',
              primaryBorderColor: '#484848',
              lineColor: '#8e8e8e',
              secondaryColor: '#181818',
              secondaryTextColor: '#ededed',
              secondaryBorderColor: '#383838',
              tertiaryColor: '#1a1a1a',
              tertiaryTextColor: '#ededed',
              tertiaryBorderColor: '#383838',
              mainBkg: '#1e1e1e',
              nodeBorder: '#4a90e2',
              clusterBkg: '#161616',
              clusterBorder: '#383838',
              titleColor: '#ededed',
              edgeLabelBackground: '#121212',
              actorBkg: '#1e1e1e',
              actorBorder: '#4a90e2',
              actorTextColor: '#ededed',
              signalColor: '#ededed',
              noteBkgColor: '#222222',
              noteTextColor: '#ededed',
              noteBorderColor: '#484848'
            }
          : {
              darkMode: false,
              background: '#ffffff',
              primaryColor: '#f5f5f5',
              primaryTextColor: '#111111',
              primaryBorderColor: '#bdbdbd',
              lineColor: '#5a5a5a',
              secondaryColor: '#fafafa',
              secondaryTextColor: '#111111',
              secondaryBorderColor: '#cfcfcf',
              tertiaryColor: '#f0f0f0',
              tertiaryTextColor: '#111111',
              tertiaryBorderColor: '#cfcfcf',
              mainBkg: '#f5f5f5',
              nodeBorder: '#2b6cb0',
              clusterBkg: '#fafafa',
              clusterBorder: '#cfcfcf',
              titleColor: '#111111',
              edgeLabelBackground: '#ffffff',
              actorBkg: '#f5f5f5',
              actorBorder: '#2b6cb0',
              actorTextColor: '#111111',
              signalColor: '#111111',
              noteBkgColor: '#fffbea',
              noteTextColor: '#111111',
              noteBorderColor: '#d6a550'
            }
      });
      configuredTheme = theme;
    }
    try {
      const { svg } = await mermaid.render(id, code);
      return svg;
    } finally {
      document.getElementById(`d${id}`)?.remove();
      document.getElementById(id)?.remove();
    }
  });
  renderQueue = next.catch(() => undefined);
  return next;
}

export const MermaidBlock = memo(function MermaidBlock({ code }: { code: string }) {
  const t = useT();
  const rawId = useId().replace(/[^a-zA-Z0-9]/g, '');
  const hostRef = useRef<HTMLDivElement>(null);
  const seqRef = useRef(0);
  const [theme, setTheme] = useState<'dark' | 'light'>(currentTheme);
  const [hasSvg, setHasSvg] = useState(false);
  const [error, setError] = useState<string | undefined>();
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    const obs = new MutationObserver(() => setTheme(currentTheme()));
    obs.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
    return () => obs.disconnect();
  }, []);

  useEffect(() => {
    const trimmed = code.trim();
    if (!trimmed) {
      if (hostRef.current) hostRef.current.replaceChildren();
      setHasSvg(false);
      setError(undefined);
      return;
    }
    let cancelled = false;
    const renderId = `ad_mmd_${rawId}_${++seqRef.current}`;
    void renderDiagram(renderId, trimmed, theme).then(
      (svgMarkup) => {
        if (cancelled || !hostRef.current) return;
        const node = sanitizeSvg(svgMarkup);
        if (!node) {
          setError('Invalid SVG output');
          return;
        }
        node.style.maxWidth = '100%';
        node.style.height = 'auto';
        hostRef.current.replaceChildren(node);
        setHasSvg(true);
        setError(undefined);
      },
      (err: unknown) => {
        if (cancelled) return;
        const msg = err instanceof Error ? err.message : String(err);
        setError(msg.split('\n')[0] || t('viewer.mdMermaidError'));
      }
    );
    return () => {
      cancelled = true;
    };
  }, [code, theme, rawId, t]);

  const onCopy = () => {
    void copyText(code);
    setCopied(true);
    setTimeout(() => setCopied(false), 1400);
  };

  return (
    <div data-testid="mermaid-block" className="group relative my-4 overflow-hidden rounded-lg border border-border bg-panel">
      <button
        type="button"
        title={copied ? t('viewer.mdCopied') : t('viewer.mdCopyCode')}
        aria-label={copied ? t('viewer.mdCopied') : t('viewer.mdCopyCode')}
        onClick={onCopy}
        className="absolute right-2 top-2 z-10 inline-flex items-center gap-1 rounded border border-border bg-surface/90 px-1.5 py-0.5 text-[11px] text-fg-muted opacity-0 transition-opacity hover:bg-hover hover:text-fg group-hover:opacity-100 focus-visible:opacity-100"
      >
        {copied ? <Check size={11} className="text-ok" /> : <Copy size={11} />}
        <span>{copied ? t('viewer.mdCopied') : 'mermaid'}</span>
      </button>
      <div
        ref={hostRef}
        data-testid="mermaid-svg"
        className={hasSvg ? 'flex justify-center overflow-x-auto p-4' : 'hidden'}
      />
      {!hasSvg && !error && (
        <div className="flex items-center justify-center p-6 text-[12px] text-fg-muted">{t('viewer.loading')}</div>
      )}
      {error && (
        <div data-testid="mermaid-error" className="border-t border-border first:border-t-0">
          <div className="flex items-center gap-1.5 bg-surface px-3 py-1.5 text-[11px] text-warn">
            <AlertTriangle size={12} className="shrink-0" />
            <span className="truncate">{t('viewer.mdMermaidError')}: {error}</span>
          </div>
          {!hasSvg && (
            <pre className="m-0 overflow-x-auto p-3 font-mono text-[12px] text-fg-muted">{code}</pre>
          )}
        </div>
      )}
    </div>
  );
});
