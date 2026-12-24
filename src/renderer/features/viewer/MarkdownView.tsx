import { Check, Copy, ExternalLink, Image as ImageIcon } from 'lucide-react';
import { isValidElement, useEffect, useMemo, useRef, useState, type ReactElement, type ReactNode, type RefObject } from 'react';
import ReactMarkdown, { type Components } from 'react-markdown';
import rehypeHighlight from 'rehype-highlight';
import rehypeKatex from 'rehype-katex';
import remarkFrontmatter from 'remark-frontmatter';
import remarkGfm from 'remark-gfm';
import remarkMath from 'remark-math';
import { api } from '@/lib/api';
import { copyText } from '@/lib/clipboard';
import { useT } from '@/lib/i18n';
import { useLayout } from '@/stores/layout';
import { imageMimeOf } from './file-kind';
import { createSlugger, parseFrontmatter, resolveRelativePath } from './markdown-utils';
import { MermaidBlock } from './MermaidBlock';
import './markdown.css';

function nodeText(node: ReactNode): string {
  if (node === null || node === undefined || typeof node === 'boolean') return '';
  if (typeof node === 'string' || typeof node === 'number') return String(node);
  if (Array.isArray(node)) return node.map(nodeText).join('');
  if (isValidElement<{ children?: ReactNode }>(node)) return nodeText(node.props.children);
  return '';
}

function CodeBlockCard({ lang, raw, children }: { lang: string; raw: string; children: ReactNode }) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  const onCopy = () => {
    void copyText(raw.replace(/\n$/, ''));
    setCopied(true);
    setTimeout(() => setCopied(false), 1400);
  };
  return (
    <div data-testid="md-code-block" className="ad-md-codecard">
      <div className="ad-md-codehead">
        <span className="font-mono text-[11px] text-fg-muted">{lang || 'text'}</span>
        <button
          type="button"
          data-testid="md-copy-code"
          title={copied ? t('viewer.mdCopied') : t('viewer.mdCopyCode')}
          aria-label={copied ? t('viewer.mdCopied') : t('viewer.mdCopyCode')}
          onClick={onCopy}
          className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-fg-muted hover:bg-hover hover:text-fg"
        >
          {copied ? <Check size={11} className="text-ok" /> : <Copy size={11} />}
          <span>{copied ? t('viewer.mdCopied') : t('viewer.mdCopyCode')}</span>
        </button>
      </div>
      <pre className="ad-md-pre">
        <code className={lang ? `hljs language-${lang}` : 'hljs'}>{children}</code>
      </pre>
    </div>
  );
}

function MarkdownImage({
  sessionId,
  currentRel,
  src,
  alt
}: {
  sessionId: string;
  currentRel: string;
  src?: string | undefined;
  alt?: string | undefined;
}) {
  const t = useT();
  const [dataUrl, setDataUrl] = useState<string | null | undefined>(() =>
    src?.startsWith('data:') ? src : undefined
  );

  const isRemote = !!src && /^https?:\/\//i.test(src);
  const resolved = useMemo(
    () => (src && !src.startsWith('data:') && !isRemote ? resolveRelativePath(currentRel, src) : undefined),
    [currentRel, src, isRemote]
  );

  useEffect(() => {
    if (!src) return;
    if (src.startsWith('data:')) {
      setDataUrl(src);
      return;
    }
    if (!resolved) {
      setDataUrl(null);
      return;
    }
    let dead = false;
    setDataUrl(undefined);
    void api.files.readImage(sessionId, resolved.rel).then(
      (r) => {
        if (dead) return;
        if (!r.ok) {
          setDataUrl(null);
          return;
        }
        const mime = imageMimeOf(resolved.rel) ?? 'image/png';
        setDataUrl(`data:${mime};base64,${r.base64}`);
      },
      () => !dead && setDataUrl(null)
    );
    return () => {
      dead = true;
    };
  }, [sessionId, src, resolved]);

  if (!src) return null;
  if (isRemote) {
    return (
      <button
        type="button"
        onClick={() => void api.app.openExternal(src)}
        title={src}
        className="my-1 inline-flex max-w-full items-center gap-1.5 rounded border border-border bg-panel px-2.5 py-1 text-[12px] text-fg-muted hover:bg-hover hover:text-fg"
      >
        <ImageIcon size={13} className="shrink-0" />
        <span className="truncate">{alt || t('viewer.mdExternalImage')}</span>
        <ExternalLink size={11} className="shrink-0 opacity-70" />
      </button>
    );
  }
  if (dataUrl === undefined) {
    return (
      <span className="my-1 inline-flex items-center gap-1.5 rounded border border-border bg-panel px-2.5 py-1 text-[11px] text-fg-muted">
        {t('viewer.loading')}
      </span>
    );
  }
  if (dataUrl === null) {
    return (
      <span className="my-1 inline-flex items-center gap-1.5 rounded border border-border bg-panel px-2.5 py-1 text-[11px] text-fg-muted">
        <ImageIcon size={12} className="shrink-0" />
        <span>{alt || src}</span>
      </span>
    );
  }
  return <img src={dataUrl} alt={alt ?? ''} className="ad-md-img" />;
}

