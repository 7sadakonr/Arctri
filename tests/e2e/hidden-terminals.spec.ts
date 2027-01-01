import { activeEditor, expect, expectNewTabSelected, test, waitForEditor } from './fixtures';
import { activeId, waitScreen } from './helpers';
import type { Page } from '@playwright/test';

const renders = (page: Page, id: string) =>
  page.evaluate((i) => (window as unknown as { __arctriTest: { renders(id: string): number } }).__arctriTest.renders(i), id);

test('a terminal in a background tab is not drawn, and is drawn again when shown', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  const first = await activeId(page);
  // output that never stops, so a terminal that is painted keeps painting
  await activeEditor(page).fill('i=0; while true; do i=$((i+1)); echo tick-$i; sleep 0.05; done');
  await activeEditor(page).press('Enter');
  await waitScreen(page, 'tick-3');

  await page.getByRole('button', { name: 'New tab', exact: true }).first().click();
  await expectNewTabSelected(page, 2);
  await page.waitForTimeout(500);
  const hidden = await renders(page, first);
  await page.waitForTimeout(1500);
  expect(await renders(page, first)).toBe(hidden);

  // the output went on meanwhile, and the screen catches up
  await page.locator('[role="tab"][data-tab-kind="session"]').first().click();
  await expect.poll(() => renders(page, first), { timeout: 5000 }).toBeGreaterThan(hidden + 3);
});
