import { expect, test, type Page } from '@playwright/test';
import { chmodSync, mkdirSync, mkdtempSync, realpathSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { active, launch, runCommand, waitForEditor } from './fixtures';

const folder = (prefix: string) => realpathSync(mkdtempSync(join(tmpdir(), prefix)));

type Tab = { id: string; cwd?: { path: string }; kind: string };
const frontTab = (page: Page) =>
  page.evaluate(() => {
    const t = (window as unknown as { __arctriTest: { activeId(): string; sessions(): Tab[] } }).__arctriTest;
    return t.sessions().find((s) => s.id === t.activeId());
  });
const tabCount = (page: Page) => page.evaluate(() => (window as unknown as { __arctriTest: { sessions(): unknown[] } }).__arctriTest.sessions().length);

async function openProject(page: Page) {
  await page.getByRole('button', { name: /open project/i }).click();
  await waitForEditor(page);
}

const shot = async (page: Page, name: string) => {
  const dir = process.env['ARCTRI_SHOTS'];
  if (dir) await page.screenshot({ path: join(dir, `${name}.png`) });
};

test('a new tab starts where the tab in front has cd-ed to, in the same workspace', async () => {
  const project = folder('arctri-cd-');
  const outside = folder('arctri-outside-');
  mkdirSync(join(project, 'cloned-repo'));
  const f = await launch({ ARCTRI_E2E_WELCOME: '1', ARCTRI_E2E_PICK: JSON.stringify([project]) });
  const { page } = f;
  try {
    await openProject(page);
    for (const [i, target] of [join(project, 'cloned-repo'), outside].entries()) {
      await runCommand(page, `cd '${target}'`);
      await expect.poll(async () => (await frontTab(page))?.cwd?.path).toBe(target);
      const before = (await frontTab(page))!.id;
      await page.getByRole('button', { name: 'New tab', exact: true }).first().click();
      await expect.poll(() => tabCount(page)).toBe(i + 2);
      await expect.poll(async () => (await frontTab(page))?.id).not.toBe(before);
      await waitForEditor(page);
      await expect.poll(async () => (await frontTab(page))?.cwd?.path).toBe(target);
      await expect(page.getByTestId('space-row')).toHaveCount(1);
    }
  } finally {
    await f.app.close().catch(() => undefined);
  }
});

test('after a restart the agent tab comes back with its file panel', async () => {
  const project = folder('arctri-resume-');
  writeFileSync(join(project, 'readme.txt'), 'hello');
  const bin = folder('arctri-bin-');
  const claude = join(bin, 'claude');
  writeFileSync(claude, '#!/bin/sh\ncase "$1" in --version) echo "2.0.0 (Claude Code)";; --help) echo "--continue";; *) echo FAKE AGENT; sleep 600;; esac\n');
  chmodSync(claude, 0o755);
  const data = folder('arctri-data-');
  writeFileSync(join(data, 'preferences.json'), JSON.stringify({ prefs: { agentPaths: { 'claude-code:local': claude } } }));
  const env = { ARCTRI_E2E_WELCOME: '1', ARCTRI_E2E_PICK: JSON.stringify([project]) };

  const first = await launch(env, data);
  try {
    await openProject(first.page);
    await runCommand(first.page, claude);
    await expect.poll(() => first.page.evaluate(() => (window as unknown as { __arctriTest: { sessions(): Array<{ runningAgent?: unknown }> } }).__arctriTest.sessions().some((s) => !!s.runningAgent))).toBe(true);
    await first.page.waitForTimeout(2500); // the workspace is saved a moment after a change
  } finally {
    await first.app.close().catch(() => undefined);
  }

  const second = await launch(env, data);
  try {
    await expect.poll(async () => (await frontTab(second.page))?.kind, { timeout: 40_000 }).toBe('agent');
    await expect.poll(async () => (await frontTab(second.page))?.cwd?.path).toBe(project);
    const panel = active(second.page).getByTestId('file-panel');
    await expect(panel).toBeVisible();
    await expect(panel.getByRole('treeitem', { name: /readme\.txt/ })).toBeVisible();
    await shot(second.page, 'resumed');
  } finally {
    await second.app.close().catch(() => undefined);
  }
});

for (const theme of ['dark', 'light'] as const) {
  test(`every workspace has a colour of its own (${theme})`, async () => {
    const root = folder('arctri-colors-');
    const names = ['backup-monitor', 'Price_list', 'loci-anchor', 'Arctri', 'openBot'];
    for (const n of names) mkdirSync(join(root, n));
    const data = folder('arctri-data-');
    writeFileSync(join(data, 'preferences.json'), JSON.stringify({ prefs: { theme } }));
    const f = await launch({ ARCTRI_E2E_WELCOME: '1', ARCTRI_E2E_PICK: JSON.stringify([join(root, names[0]!)]) }, data);
    const { page } = f;
    try {
      await openProject(page);
      for (const n of names.slice(1)) {
        await page.evaluate((path) => (window as unknown as { arctri: { spaces: { addWorkspace(p: unknown): Promise<unknown> } } }).arctri.spaces.addWorkspace({ env: 'local', path }), join(root, n));
      }
      const avatars = page.getByTestId('space-avatar');
      await expect(avatars).toHaveCount(names.length);
      const colors = await avatars.evaluateAll((els) => els.map((e) => getComputedStyle(e).backgroundColor));
      expect(new Set(colors).size).toBe(names.length);
      await shot(page, `rail-${theme}`);
    } finally {
      await f.app.close().catch(() => undefined);
    }
  });
}
