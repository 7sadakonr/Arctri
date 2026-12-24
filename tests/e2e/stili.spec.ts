import { execFileSync } from 'node:child_process';
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import type { Page } from '@playwright/test';
import { active, activeBlocks, expect, expectBlockText, launch, runCommand, test, waitForEditor } from './fixtures';

test.skip(process.platform !== 'darwin', 'uses zsh and its startup files');

// Everything here is a stand-in: the stili folder, its server, the `stili` program, the home folder and the repository.
const TOKEN = 'e2e-fake-token-0123456789';

const temp = (prefix: string): string => realpathSync(mkdtempSync(join(tmpdir(), prefix))); // /var is a link on macOS

/** A repository with the worktree of one card, laid out as stili lays it out. */
function repo() {
  const dir = join(temp('arctri-stili-repo-'), 'proj');
  const git = (...args: string[]) => execFileSync('git', ['-C', dir, '-c', 'user.name=t', '-c', 'user.email=t@t', '-c', 'commit.gpgsign=false', ...args]);
  execFileSync('git', ['init', '-q', '-b', 'main', dir]);
  writeFileSync(join(dir, 'a.txt'), '1\n');
  git('add', '-A');
  git('commit', '-q', '-m', 'init');
  const worktree = join(dir, '.stili', 'worktrees', 'card1');
  git('worktree', 'add', '-q', '-b', 'stili/card1', worktree);
  return { dir, worktree };
}

/** A home of its own, with a `stili` in PATH that notes how it was started and stays up like a worker. */
function home() {
  const dir = temp('arctri-stili-home-');
  const bin = join(dir, 'bin');
  mkdirSync(bin);
  const stiliLog = join(dir, 'stili.log');
  const claudeLog = join(dir, 'claude.log');
  writeFileSync(stiliLog, '');
  writeFileSync(claudeLog, '');
  writeFileSync(join(bin, 'stili'), `#!/bin/sh\necho "$*" >> '${stiliLog}'\necho FAKE-STILI ready\nexec sleep 600\n`);
  // only there to show that no plain agent is opened
  writeFileSync(join(bin, 'claude'), `#!/bin/sh\ncase " $* " in *" --version "*|*" --help "*) echo 1.0.0; exit 0 ;; esac\necho "$*" >> '${claudeLog}'\nexec sleep 600\n`);
  chmodSync(join(bin, 'stili'), 0o755);
  chmodSync(join(bin, 'claude'), 0o755);
  writeFileSync(join(dir, '.zshrc'), `export PATH='${bin}':/usr/bin:/bin\n`);
  const lines = (file: string) => () => readFileSync(file, 'utf8').split('\n').filter(Boolean);
  const stiliHome = join(dir, 'stili-home');
  mkdirSync(stiliHome);
  return {
    stiliHome,
    env: { HOME: dir, ZDOTDIR: dir, SHELL: '/bin/zsh', PATH: `${bin}:/usr/bin:/bin`, STILI_HOME: stiliHome },
    stiliRuns: lines(stiliLog),
    claudeRuns: lines(claudeLog)
  };
}

/** stili's server as far as Arctri uses it: `GET /api/state`, only with the token. */
async function fakeStili(stiliHome: string, state: unknown) {
  const seen = { ok: 0, refused: 0 };
  const server: Server = createServer((req, res) => {
    if (req.method !== 'GET' || req.url !== '/api/state') return void res.writeHead(404).end();
    if (req.headers.authorization !== `Bearer ${TOKEN}`) {
      seen.refused++;
      return void res.writeHead(401).end();
    }
    seen.ok++;
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(state));
  });
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  const { port } = server.address() as AddressInfo;
  writeFileSync(join(stiliHome, 'server.json'), JSON.stringify({ pid: process.pid, port, token: TOKEN }));
  const close = (): Promise<void> =>
    new Promise((done) => {
      if (!server.listening) return done();
      server.close(() => done());
      server.closeAllConnections();
    });
  return { seen, close, port };
}

const board = (dir: string, worktree: string) => ({
  projects: [{ id: 'p1', name: 'proj', path: dir }],
  tasks: [
    {
      id: 'card1', projectId: 'p1', key: 'ARC-7', title: 'Teach the parser', status: 'running',
      ws: { dir: worktree, branch: 'stili/card1' },
      steps: [{ id: 'w1', title: 'Write the tokenizer', status: 'doing' }],
      team: { members: [{ id: 'm1', name: 'Reviewer of the parser' }] }
    },
    { id: 'card2', projectId: 'p1', key: 'ARC-8', title: 'Choose the database', status: 'escalated' },
    { id: 'card3', projectId: 'p1', key: 'ARC-9', title: 'A queued card', status: 'queued' },
    { id: 'card4', projectId: 'p1', key: 'ARC-10', title: 'A finished card', status: 'done' },
    { id: 'card5', projectId: 'p1', key: 'ARC-11', title: 'Typed in a terminal', status: 'running', adopted: true }
  ],
  running: { card1: { agents: { m1: 'busy' } } },
  terminals: { sessions: [], questions: [] }
});

async function addProject(page: Page, path: string): Promise<void> {
  await page.evaluate(async (p) => {
    await (window as unknown as { arctri: { spaces: { ensureProject(c: unknown): Promise<unknown> } } }).arctri.spaces.ensureProject({ env: 'local', path: p });
  }, path);
}

const snapshot = (page: Page) => page.evaluate(() => (window as unknown as { arctri: { stili: { get(): Promise<{ state: string }> } } }).arctri.stili.get());

