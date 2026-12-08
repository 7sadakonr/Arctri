import { execFileSync } from 'node:child_process';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { expect, launch, test, waitForEditor } from './fixtures';

test.skip(process.platform === 'win32', 'the workspace rail paths are exercised on macOS and Linux here');

function repo(): string {
  const dir = join(mkdtempSync(join(tmpdir(), 'arctri-restore-e2e-')), 'proj');
  execFileSync('git', ['init', '-q', '-b', 'main', dir]);
  writeFileSync(join(dir, 'a.txt'), '1\n');
  return dir;
}

type Win = { arctri: { spaces: { ensureProject(c: unknown): Promise<{ ok: true; value: { id: string } }> } }; __arctriTest: { layout(): { root: unknown; groups: Record<string, { tabs: string[] }>; tabs: Record<string, { kind: string; rel?: string }> }; sessions(): Array<{ cwd?: { path: string }; title: string }> } };

test('a workspace comes back after the app is closed: its split and the folders of its terminals', async () => {
  const first = await launch();
  const dir = repo();
  try {
    await waitForEditor(first.page);
    await first.page.evaluate(async (path) => (window as unknown as Win).arctri.spaces.ensureProject({ env: 'local', path }), dir);
    const row = first.page.getByTestId('space-row').filter({ hasText: 'proj' }).first();
    await row.click();
    await waitForEditor(first.page);

    // a second terminal in a group beside the first
    await first.page.keyboard.press(process.platform === 'darwin' ? 'Meta+Shift+P' : 'Control+Shift+P');
    await first.page.getByRole('option', { name: /Split Right/ }).click();
    await expect(first.page.locator('[role="tab"][data-tab-kind="session"]')).toHaveCount(2, { timeout: 20_000 });
    await expect(first.page.locator('[data-group]')).toHaveCount(2);

    const before = await first.page.evaluate(() => {
      const l = (window as unknown as Win).__arctriTest.layout();
      return { groups: Object.keys(l.groups).length, tabs: Object.keys(l.tabs).length };
    });
    expect(before.groups).toBeGreaterThanOrEqual(1);
    // the autosave runs a second after the last change
    await first.page.waitForTimeout(2500);
  } finally {
    await first.app.close().catch(() => undefined);
  }

  const second = await launch({}, first.userData);
  try {
    await expect.poll(() => second.page.locator('[role="tab"][data-tab-kind="session"]').count(), { timeout: 40_000 }).toBeGreaterThanOrEqual(2);
    await expect(second.page.locator('[data-group]')).toHaveCount(2);
    // each terminal starts in the folder it was in (the shell reports it once it is up)
    await expect
      .poll(() => second.page.evaluate(() => (window as unknown as Win).__arctriTest.sessions().filter((s) => s.cwd?.path.endsWith('/proj')).length), { timeout: 30_000 })
      .toBeGreaterThanOrEqual(2);
  } finally {
    await second.app.close().catch(() => undefined);
  }
});
