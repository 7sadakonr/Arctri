import { existsSync, mkdtempSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { activeEditor, expect, launch, test, waitForEditor } from './fixtures';

test.skip(process.platform === 'win32', 'the background process is tried on macOS first');

const alive = (pid: number): boolean => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

type Win = { arctri: { app: { quitAll(): Promise<void> } }; __arctriTest: { sessions(): Array<{ id: string; pid: number; state: string }>; activeId(): string } };

test('closing the app leaves a running command alive, and opening it again shows the same terminal', async () => {
  const marker = join(mkdtempSync(join(tmpdir(), 'arctri-daemon-e2e-')), 'tick');
  const touched = (): number => statSync(marker).mtimeMs;
  const env = { ARCTRI_E2E_DAEMON: '1', ARCTRI_DAEMON_IDLE_MS: '4000' };
  const first = await launch(env);
  let shellPid = 0;
  let sessionId = '';
  try {
    await waitForEditor(first.page);
    // a command that is still running when the window goes away
    await activeEditor(first.page).fill(`while true; do touch ${marker}; sleep 1; done`);
    await first.page.keyboard.press('Enter'); // (the editor goes away as the command starts: no element to wait on)
    await expect.poll(() => existsSync(marker), { timeout: 20_000 }).toBe(true);
    const s = await first.page.evaluate(() => {
      const t = (window as unknown as Win).__arctriTest;
      const i = t.sessions().find((x) => x.id === t.activeId())!;
      return { id: i.id, pid: i.pid };
    });
    sessionId = s.id;
    shellPid = s.pid;
    expect(alive(shellPid)).toBe(true);
    await first.page.waitForTimeout(1500); // the last state reaches the background process
  } finally {
    await first.app.close().catch(() => undefined);
  }
  expect(alive(shellPid)).toBe(true);
  // ...and the loop keeps running with no window at all
  const before = touched();
  await expect.poll(touched, { timeout: 10_000 }).toBeGreaterThan(before);
  const second = await launch(env, first.userData);
  try {
    await expect.poll(() => second.page.evaluate(() => (window as unknown as Win).__arctriTest.sessions().length), { timeout: 30_000 }).toBe(1);
    const again = await second.page.evaluate(() => (window as unknown as Win).__arctriTest.sessions()[0]!);
    // the same session, the same process: nothing was started again
    expect(again.id).toBe(sessionId);
    expect(again.pid).toBe(shellPid);
    await expect(second.page.locator('[role="tab"][data-tab-kind="session"]')).toHaveCount(1);
    // and it still runs: Quit and Stop All ends it
    await second.page.evaluate(() => (window as unknown as Win).arctri.app.quitAll()).catch(() => undefined);
    await expect.poll(() => alive(shellPid), { timeout: 15_000 }).toBe(false);
  } finally {
    await second.app.close().catch(() => undefined);
  }
});

test('with no background process the app behaves as before: closing it ends the shell', async () => {
  const first = await launch({ ARCTRI_NO_DAEMON: '1' });
  let pid = 0;
  try {
    await waitForEditor(first.page);
    pid = await first.page.evaluate(() => {
      const t = (window as unknown as Win).__arctriTest;
      return t.sessions().find((x) => x.id === t.activeId())!.pid;
    });
    expect(alive(pid)).toBe(true);
  } finally {
    await first.app.close().catch(() => undefined);
  }
  await expect.poll(() => alive(pid), { timeout: 15_000 }).toBe(false);
});

test('what the person sees after opening again: the live screen of the running command, still moving', async () => {
  const env = { ARCTRI_E2E_DAEMON: '1', ARCTRI_DAEMON_IDLE_MS: '4000' };
  const ticks = (text: string): number => (text.match(/tick-\d+/g) ?? []).length;
  const screen = (page: import('@playwright/test').Page) =>
    page.evaluate(() => {
      const t = (window as unknown as { __arctriTest: { screen(id?: string): string } }).__arctriTest;
      return t.screen();
    });
  const first = await launch(env);
  try {
    await waitForEditor(first.page);
    await activeEditor(first.page).fill('i=0; while true; do i=$((i+1)); echo tick-$i; sleep 1; done');
    await first.page.keyboard.press('Enter');
    await expect.poll(async () => ticks(await screen(first.page)), { timeout: 20_000 }).toBeGreaterThan(2);
    await first.page.waitForTimeout(1500);
  } finally {
    await first.app.close().catch(() => undefined);
  }

  const second = await launch(env, first.userData);
  try {
    // the running command's screen is on show (not just the list of earlier commands) ...
    const live = second.page.locator('[data-session][data-active="true"]').getByTestId('running-bar');
    await expect(live).toBeVisible({ timeout: 30_000 });
    // ... with what was on it, and it keeps moving
    await expect.poll(async () => ticks(await screen(second.page)), { timeout: 10_000 }).toBeGreaterThan(2);
    const seen = ticks(await screen(second.page));
    await expect.poll(async () => ticks(await screen(second.page)), { timeout: 10_000 }).toBeGreaterThan(seen);
    await second.page.screenshot({ path: test.info().outputPath('after-reopen.png') });
    // Ctrl-C ends the command and the shell is at its prompt again, with the command bar
    await second.page.keyboard.press('Control+c');
    await expect(activeEditor(second.page)).toBeVisible({ timeout: 15_000 });
  } finally {
    await second.page.evaluate(() => (window as unknown as Win).arctri.app.quitAll()).catch(() => undefined);
    await second.app.close().catch(() => undefined);
  }
});

test('an idle shell comes back at its prompt with the command bar, and takes a command', async () => {
  const env = { ARCTRI_E2E_DAEMON: '1', ARCTRI_DAEMON_IDLE_MS: '4000' };
  const first = await launch(env);
  try {
    await waitForEditor(first.page);
    await first.page.waitForTimeout(3500); // a terminal that has been around for a while
  } finally {
    await first.app.close().catch(() => undefined);
  }
  const second = await launch(env, first.userData);
  try {
    await expect(activeEditor(second.page)).toBeVisible({ timeout: 30_000 });
    await activeEditor(second.page).fill('echo back-again-ok');
    await second.page.keyboard.press('Enter');
    await expect(second.page.locator('[data-session][data-active="true"] [data-block-id]').last()).toContainText('back-again-ok', { timeout: 20_000 });
  } finally {
    await second.page.evaluate(() => (window as unknown as Win).arctri.app.quitAll()).catch(() => undefined);
    await second.app.close().catch(() => undefined);
  }
});

