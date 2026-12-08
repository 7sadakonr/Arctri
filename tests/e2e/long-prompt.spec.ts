import { expect, test, waitForEditor, activeEditor } from './fixtures';

/** A prompt as wide as the pane (a framed zsh theme in a narrow split) must not push the input out of sight. */
test('the input stays usable when the prompt takes the whole pane width', async ({ ad }) => {
  test.skip(process.platform === 'win32', 'zsh prompt syntax');
  const { page } = ad;
  await waitForEditor(page);
  const editor = activeEditor(page);
  await editor.fill('PROMPT="${(l:$((COLUMNS-3))::x:)} "');
  await editor.press('Enter');
  await page.waitForTimeout(2500);
  await waitForEditor(page);
  const box = await editor.evaluate((el) => {
    const r = el.getBoundingClientRect();
    const bar = el.closest('[data-session]')!.getBoundingClientRect();
    return { width: r.width, left: r.left, right: r.right, barRight: bar.right };
  });
  expect(box.width).toBeGreaterThan(60);
  expect(box.right).toBeLessThanOrEqual(box.barRight);
  await page.screenshot({ path: 'test-results/long-prompt.png' });
});
