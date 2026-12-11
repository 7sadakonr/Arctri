import { activeBlocks, expect, runCommand, settled, test, waitForEditor } from './fixtures';
import { join } from 'node:path';

test('a finished command is folded until clicked, and hovering it does not move anything', async ({ ad }) => {
  const { page } = ad;
  const shot = async (name: string) => {
    const dir = process.env['ARCTRI_SHOTS'];
    if (dir) await page.screenshot({ path: join(dir, `${name}.png`) });
  };
  await waitForEditor(page);
  await runCommand(page, 'echo alpha-output; echo beta-output');
  await settled(page, 1, 30_000, { expand: false });
  // long enough to wrap if the buttons took room from it
  await runCommand(page, `false # ${'a-rather-long-command '.repeat(5)}`);
  await settled(page, 2, 30_000, { expand: false });

  const first = activeBlocks(page).nth(0);
  const second = activeBlocks(page).nth(1);
  await expect(first.locator('.block-output')).toHaveCount(0);
  await expect(first).toContainText('2 lines');
  await expect(second).toContainText('exit 1');
  await shot('blocks-folded');

  const sizes = () => activeBlocks(page).evaluateAll((els) => els.flatMap((e) => [e.getBoundingClientRect().top, e.getBoundingClientRect().height]));
  // a suggestion list left open by the editor would sit over the blocks
  await page.keyboard.press('Escape');
  await page.mouse.move(0, 0);
  // new blocks slide in: measure once they have arrived
  await activeBlocks(page).evaluateAll((els) => Promise.all(els.flatMap((e) => e.getAnimations().map((x) => x.finished))));
  const before = await sizes();
  for (const b of [first, second]) {
    // the buttons are transparent until hovered, which `toBeVisible` would not notice. A window that has only
    // just opened can miss the first pointer move, so move again until it takes.
    await expect(async () => {
      await page.mouse.move(0, 0);
      await b.hover();
      await expect(b.getByRole('button', { name: /copy command/i }).locator('..')).toHaveCSS('opacity', '1', { timeout: 500 });
    }).toPass({ timeout: 10_000 });
    // sub-pixel layout noise is fine; the jump this guards against was several pixels
    const now = await sizes();
    expect(Math.max(...now.map((v, i) => Math.abs(v - before[i]!)))).toBeLessThan(1);
  }
  await shot('blocks-hover');

  // a click anywhere on the row opens it, another one folds it again
  await first.getByText('echo alpha-output; echo beta-output').click();
  await expect(first.locator('.block-output')).toContainText('beta-output');
  await shot('blocks-open');
  await first.getByRole('button', { name: /collapse/i }).click();
  await expect(first.locator('.block-output')).toHaveCount(0);
});

test('opening the last block of a long history brings its output into view', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  for (let i = 1; i <= 30; i++) {
    await runCommand(page, `printf 'out-${i}-a\\nout-${i}-b\\nout-${i}-c\\n'`);
    await settled(page, i, 30_000, { expand: false });
  }
  await page.keyboard.press('Escape');
  const last = activeBlocks(page).nth(29);
  await expect(last).toBeInViewport({ ratio: 0.95 });
  await last.getByTestId('block-toggle').click();
  await expect(last.locator('.block-output')).toBeInViewport({ ratio: 0.95 });
});
