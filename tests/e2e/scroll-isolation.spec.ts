import { expect, test, waitForEditor, activeEditor } from './fixtures';

const sessionTabs = (page: import('@playwright/test').Page) => page.locator('[role="tab"][data-tab-kind="session"]');

// still running afterwards, like `npm run dev`: the live terminal keeps its scrollback while the tab goes to the background
const FLOOD = process.platform === 'win32' ? '1..300 | ForEach-Object { "line $_" }; Start-Sleep 60' : 'seq 1 300; sleep 60';

/**
 * The xterm scrollbar is forced visible while there is scrollback, but it must still obey a hidden ancestor: a background tab,
 * or the live terminal that block mode hides while the prompt is idle (same rule, same class of bug). Otherwise a phantom scrollbar paints (and catches the
 * wheel) over a view that has nothing to scroll.
 */
test('a hidden terminal never shows or catches events on its scrollbar', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  const editor = activeEditor(page);
  await editor.fill(FLOOD);
  await editor.press('Enter');
  const bars = page.locator('[data-session] .xterm-host.has-scrollback .scrollbar.vertical');
  const states = () =>
    bars.evaluateAll((els) => els.map((el) => ({ visibility: getComputedStyle(el).visibility, pointerEvents: getComputedStyle(el).pointerEvents })));

  await expect(bars).toHaveCount(1, { timeout: 20_000 });

  // a second tab hides the first one entirely
  await page.getByRole('button', { name: 'New tab' }).first().click();
  await expect(sessionTabs(page)).toHaveCount(2);
  await waitForEditor(page, 40_000);
  await expect.poll(states, { timeout: 8_000 }).toEqual([{ visibility: 'hidden', pointerEvents: 'none' }]);
});
