const IMAGE_MIME: Record<string, string> = {
  png: 'image/png',
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  gif: 'image/gif',
  webp: 'image/webp',
  bmp: 'image/bmp',
  ico: 'image/x-icon',
  svg: 'image/svg+xml',
  avif: 'image/avif'
};

const MARKDOWN_EXT = new Set(['md', 'markdown', 'mdx']);

export function extOf(rel: string): string {
  const clean = rel.split(/[?#]/, 1)[0] ?? rel;
  const base = clean.replace(/\\/g, '/').split('/').at(-1) ?? '';
  const dot = base.lastIndexOf('.');
  return dot > 0 ? base.slice(dot + 1).toLowerCase() : '';
}

export const imageMimeOf = (rel: string): string | undefined => IMAGE_MIME[extOf(rel)];
export const isImage = (rel: string): boolean => extOf(rel) in IMAGE_MIME;
export const isMarkdown = (rel: string): boolean => MARKDOWN_EXT.has(extOf(rel));
export const isPdf = (rel: string): boolean => extOf(rel) === 'pdf';