test('stili cards are rows of the Agents list: opening a worktree, and no merge or delete for it', async () => {
  const h = home();
  const { dir, worktree } = repo();
  const stili = await fakeStili(h.stiliHome, board(dir, worktree));
  try {
    const f = await launch(h.env);
    try {
      const { page } = f;
      await waitForEditor(page);
      await addProject(page, dir);

      const card = page.locator('[data-testid="space-agent"][data-card]');
      await expect(card).toHaveCount(2, { timeout: 30_000 }); // the running and the waiting one; not the queued, finished or terminal ones
      await expect(page.locator('[data-card="ARC-7"]')).toContainText('Teach the parser');
      await expect(page.locator('[data-card="ARC-8"]')).toContainText('Choose the database');
      await expect(page.getByTestId('stili-section')).toHaveCount(0);
      await expect(page.getByText('Write the tokenizer')).toHaveCount(0);
      await expect(page.getByText('Reviewer of the parser')).toHaveCount(0);
      if (process.env['STILI_SHOT']) await page.screenshot({ path: process.env['STILI_SHOT'] });

      // the server only answered because Arctri sent the token; it refuses anyone else
      expect(stili.seen.ok).toBeGreaterThan(0);
      expect((await fetch(`http://127.0.0.1:${stili.port}/api/state`)).status).toBe(401);
      // (b) the token stays in the main process
      const got = await snapshot(page);
      expect(got.state).toBe('on');
      expect(JSON.stringify(got)).not.toContain(TOKEN);

      // a click on the card opens its worktree as a workspace of its own
      await page.locator('[data-card="ARC-7"]').click();
      const row = page.getByTestId('space-row').filter({ hasText: 'ARC-7' });
      await expect(row).toHaveCount(1, { timeout: 20_000 });
      await expect(row).toHaveAttribute('data-active', 'true');
      await waitForEditor(page);
      await runCommand(page, 'pwd -P');
      await expect(activeBlocks(page)).toHaveCount(1);
      await expectBlockText(activeBlocks(page).last(), worktree);

      // stili merges and removes its own worktrees
      await row.click({ button: 'right' });
      await expect(page.getByRole('menuitem', { name: 'Close', exact: true })).toBeVisible();
      await expect(page.getByRole('menuitem', { name: 'Open stili board' })).toBeVisible();
      await expect(page.getByRole('menuitem', { name: /^Merge/ })).toHaveCount(0);
      await expect(page.getByRole('menuitem', { name: 'Delete worktree' })).toHaveCount(0);
      await expect(page.getByRole('menuitem', { name: 'Start a stili worker' })).toHaveCount(0);
      await page.keyboard.press('Escape');

      // the server goes away, and so do the cards
      await stili.close();
      await expect(card).toHaveCount(0, { timeout: 20_000 });
      expect((await snapshot(page)).state).toBe('off');
    } finally {
      await f.app.close().catch(() => undefined);
    }
  } finally {
    await stili.close();
  }
});

test('a `stili work` tab gets the agent bar and comes back with `stili work`, not as plain claude', async () => {
  const h = home();
  const { dir, worktree } = repo();
  const stili = await fakeStili(h.stiliHome, board(dir, worktree));
  try {
    const first = await launch(h.env);
    try {
      await waitForEditor(first.page);
      await runCommand(first.page, 'stili work');
      await expect(active(first.page).getByTestId('agent-bar')).toHaveAttribute('data-agent', 'claude-code', { timeout: 20_000 });
      await expect.poll(h.stiliRuns).toEqual(['work']);
      await first.page.waitForTimeout(2500); // the autosave runs a second after the last change
    } finally {
      await first.app.close().catch(() => undefined);
    }

    const second = await launch(h.env, first.userData);
    try {
      await expect.poll(h.stiliRuns, { timeout: 40_000 }).toEqual(['work', 'work']);
      await expect(active(second.page).getByTestId('agent-bar')).toHaveAttribute('data-agent', 'claude-code', { timeout: 20_000 });
      await second.page.waitForTimeout(3000); // nothing else may be started
      expect(h.stiliRuns()).toEqual(['work', 'work']);
      expect(h.claudeRuns()).toEqual([]);
    } finally {
      await second.app.close().catch(() => undefined);
    }
  } finally {
    await stili.close();
  }
});

test('many agents leave the workspaces in view; the line between them is dragged and the list folds', async () => {
  const h = home();
  const { dir, worktree } = repo();
  const many = board(dir, worktree);
  many.tasks = Array.from({ length: 30 }, (_, i) => ({ ...many.tasks[0]!, id: `c${i}`, key: `ARC-${i + 100}`, title: `Running card ${i}` }));
  const stili = await fakeStili(h.stiliHome, many);
  try {
    const f = await launch(h.env);
    try {
      const { page } = f;
      await waitForEditor(page);
      await addProject(page, dir);
      await expect(page.locator('[data-testid="space-agent"][data-card]')).toHaveCount(30, { timeout: 30_000 });

      const list = page.getByTestId('agents-list');
      const height = async () => (await list.boundingBox())!.height;
      for (const row of await page.getByTestId('space-row').all()) await expect(row).toBeInViewport();
      const before = await height();

      const line = (await page.getByTestId('agents-resize').boundingBox())!;
      await page.mouse.move(line.x + 40, line.y);
      await page.mouse.down();
      await page.mouse.move(line.x + 40, line.y + 150, { steps: 5 });
      await page.mouse.up();
      await expect.poll(height).toBeLessThan(before - 100);
      if (process.env['STILI_SHOT']) await page.screenshot({ path: process.env['STILI_SHOT'] });

      await page.getByTestId('agents-fold').click();
      await expect(list).toBeHidden();
      await expect(page.getByTestId('agents-fold')).toContainText('30');
    } finally {
      await f.app.close().catch(() => undefined);
    }
  } finally {
    await stili.close();
  }
});
