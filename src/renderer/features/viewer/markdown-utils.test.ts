import { describe, expect, it } from 'vitest';
import { imageMimeOf, isImage, isMarkdown, isPdf } from './file-kind';
import { extractHeadings, parseFrontmatter, resolveRelativePath, slugifyHeading } from './markdown-utils';

describe('file kinds', () => {
  it('recognises Markdown, PDF and images by extension, in any case', () => {
    for (const p of ['a.md', 'docs/B.MARKDOWN', 'c\\d.mdx']) expect(isMarkdown(p)).toBe(true);
    expect(isPdf('docs/Spec.PDF')).toBe(true);
    expect(isImage('shot.JPeG')).toBe(true);
    expect(imageMimeOf('logo.svg')).toBe('image/svg+xml');
  });

  it('does not treat dotfiles or look-alike names as those kinds', () => {
    expect(isMarkdown('.md')).toBe(false);
    expect(isMarkdown('readme.md.bak')).toBe(false);
    expect(isPdf('pdf')).toBe(false);
    expect(isImage('folder.png/notes.txt')).toBe(false);
  });
});

describe('frontmatter', () => {
  it('splits a YAML block into entries and leaves the body', () => {
    const r = parseFrontmatter('---\ntitle: "แผนงาน"\ntags: [a, b]\nowners:\n  - x\n  - y\n---\n# Body\n');
    expect(r.meta).toEqual([
      { key: 'title', value: 'แผนงาน' },
      { key: 'tags', value: 'a, b' },
      { key: 'owners', value: 'x, y' }
    ]);
    expect(r.body).toBe('# Body\n');
  });

  it('reads CRLF files', () => {
    expect(parseFrontmatter('---\r\na: 1\r\n---\r\ntext').body).toBe('text');
  });

  it('leaves a document that merely starts with a horizontal rule untouched', () => {
    const src = '---\nJust a paragraph between two rules.\n---\nmore';
    expect(parseFrontmatter(src)).toEqual({ meta: [], body: src });
  });
});

describe('headings', () => {
  it('keeps Thai vowels and tone marks in a slug', () => {
    expect(slugifyHeading('ขั้นตอนที่ 1: เริ่มต้น!')).toBe('ขั้นตอนที่-1-เริ่มต้น');
    expect(slugifyHeading('!!!')).toBe('section');
  });

  it('numbers repeated headings and skips fenced code', () => {
    const items = extractHeadings('# One\n```sh\n# not a heading\n```\n## **Two**\n## Two\n');
    expect(items).toEqual([
      { level: 1, text: 'One', id: 'one' },
      { level: 2, text: 'Two', id: 'two' },
      { level: 2, text: 'Two', id: 'two-1' }
    ]);
  });
});

describe('relative links', () => {
  it('resolves against the folder of the current file', () => {
    expect(resolveRelativePath('docs/guide/a.md', './b.md')).toEqual({ rel: 'docs/guide/b.md' });
    expect(resolveRelativePath('docs/guide/a.md', '../img/x%20y.png')).toEqual({ rel: 'docs/img/x y.png' });
    expect(resolveRelativePath('docs/a.md', '/README.md#setup')).toEqual({ rel: 'README.md', anchor: 'setup' });
  });

  it('refuses paths that climb out of the root, encoded ones included', () => {
    expect(resolveRelativePath('a.md', '../secret')).toBeUndefined();
    expect(resolveRelativePath('docs/a.md', '../../secret')).toBeUndefined();
    expect(resolveRelativePath('a.md', '%2e%2e/secret')).toBeUndefined();
    expect(resolveRelativePath('a.md', '..\\secret')).toBeUndefined();
  });

  it('ignores anchors and anything with a scheme', () => {
    for (const href of ['#top', 'https://example.com', 'mailto:a@b.c', 'javascript:alert(1)', 'file:///etc/passwd', '//host/x']) {
      expect(resolveRelativePath('a.md', href)).toBeUndefined();
    }
  });
});