const REMARK_PLUGINS = [remarkGfm, remarkMath, remarkFrontmatter];
const REHYPE_PLUGINS: NonNullable<Parameters<typeof ReactMarkdown>[0]['rehypePlugins']> = [
  rehypeKatex,
  [rehypeHighlight, { plainText: ['mermaid'] }]
];

export function MarkdownView({
  sessionId,
  rel,
  text,
  scrollRef
}: {
  sessionId: string;
  rel: string;
  text: string;
  scrollRef?: RefObject<HTMLDivElement | null> | undefined;
}) {
  const t = useT();
  const { meta, body } = useMemo(() => parseFrontmatter(text), [text]);
  const isEmpty = meta.length === 0 && body.trim().length === 0;

  // Fresh slugger on every render pass so heading IDs match `extractHeadings(text)` 1:1. It is read through a ref because the
  // components below are made once: new component functions on every render would make React rebuild every heading, image and
  // diagram below (a Mermaid diagram would blink back to "loading" each time the viewer re-rendered).
  const slugRef = useRef(createSlugger());
  slugRef.current = createSlugger();
  const scrollRefRef = useRef(scrollRef);
  scrollRefRef.current = scrollRef;
  const makeHeading = (Tag: 'h1' | 'h2' | 'h3' | 'h4' | 'h5' | 'h6') =>
    function Heading({ children }: { children?: ReactNode }) {
      const id = slugRef.current(nodeText(children));
      return (
        <Tag id={id} data-heading-id={id}>
          {children}
        </Tag>
      );
    };

  const scrollToAnchor = (rawAnchor: string) => {
    let target = rawAnchor;
    try {
      target = decodeURIComponent(rawAnchor);
    } catch {
      /* keep raw */
    }
    const root = scrollRefRef.current?.current ?? document;
    const escaped = typeof CSS !== 'undefined' && CSS.escape ? CSS.escape(target) : target.replace(/"/g, '\\"');
    const el =
      root.querySelector(`#${escaped}`) ??
      root.querySelector(`[data-heading-id="${escaped}"]`);
    el?.scrollIntoView({ behavior: 'smooth', block: 'start' });
  };

  const components: Components = useMemo(() => ({
    h1: makeHeading('h1'),
    h2: makeHeading('h2'),
    h3: makeHeading('h3'),
    h4: makeHeading('h4'),
    h5: makeHeading('h5'),
    h6: makeHeading('h6'),
    pre({ children }) {
      const child = Array.isArray(children) ? children[0] : children;
      if (isValidElement<{ className?: string; children?: ReactNode }>(child)) {
        const cls = child.props.className ?? '';
        const langMatch = /language-([A-Za-z0-9_+-]+)/.exec(cls);
        const lang = langMatch?.[1]?.toLowerCase() ?? '';
        const raw = nodeText(child.props.children);
        if (lang === 'mermaid') return <MermaidBlock code={raw} />;
        return (
          <CodeBlockCard lang={lang} raw={raw}>
            {(child as ReactElement<{ children?: ReactNode }>).props.children}
          </CodeBlockCard>
        );
      }
      const raw = nodeText(children);
      return <CodeBlockCard lang="" raw={raw}>{children}</CodeBlockCard>;
    },
    code({ className, children, ...rest }) {
      return (
        <code className={className ? `ad-md-inline-code ${className}` : 'ad-md-inline-code'} {...rest}>
          {children}
        </code>
      );
    },
    table({ children }) {
      return (
        <div className="ad-md-table-wrap">
          <table>{children}</table>
        </div>
      );
    },
    img({ src, alt }) {
      return <MarkdownImage sessionId={sessionId} currentRel={rel} src={src} alt={alt} />;
    },
    a({ href, children }) {
      return (
        <a
          href={href ?? '#'}
          title={href}
          onClick={(e) => {
            e.preventDefault();
            if (!href) return;
            if (href.startsWith('#')) {
              scrollToAnchor(href.slice(1));
              return;
            }
            if (/^(https?:|mailto:)/i.test(href)) {
              void api.app.openExternal(href);
              return;
            }
            const resolved = resolveRelativePath(rel, href);
            if (resolved) {
              useLayout.getState().openFile({ sessionId, rel: resolved.rel, mode: 'file' });
            }
          }}
        >
          {children}
        </a>
      );
    }
  }), [sessionId, rel]);

  const rendered = useMemo(
    () => (
      <ReactMarkdown remarkPlugins={REMARK_PLUGINS} rehypePlugins={REHYPE_PLUGINS} components={components}>
        {body}
      </ReactMarkdown>
    ),
    [body, components]
  );

  if (isEmpty) {
    return (
      <div data-testid="markdown-view" className="flex h-full items-center justify-center p-6 text-center text-[12px] text-fg-muted">
        {t('viewer.mdEmpty')}
      </div>
    );
  }

  return (
    <div data-testid="markdown-view" className="ad-markdown select-text">
      {meta.length > 0 && (
        <div data-testid="md-frontmatter" className="ad-md-frontmatter">
          {meta.map((entry) => (
            <span key={entry.key} className="ad-md-fm-chip">
              <span className="text-fg-muted">{entry.key}</span>
              <span className="text-fg">{entry.value}</span>
            </span>
          ))}
        </div>
      )}
      {rendered}
    </div>
  );
}
