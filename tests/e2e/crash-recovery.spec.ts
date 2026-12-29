import type { ElectronApplication } from '@playwright/test';
import { expect, launch, runCommand, test, waitForEditor } from './fixtures';

test.skip(process.platform === 'win32', 'the commands here are written for zsh and bash, and the renderer is crashed with a signal');

// Killing the renderer needs the real webview of the Tauri app, which the test bridge does not have (it was checked there
// by hand with `_killWebContentProcess`, see the bench build).
const noRenderer = !!process.env['ARCTRI_E2E_TAURI'];

/** Playwright's Page is unusable once its renderer has crashed, even after a reload: ask the new page through the main process. */
const inPage = <T>(app: ElectronApplication, code: string): Promise<T> =>
  app.evaluate(({ BrowserWindow }, js) => BrowserWindow.getAllWindows()[0]!.webContents.executeJavaScript(js), code) as Promise<T>;

const ACTIVE_PHASE = `(() => { const t = window.__arctriTest; return t?.sessions().find((s) => s.id === t.activeId())?.phase ?? ''; })()`;

test('after the renderer crashes, a terminal that was flooding output keeps working', async ({ ad }) => {
  test.skip(noRenderer, 'no renderer process to kill behind the test bridge');
  test.setTimeout(180_000);
  const { app, page } = ad;
  await waitForEditor(page);
  // far more than the 2 MB of unacknowledged output that pauses the PTY, and still running when the page dies
  await runCommand(page, "head -c 60000000 /dev/zero | tr '\\0' x | fold -w 200; echo flood-$((6*7))");
  await expect.poll(() => page.evaluate(ACTIVE_PHASE)).toBe('executing');
  // Hang the page so that nothing is acknowledged, long enough for the PTY to be paused before the page dies. Without this a
  // quick reload can beat a slow command to the 2 MB mark, and the test would pass with or without the fix.
  await page.evaluate(`void setTimeout(() => { for (;;); }, 0)`);
  await new Promise((r) => setTimeout(r, 8000));

  // SIGSEGV is reported as 'crashed'
  const reason = await app.evaluate(
    ({ BrowserWindow }) =>
      new Promise<string>((resolve) => {
        const wc = BrowserWindow.getAllWindows()[0]!.webContents;
        wc.once('render-process-gone', (_e, details) => resolve(details.reason));
        process.kill(wc.getOSProcessId(), 'SIGSEGV');
      })
  );
  expect(reason).toBe('crashed');

  // the flood ends and the prompt comes back: only possible when the PTY was resumed
  await expect
    .poll(() => inPage<string>(app, ACTIVE_PHASE).catch(() => ''), { timeout: 45_000 })
    .toMatch(/^(editing|prompt)$/);
  await inPage(app, `window.arctri.sessions.submit(window.__arctriTest.activeId(), 'echo after-$((6*7))')`);
  await expect
    .poll(
      () =>
        inPage<string>(
          app,
          `(() => {
            document.querySelectorAll('[data-block-id] [data-testid="block-toggle"][aria-expanded="false"]').forEach((b) => b.click());
            return [...document.querySelectorAll('[data-block-id] .block-output')].map((e) => e.textContent).join('\\n').slice(-2000);
          })()`
        ),
      { timeout: 20_000 }
    )
    .toContain('after-42');
});

test('after the renderer is killed, the page reloads itself and the terminal takes commands', async ({ ad }) => {
  test.skip(noRenderer, 'no renderer process to kill behind the test bridge');
  test.setTimeout(180_000);
  const { app, page } = ad;
  await waitForEditor(page);

  // SIGKILL is what Activity Monitor's Force Quit sends; it is reported as 'killed'
  const reason = await app.evaluate(
    ({ BrowserWindow }) =>
      new Promise<string>((resolve) => {
        const wc = BrowserWindow.getAllWindows()[0]!.webContents;
        wc.once('render-process-gone', (_e, details) => resolve(details.reason));
        process.kill(wc.getOSProcessId(), 'SIGKILL');
      })
  );
  expect(reason).toBe('killed');

  await expect
    .poll(() => inPage<string>(app, ACTIVE_PHASE).catch(() => ''), { timeout: 45_000 })
    .toMatch(/^(editing|prompt)$/);
  await inPage(app, `window.arctri.sessions.submit(window.__arctriTest.activeId(), 'echo killed-$((6*7))')`);
  await expect
    .poll(
      () =>
        inPage<string>(
          app,
          `(() => {
            document.querySelectorAll('[data-block-id] [data-testid="block-toggle"][aria-expanded="false"]').forEach((b) => b.click());
            return [...document.querySelectorAll('[data-block-id] .block-output')].map((e) => e.textContent).join('\\n').slice(-2000);
          })()`
        ),
      { timeout: 20_000 }
    )
    .toContain('killed-42');
});

test('a render error shows the fallback page, quitting then asks with the system dialog, and Reload brings the app back', async () => {
  test.setTimeout(180_000);
  const f = await launch({ ARCTRI_E2E_ASK_QUIT: '1' });
  const { app, page } = f;
  try {
    await waitForEditor(page);
    await runCommand(page, 'sleep 60');
    await expect.poll(() => page.evaluate(ACTIVE_PHASE)).toBe('executing');

    // a malformed message from the main process: the quit prompt cannot render it, so the whole tree throws
    await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows()[0]!.webContents.send('app:confirm-quit', { sessionIds: 5 }));
    await expect(page.getByRole('alert').getByRole('button', { name: 'Reload' })).toBeVisible();
    await page.screenshot({ path: 'test-results/crash-screen.png' });

    // nobody listens for the in-app prompt now, so closing must fall back to the system dialog (answered "Cancel" here)
    const asked = await app.evaluate(async ({ BrowserWindow, dialog }) => {
      // the listener was removed during the same commit that drew the fallback page; let its message arrive
      await new Promise((r) => setTimeout(r, 500));
      let count = 0;
      const real = dialog.showMessageBoxSync;
      dialog.showMessageBoxSync = (() => (count++, 1)) as typeof real;
      await BrowserWindow.getAllWindows()[0]!.close();
      dialog.showMessageBoxSync = real;
      return count;
    });
    expect(asked).toBe(1);

    await page.getByRole('button', { name: 'Reload' }).click();
    // the reloaded page picks the same terminal up again, its command still running
    await expect.poll(() => page.evaluate(ACTIVE_PHASE).catch(() => ''), { timeout: 30_000 }).toBe('executing');
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(page.locator('[role="tab"][data-tab-kind="session"]')).toHaveCount(1);
  } finally {
    // end the running command (Ctrl+C) so that closing does not ask
    await page.evaluate(`window.arctri.sessions.write(window.__arctriTest.activeId(), '\\x03')`).catch(() => undefined);
    await expect.poll(() => page.evaluate(ACTIVE_PHASE).catch(() => ''), { timeout: 10_000 }).not.toBe('executing').catch(() => undefined);
    await app.close().catch(() => undefined);
  }
});
