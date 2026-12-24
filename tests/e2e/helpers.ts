import type { Page } from '@playwright/test';

const mac = process.platform === 'darwin';

/** The `mod` of the app's shortcuts: Cmd on a Mac, Ctrl elsewhere. */
export const modKey = mac ? 'Meta' : 'Control';

/** The app's shortcuts as this platform presses them (see src/renderer/commands/registry.ts). */
export const shortcut = {
  newTab: mac ? 'Meta+t' : 'Control+Shift+T',
  closeTab: mac ? 'Meta+w' : 'Control+Shift+W',
  palette: `${modKey}+Shift+P`,
  filesPanel: `${modKey}+Shift+E`,
  settings: `${modKey}+,`,
  gotoTab: (n: number) => `${modKey}+${n}`
};

export const screen = (page: Page, id?: string) =>
  page.evaluate((i) => (window as unknown as { __arctriTest: { screen(id?: string): string } }).__arctriTest.screen(i), id);

export const activeId = (page: Page) =>
  page.evaluate(() => (window as unknown as { __arctriTest: { activeId(): string } }).__arctriTest.activeId());

export async function waitScreen(page: Page, text: string | RegExp, timeout = 20_000, id?: string): Promise<string> {
  const end = Date.now() + timeout;
  let last = '';
  while (Date.now() < end) {
    last = await screen(page, id);
    if (typeof text === 'string' ? last.includes(text) : text.test(last)) return last;
    await page.waitForTimeout(100);
  }
  throw new Error(`screen never contained ${String(text)}; last screen:\n${last.slice(-1500)}`);
}
