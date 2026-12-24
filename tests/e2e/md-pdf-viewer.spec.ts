import { expect, test, type Page } from '@playwright/test';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { active, launch, waitForEditor } from './fixtures';

const PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';

const MARKDOWN = `---
title: Viewer check
---
# หัวข้อหลัก

## Table

| name | value |
| ---- | ----- |
| a    | 1     |

- [x] done
- [ ] todo

\`\`\`ts
const answer: number = 42;
\`\`\`

Inline math $E = mc^2$

\`\`\`mermaid
flowchart LR
  A[Start] --> B[Finish]
\`\`\`

![dot](./dot.png)

[open the other file](./other.md)
`;

/** A small valid PDF, one line of searchable Helvetica text on each page. Helvetica is not embedded, so PDF.js has to fetch it. */
function makePdf(pages: string[]): Buffer {
  const objects: string[] = [];
  const kids = pages.map((_, i) => `${4 + i * 2} 0 R`).join(' ');
  objects.push('<< /Type /Catalog /Pages 2 0 R >>');
  objects.push(`<< /Type /Pages /Kids [${kids}] /Count ${pages.length} >>`);
  objects.push('<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>');
  pages.forEach((text, i) => {
    const stream = `BT /F1 28 Tf 60 700 Td (${text}) Tj ET`;
    objects.push(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents ${5 + i * 2} 0 R >>`);
    objects.push(`<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`);
  });
  let out = '%PDF-1.7\n';
  const offsets = objects.map((body, i) => {
    const at = out.length;
    out += `${i + 1} 0 obj\n${body}\nendobj\n`;
    return at;
  });
  const xref = out.length;
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  out += offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('');
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return Buffer.from(out, 'latin1');
}

const shot = async (page: Page, name: string) => {
  const dir = process.env['ARCTRI_SHOTS'];
  if (dir) await page.screenshot({ path: join(dir, `${name}.png`) });
};

async function openProject(dir: string) {
  const f = await launch({ ARCTRI_E2E_WELCOME: '1', ARCTRI_E2E_PICK: JSON.stringify([dir]) });
  const problems: string[] = [];
  f.page.on('console', (m) => {
    if (m.type() === 'error' || /content security policy|fake worker/i.test(m.text())) problems.push(m.text());
  });
  f.page.on('pageerror', (e) => problems.push(String(e)));
  // the welcome page's button works on every platform; macOS has no menu bar inside the window
  await f.page.getByRole('button', { name: /open project/i }).click();
  await waitForEditor(f.page);
  const panel = active(f.page).getByTestId('file-panel');
  await expect(panel).toBeVisible();
  return { ...f, panel, problems };
}

test('Markdown opens rendered, edits live in split view and follows the file on disk', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'arctri-md-'));
  const file = join(dir, 'notes.md');
  writeFileSync(file, MARKDOWN);
  writeFileSync(join(dir, 'other.md'), '# The other file\n');
  writeFileSync(join(dir, 'dot.png'), Buffer.from(PNG, 'base64'));
  const f = await openProject(dir);
  const { page } = f;
  try {
    await f.panel.getByRole('treeitem', { name: /notes\.md/ }).click();
    const view = page.getByTestId('markdown-view');
    await expect(view.getByRole('heading', { name: 'หัวข้อหลัก' })).toBeVisible({ timeout: 20_000 });
    await expect(view.getByTestId('md-frontmatter')).toContainText('Viewer check');
    await expect(view.getByRole('table')).toBeVisible();
    await expect(view.getByRole('checkbox')).toHaveCount(2);
    await expect(view.getByTestId('md-code-block')).toContainText('const answer');
    await expect(view.locator('.katex').first()).toBeVisible();
    await expect(view.getByTestId('mermaid-svg').locator('svg')).toBeVisible({ timeout: 30_000 });
    await expect(view.getByRole('img', { name: 'dot' })).toHaveAttribute('src', /^data:image\/png;base64,/);
    await shot(page, 'markdown-preview');

    await page.getByTestId('md-mode-split').click();
    const editor = page.getByTestId('file-viewer').locator('.cm-content');
    await expect(editor).toBeVisible();
    await editor.locator('.cm-line', { hasText: '## Table' }).click();
    await page.keyboard.press('End');
    // the diagram is drawn once: typing elsewhere in the file must not rebuild it (it used to blink back to "loading" on every key)
    await view.getByTestId('mermaid-svg').locator('svg').evaluate((el) => el.setAttribute('data-keep', '1'));
    await page.keyboard.type(' edited');
    await expect(view.getByRole('heading', { name: 'Table edited' })).toBeVisible();
    await expect(view.getByTestId('mermaid-svg').locator('svg[data-keep="1"]')).toHaveCount(1);
    await shot(page, 'markdown-split');
    await page.keyboard.press('ControlOrMeta+s');
    await expect.poll(() => readFileSync(file, 'utf8')).toContain('## Table edited');

    await page.getByTestId('md-mode-preview').click();
    writeFileSync(file, '# Changed on disk\n\n[open the other file](./other.md)\n');
    await expect(view.getByRole('heading', { name: 'Changed on disk' })).toBeVisible({ timeout: 10_000 });

    await view.getByRole('link', { name: 'open the other file' }).click();
    await expect(page.getByRole('heading', { name: 'The other file' })).toBeVisible({ timeout: 10_000 });
    expect(f.problems).toEqual([]);
  } finally {
    await f.app.close().catch(() => undefined);
  }
});

test('PDF renders in the app, with selectable text, page jumps, zoom and search', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'arctri-pdf-'));
  writeFileSync(join(dir, 'report.pdf'), makePdf(['Alpha page one', 'Bravo page two']));
  const f = await openProject(dir);
  const { page } = f;
  try {
    await f.panel.getByRole('treeitem', { name: /report\.pdf/ }).click();
    await expect(page.getByTestId('pdf-view')).toBeVisible({ timeout: 20_000 });
    await expect(page.getByTestId('pdf-page-count')).toHaveText('/ 2');
    const first = page.getByTestId('pdf-page-1');
    await expect(first.getByTestId('pdf-text-layer')).toContainText('Alpha page one', { timeout: 20_000 });

    // the canvas has real ink on it, not just a blank page
    await expect
      .poll(() =>
        first.locator('canvas').evaluate((c: HTMLCanvasElement) => {
          const data = c.getContext('2d')!.getImageData(0, 0, c.width, c.height).data;
          for (let i = 0; i < data.length; i += 4) if (data[i + 3]! > 0 && data[i]! < 128) return true;
          return false;
        })
      )
      .toBe(true);
    await shot(page, 'pdf');

    const zoom = page.getByTestId('pdf-zoom-label');
    const before = await zoom.innerText();
    await page.getByTestId('pdf-zoom-in').click();
    await expect(zoom).not.toHaveText(before);
    await page.getByTestId('pdf-fit-width').click();
    await expect(zoom).toHaveText(before);

    await page.getByTestId('pdf-page-input').fill('2');
    await page.getByTestId('pdf-page-input').press('Enter');
    await expect(page.getByTestId('pdf-page-2').getByTestId('pdf-text-layer')).toContainText('Bravo page two');

    await page.getByTestId('pdf-search-toggle').click();
    await page.getByTestId('pdf-search-input').fill('page');
    await expect(page.getByTestId('pdf-search-status')).toHaveText('1/2');
    await expect(page.locator('mark.ad-pdf-match-active')).toHaveCount(1);
    await shot(page, 'pdf-search');

    // regenerated on disk: the viewer picks it up
    writeFileSync(join(dir, 'report.pdf'), makePdf(['Charlie only page']));
    await expect(page.getByTestId('pdf-page-count')).toHaveText('/ 1', { timeout: 10_000 });
    await expect(page.getByTestId('pdf-text-layer')).toContainText('Charlie only page');

    // caught while another program was still writing it: the error clears once the file is whole
    writeFileSync(join(dir, 'report.pdf'), '%PDF-1.4\n');
    await expect(page.getByText('This PDF could not be rendered')).toBeVisible({ timeout: 10_000 });
    writeFileSync(join(dir, 'report.pdf'), makePdf(['Delta finished page']));
    await expect(page.getByTestId('pdf-text-layer')).toContainText('Delta finished page', { timeout: 10_000 });
    expect(f.problems).toEqual([]);
  } finally {
    await f.app.close().catch(() => undefined);
  }
});

test('PDF assets are served over IPC and a Thai PDF is readable', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'arctri-pdf-th-'));
  writeFileSync(join(dir, 'placeholder.txt'), 'x');
  const f = await openProject(dir);
  const { page } = f;
  try {
    const missing = await page.evaluate(async () => {
      const { files } = (window as unknown as { arctri: { files: { pdfAsset(kind: string, name: string): Promise<Uint8Array | null> } } }).arctri;
      const wanted = [['cmap', '78-H.bcmap'], ['font', 'LiberationSans-Regular.ttf'], ['wasm', 'openjpeg.wasm']] as const;
      const out: string[] = [];
      for (const [kind, name] of wanted) if (!(await files.pdfAsset(kind, name))?.byteLength) out.push(`${kind}/${name}`);
      return out;
    });
    expect(missing).toEqual([]);

    // a Thai PDF made by Chromium itself, with its font embedded
    const base64 = await f.app.evaluate(async ({ BrowserWindow }) => {
      const win = new BrowserWindow({ show: false });
      await win.loadURL(`data:text/html;charset=utf-8,${encodeURIComponent('<meta charset="utf-8"><h1>สวัสดีชาวโลก</h1>')}`);
      const pdf = await win.webContents.printToPDF({});
      win.destroy();
      return pdf.toString('base64');
    });
    writeFileSync(join(dir, 'thai.pdf'), Buffer.from(base64, 'base64'));
    await f.panel.getByRole('treeitem', { name: /thai\.pdf/ }).click({ timeout: 20_000 });
    await expect(page.getByTestId('pdf-text-layer').first()).toContainText('สวัสดี', { timeout: 20_000 });
    await page.waitForTimeout(500);
    await shot(page, 'pdf-thai');
    expect(f.problems).toEqual([]);
  } finally {
    await f.app.close().catch(() => undefined);
  }
});
