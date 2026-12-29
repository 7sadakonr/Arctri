import { expect, test, waitForEditor } from './fixtures';
import type { Locator, Page } from '@playwright/test';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

/** How many clearly lit pixels (text on the dark theme) an element shows. */
async function litPixels(page: Page, el: Locator, shotName?: string): Promise<number> {
  const dir = process.env['ARCTRI_SHOTS'];
  const png = (await el.screenshot(dir && shotName ? { path: join(dir, `${shotName}.png`) } : {})).toString('base64');
  return page.evaluate(async (data) => {
    const img = new Image();
    img.src = `data:image/png;base64,${data}`;
    await img.decode();
    const c = document.createElement('canvas');
    c.width = img.width;
    c.height = img.height;
    const ctx = c.getContext('2d')!;
    ctx.drawImage(img, 0, 0);
    const px = ctx.getImageData(0, 0, c.width, c.height).data;
    let lit = 0;
    for (let i = 0; i < px.length; i += 4) if (px[i]! > 120 && px[i + 1]! > 120 && px[i + 2]! > 120) lit++;
    return lit;
  }, png);
}

test('a quiet terminal keeps its text while another pane switches tabs', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  // room for two panes with two tabs each
  await ad.app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0]!.setSize(1600, 900));
  await page.getByRole('button', { name: /Hide the sidebar/ }).click();
  await page.getByRole('button', { name: 'New tab', exact: true }).first().click();
  const tabs = page.locator('[role="tab"][data-tab-kind="session"]');
  await expect(tabs).toHaveCount(2);
  await waitForEditor(page);
  const pane = page.locator('[data-group]').first();
  await tabs.nth(1).dragTo(pane, { targetPosition: { x: (await pane.boundingBox())!.width - 8, y: 200 } });
  await expect(page.locator('[data-group]')).toHaveCount(2);

  // left: prints a screenful and then says nothing more, like a dev server waiting for changes
  const left = page.locator('[data-group]').first();
  const right = page.locator('[data-group]').nth(1);
  await left.click({ position: { x: 100, y: 200 } });
  const editor = left.getByTestId('command-editor');
  const poke = join(mkdtempSync(join(tmpdir(), 'arctri-poke-')), 'go');
  await editor.fill(`clear; for i in 1 2 3 4 5 6 7 8 9 10 11 12; do echo 'VITE ready HELLO WORLD abcdefghij 0123456789'; done; while [ ! -f ${poke} ]; do sleep 0.2; done; echo ok; sleep 600`);
  await editor.press('Enter');
  const screen = left.locator('[data-session][data-active="true"] .xterm-host');
  await expect(screen).toBeVisible();
  await page.waitForTimeout(1500);
  // the frame round the focused pane lies on the edge of the terminal and leaves with the focus: it is not text
  await page.addStyleTag({ content: '[data-testid="focus-frame"] { display: none !important }' });
  const before = await litPixels(page, screen, 'left-before');
  expect(before).toBeGreaterThan(500);

  // right: open a second tab and flip between the two, which redraws those terminals
  await right.getByRole('button', { name: 'New tab', exact: true }).first().click();
  await expect(tabs).toHaveCount(3);
  for (let i = 0; i < 3; i++) {
    await right.locator('[role="tab"]').nth(0).click();
    await page.waitForTimeout(300);
    await right.locator('[role="tab"]').nth(1).click();
    await page.waitForTimeout(300);
  }
  writeFileSync(poke, '');
  await page.waitForTimeout(1000);
  const after = await litPixels(page, screen, 'left-after');
  expect(after).toBeGreaterThan(before * 0.9);
});
