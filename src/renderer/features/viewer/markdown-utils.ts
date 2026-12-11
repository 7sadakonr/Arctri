export interface FrontmatterEntry {
  key: string;
  value: string;
}

export interface HeadingItem {
  level: number;
  text: string;
  id: string;
}

const FRONTMATTER_LIMIT = 8192;

/**
 * Extracts a leading YAML frontmatter block (`--- ... ---`) only when every top-level line inside it looks like
 * YAML (`key: value`, list item, or comment), so a document starting with a Markdown horizontal rule is left untouched.
 */
export function parseFrontmatter(src: string): { meta: FrontmatterEntry[]; body: string } {
  if (!src.startsWith('---\n') && !src.startsWith('---\r\n')) return { meta: [], body: src };
  const head = src.slice(0, FRONTMATTER_LIMIT);
  const match = /^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/.exec(head);
  if (!match) return { meta: [], body: src };
  const block = match[1] ?? '';
  const lines = block.split(/\r?\n/);
  const meta: FrontmatterEntry[] = [];
  let currentKey: string | undefined;
  let listItems: string[] = [];

  const flushList = () => {
    if (currentKey && listItems.length > 0) {
      meta.push({ key: currentKey, value: listItems.join(', ') });
    }
    currentKey = undefined;
    listItems = [];
  };

  for (const raw of lines) {
    const trimmed = raw.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;
    if (/^\s+-\s+/.test(raw) && currentKey) {
      listItems.push(unquote(raw.replace(/^\s+-\s+/, '').trim()));
      continue;
    }
    if (/^\s+/.test(raw) && currentKey) continue;
    flushList();
    const kv = /^([A-Za-z0-9_.-]+)\s*:\s*(.*)$/.exec(raw);
    if (!kv) return { meta: [], body: src };
    const key = kv[1]!;
    const val = kv[2]!.trim();
    if (!val) {
      currentKey = key;
    } else {
      meta.push({ key, value: formatScalar(val) });
    }
  }
  flushList();
  if (meta.length === 0) return { meta: [], body: src };
  return { meta, body: src.slice(match[0].length) };
}

function unquote(s: string): string {
  if ((s.startsWith('"') && s.endsWith('"')) || (s.startsWith("'") && s.endsWith("'"))) {
    return s.slice(1, -1);
  }
  return s;
}

function formatScalar(s: string): string {
  if (s.startsWith('[') && s.endsWith(']')) {
    return s
      .slice(1, -1)
      .split(',')
      .map((x) => unquote(x.trim()))
      .filter(Boolean)
      .join(', ');
  }
  return unquote(s);
}

/** Deterministic slug supporting Unicode/Thai letters and combining marks. */
export function slugifyHeading(text: string): string {
  const slug = text
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{M}\p{N}\s-]/gu, '')
    .replace(/[\s_-]+/g, '-')
    .replace(/^-+|-+$/g, '');
  return slug || 'section';
}

export function createSlugger(): (text: string) => string {
  const seen = new Map<string, number>();
  return (text: string) => {
    const base = slugifyHeading(text);
    const count = seen.get(base) ?? 0;
    seen.set(base, count + 1);
    return count === 0 ? base : `${base}-${count}`;
  };
}

function stripInlineMarkdown(s: string): string {
  return s
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/`([^`]+)`/g, '$1')
    .replace(/(\*\*|__)(.*?)\1/g, '$2')
    .replace(/(\*|_)(.*?)\1/g, '$2')
    .replace(/~~(.*?)~~/g, '$1')
    .replace(/<[^>]+>/g, '')
    .trim();
}

/** Headings outside fenced code blocks, with the exact same IDs rendered in MarkdownView. */
export function extractHeadings(src: string): HeadingItem[] {
  const { body } = parseFrontmatter(src);
  const slug = createSlugger();
  const out: HeadingItem[] = [];
  let fence: string | undefined;
  for (const line of body.split(/\r?\n/)) {
    const f = /^\s*(`{3,}|~{3,})/.exec(line);
    if (f) {
      const ch = f[1]![0]!;
      if (!fence) fence = f[1]!;
      else if (fence[0] === ch && f[1]!.length >= fence.length) fence = undefined;
      continue;
    }
    if (fence) continue;
    const h = /^(#{1,6})\s+(.+?)\s*#*\s*$/.exec(line);
    if (!h) continue;
    const text = stripInlineMarkdown(h[2]!);
    if (!text) continue;
    out.push({ level: h[1]!.length, text, id: slug(text) });
  }
  return out;
}

const EXTERNAL_SCHEME = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;

/**
 * Resolves a relative link or image path from `currentFileRel` inside the session root.
 * Returns undefined if the link is external, anchor-only, or attempts to escape above the root.
 */
export function resolveRelativePath(
  currentFileRel: string,
  rawHref: string
): { rel: string; anchor?: string } | undefined {
  const trimmed = rawHref.trim();
  if (!trimmed || trimmed.startsWith('#') || trimmed.startsWith('//') || EXTERNAL_SCHEME.test(trimmed)) {
    return undefined;
  }
  const hashIdx = trimmed.indexOf('#');
  const beforeHash = hashIdx >= 0 ? trimmed.slice(0, hashIdx) : trimmed;
  const anchor = hashIdx >= 0 ? trimmed.slice(hashIdx + 1) : undefined;
  const pathPart = (beforeHash.split('?', 1)[0] ?? '').trim();
  if (!pathPart) return undefined;

  let decoded = pathPart;
  try {
    decoded = decodeURIComponent(pathPart);
  } catch {
    /* keep raw when percent-encoding is malformed */
  }
  const norm = decoded.replace(/\\/g, '/');
  const baseParts = norm.startsWith('/')
    ? []
    : currentFileRel.replace(/\\/g, '/').split('/').slice(0, -1).filter(Boolean);

  const stack = [...baseParts];
  for (const seg of norm.split('/')) {
    if (!seg || seg === '.') continue;
    if (seg === '..') {
      if (stack.length === 0) return undefined; // escapes root
      stack.pop();
    } else {
      stack.push(seg);
    }
  }
  if (stack.length === 0) return undefined;
  return { rel: stack.join('/'), ...(anchor ? { anchor } : {}) };
}
