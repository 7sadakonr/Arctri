import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import { activeBlocks, activeEditor, expect, expectBlockText, test, waitForEditor } from './fixtures';

const MOD = process.platform === 'darwin' ? 'Meta' : 'Control';

test.skip(process.platform === 'win32', 'the Spaces rail is exercised on macOS and Linux paths here');

function repo(): string {
  const dir = join(mkdtempSync(join(tmpdir(), 'arctri-space-e2e-')), 'proj');
  execFileSync('git', ['init', '-q', '-b', 'main', dir]);
  writeFileSync(join(dir, 'a.txt'), '1\n');
  execFileSync('git', ['-C', dir, '-c', 'user.name=t', '-c', 'user.email=t@t', '-c', 'commit.gpgsign=false', 'add', '-A']);
  execFileSync('git', ['-C', dir, '-c', 'user.name=t', '-c', 'user.email=t@t', '-c', 'commit.gpgsign=false', 'commit', '-q', '-m', 'init']);
  return dir;
}

test('workspaces: one row per folder, worktrees an AI makes appear as rows, and tabs follow the workspace', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  const dir = repo();

  // a workspace is added the first time a tab opens in its folder
  const projectId = await page.evaluate(async (path) => {
    const r = await (window as unknown as { arctri: { spaces: { ensureProject(c: unknown): Promise<{ ok: true; value: { id: string } }> } } }).arctri.spaces.ensureProject({ env: 'local', path });
    return r.value.id;
  }, dir);
  const rows = page.getByTestId('space-row');
  const proj = rows.filter({ hasText: 'proj' }).first();
  await expect(proj).toBeVisible();

  // selecting a workspace that has no tabs opens a terminal in it
  await proj.click();
  await expect(page.locator('[role="tab"][data-tab-kind="session"]')).toHaveCount(1);
  await waitForEditor(page);

  // a worktree made behind the scenes (what an agent's space_create does) shows up as one more flat row
  await page.evaluate(async (id) => {
    await (window as unknown as { arctri: { spaces: { create(id: string): Promise<unknown> } } }).arctri.spaces.create(id);
  }, projectId);
  await expect(rows).toHaveCount(3, { timeout: 20_000 }); // the first tab's folder, proj, and the worktree
  // the worktree's own title (its folder path ends in `.worktrees/<name>`): the row of a worktree is the one that is neither home nor proj
  const worktree = rows.filter({ hasNot: page.getByText(new RegExp(`^(proj|${basename(homedir())})$`)) });
  await expect(worktree).toHaveCount(1);
  await expect(proj).toHaveAttribute('data-active', 'true'); // nothing switched by itself

  // clicking it shows its own tab only
  await worktree.click();
  await expect(worktree).toHaveAttribute('data-active', 'true');
  await expect(page.locator('[role="tab"][data-tab-kind="session"]')).toHaveCount(1);
  await waitForEditor(page);

  // its terminal has a port of its own, its name, and Arctri's MCP for a hand-typed claude or codex
  await activeEditor(page).fill('echo "P=$PORT S=$ARCTRI_SPACE M=${ARCTRI_MCP_URL:+yes} C=${ARCTRI_MCP_CONFIG:+yes}"');
  await activeEditor(page).press('Enter');
  await expectBlockText(activeBlocks(page).last(), /P=3010 S=\S+ M=yes C=yes/);

  // an agent in this terminal can reach the MCP server with the tab's token and sees its repository's tasks
  await activeEditor(page).fill(`curl -s -H "Authorization: Bearer $ARCTRI_MCP_TOKEN" -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"space_list","arguments":{}}}' "$ARCTRI_MCP_URL"`);
  await activeEditor(page).press('Enter');
  await expect(activeBlocks(page)).toHaveCount(2);
  await expectBlockText(activeBlocks(page).last(), /mine/);

  // the window follows the workspace: its name in the title bar and the window title
  await expect(page.getByTestId('location-space')).toHaveText(await worktree.getAttribute('data-space') as string);
  await expect.poll(() => page.title()).toContain(`${await worktree.getAttribute('data-space')} — Arctri`);

  // Ctrl/Cmd+1 picks the first tab of this workspace, not of the whole window
  await page.keyboard.press(`${MOD}+1`);
  await expect(worktree).toHaveAttribute('data-active', 'true');

  // the right-hand panel is each workspace's own: hide it here, and it is still open in the other one
  // (every tab keeps its own panel mounted; only the one of the tab in front is shown)
  const panel = page.locator('[data-active="true"] > [data-testid="file-panel"]');
  await expect(panel).toBeVisible();
  await page.keyboard.press(`${MOD}+Shift+E`);
  await expect(page.getByTestId('file-panel')).toHaveCount(0);
  await proj.click();
  await expect(panel).toBeVisible();
  await worktree.click();
  await expect(page.getByTestId('file-panel')).toHaveCount(0);

  // closing the last tab of a workspace leaves the workspace, with a button to open a terminal in it
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+w' : 'Control+Shift+w');
  await expect(page.getByTestId('space-empty')).toBeVisible();
  await expect(worktree).toHaveAttribute('data-active', 'true');
  await page.getByTestId('space-empty-open').click();
  await expect(page.locator('[role="tab"][data-tab-kind="session"]')).toHaveCount(1);
  await expect(worktree).toHaveAttribute('data-active', 'true');

  // an agent started by an agent opens in a pane beside the one that started it, and the focus stays where it was
  const state = () =>
    page.evaluate(() => {
      const t = (window as unknown as { __arctriTest: { activeId(): string; layout(): { groups: Record<string, unknown>; focused: string }; sessions(): Array<{ id: string; profileId: string; spaceId?: string }> } }).__arctriTest;
      const me = t.sessions().find((x) => x.id === t.activeId())!;
      return { me: me.id, profileId: me.profileId, panes: Object.keys(t.layout().groups).length, focused: t.layout().focused };
    });
  const before = await state();
  expect(before.panes).toBe(1);
  await page.evaluate(async ({ me, profileId, space }) => {
    await (window as unknown as { arctri: { sessions: { create(s: unknown): Promise<unknown> } } }).arctri.sessions.create({
      profileId, kind: 'shell', cols: 100, rows: 30, spaceId: space, placement: { beside: me, edge: 'right' }
    });
  }, { me: before.me, profileId: before.profileId, space: (await page.evaluate(() => (window as unknown as { __arctriTest: { spaces(): { active: string } } }).__arctriTest.spaces().active)) });
  await expect.poll(async () => (await state()).panes).toBe(2);
  const after = await state();
  expect(after.me).toBe(before.me); // the one in front is still the one that was
  expect(after.focused).toBe(before.focused);
  await expect(page.locator('[role="tab"][data-tab-kind="session"]')).toHaveCount(2); // one tab in each pane

  // and over MCP an agent can ask for the agents of its workspace (a plain shell has none to list; both panes are on screen, so use the parent's)
  const parentPane = page.locator(`[data-session="${before.me}"]`);
  await parentPane.getByTestId('command-editor').fill(`curl -s -H "Authorization: Bearer $ARCTRI_MCP_TOKEN" -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"agent_list","arguments":{}}}' "$ARCTRI_MCP_URL"`);
  await parentPane.getByTestId('command-editor').press('Enter');
  await expect(parentPane.locator('[data-block-id]').filter({ hasText: 'agent_list' })).toHaveCount(1);
  await expectBlockText(parentPane.locator('[data-block-id]').last(), '"text":"[]"');
  // close the extra pane again
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+w' : 'Control+Shift+w');

  // hiding the column leaves a strip that brings it back
  await page.keyboard.press(`${MOD}+Shift+B`);
  await expect(page.getByTestId('spaces-rail')).toHaveCount(0);
  await page.getByTestId('space-rail-show').click();
  await expect(page.getByTestId('spaces-rail')).toBeVisible();

  // back to the first workspace: its own tab returns
  await proj.click();
  await expect(proj).toHaveAttribute('data-active', 'true');
});

test('right-click: a git workspace can make a worktree by branch name, close it without deleting, and open it again', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  const dir = repo();
  await page.evaluate(async (path) => {
    await (window as unknown as { arctri: { spaces: { ensureProject(c: unknown): Promise<unknown> } } }).arctri.spaces.ensureProject({ env: 'local', path });
  }, dir);
  const rows = page.getByTestId('space-row');
  const proj = rows.filter({ hasText: /proj$/ }).first();
  await proj.click();
  await waitForEditor(page);
  // (Rename also shows its shortcut, so its name is matched by the start)
  const item = (name: string) => page.getByRole('menuitem', name === 'Rename' ? { name: /^Rename/ } : { name, exact: true });

  // a folder that is not a git repository only has Rename and Close
  await rows.filter({ hasText: basename(homedir()) }).first().click({ button: 'right' });
  await expect(item('Rename')).toBeVisible();
  await expect(item('Close')).toBeVisible();
  await expect(item('New worktree')).toHaveCount(0);
  await expect(item('Open worktree')).toHaveCount(0);
  await page.keyboard.press('Escape');

  // a git one has them all
  await proj.click({ button: 'right' });
  for (const name of ['Rename', 'New worktree', 'Open worktree', 'Close']) await expect(item(name)).toBeVisible();
  await item('New worktree').click();

  // it asks for the branch name first (a random one is filled in); a name of our own is used for the branch and the folder
  const branchField = page.getByTestId('worktree-branch');
  await expect(branchField).not.toHaveValue('');
  await branchField.fill('feature/menu');
  await branchField.press('Enter');
  const wt = rows.filter({ hasText: /feature-menu$/ });
  await expect(wt).toHaveCount(1, { timeout: 20_000 });
  await expect(wt).toHaveAttribute('data-active', 'true');
  expect(execFileSync('git', ['-C', dir, 'branch', '--list', 'feature/menu'], { encoding: 'utf8' })).toContain('feature/menu');
  const folder = `${dir}.worktrees/feature-menu`;
  expect(existsSync(folder)).toBe(true);

  // Close only takes it off the list: the folder and the branch stay
  await wt.click({ button: 'right' });
  await item('Close').click();
  await expect(wt).toHaveCount(0);
  expect(existsSync(folder)).toBe(true);
  expect(execFileSync('git', ['-C', dir, 'branch', '--list', 'feature/menu'], { encoding: 'utf8' })).toContain('feature/menu');

  // Open worktree lists the checkouts of the repository; filtering and Enter open the one we closed
  await proj.click({ button: 'right' });
  await item('Open worktree').click();
  await expect(page.getByText('Open worktree of proj')).toBeVisible();
  await expect(page.getByText('2 checkouts')).toBeVisible();
  await expect(page.getByTestId('worktree-item')).toHaveCount(2);
  await expect(page.getByText('main checkout')).toBeVisible();
  await page.getByTestId('worktree-filter').fill('menu');
  await expect(page.getByTestId('worktree-item')).toHaveCount(1);
  await page.getByTestId('worktree-filter').press('Enter');
  await expect(wt).toHaveCount(1, { timeout: 20_000 });
  await expect(wt).toHaveAttribute('data-active', 'true');
});

test('the same folder can be a workspace twice (Duplicate), and a worktree can be deleted from its menu', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  const dir = repo();
  const projectId = await page.evaluate(async (path) => {
    const r = await (window as unknown as { arctri: { spaces: { ensureProject(c: unknown): Promise<{ ok: true; value: { id: string } }> } } }).arctri.spaces.ensureProject({ env: 'local', path });
    return r.value.id;
  }, dir);
  const rows = page.getByTestId('space-row');
  const proj = rows.filter({ hasText: /proj$/ });
  await proj.first().click();
  await waitForEditor(page);
  const item = (name: string) => page.getByRole('menuitem', { name: new RegExp(`^${name}`) });

  // Duplicate: the same folder again, with its own terminal
  await proj.first().click({ button: 'right' });
  await item('Duplicate').click();
  const second = rows.filter({ hasText: /proj 2$/ });
  await expect(second).toHaveCount(1, { timeout: 20_000 });
  await expect(second).toHaveAttribute('data-active', 'true');
  await expect(page.locator('[role="tab"][data-tab-kind="session"]')).toHaveCount(1);
  // each has its own tab: going back to the first shows the first's one
  await rows.filter({ hasText: /proj$/ }).first().click();
  await expect(page.locator('[role="tab"][data-tab-kind="session"]')).toHaveCount(1);
  await expect(second).toHaveAttribute('data-active', 'false');
  // a worktree has no Duplicate
  await page.evaluate(async (id) => {
    await (window as unknown as { arctri: { spaces: { create(id: string, branch: string): Promise<unknown> } } }).arctri.spaces.create(id, 'to-delete');
  }, projectId);
  const wt = rows.filter({ hasText: /to-delete$/ });
  await expect(wt).toHaveCount(1, { timeout: 20_000 });
  const folder = `${dir}.worktrees/to-delete`;
  expect(existsSync(folder)).toBe(true);
  await wt.click({ button: 'right' });
  await expect(item('Duplicate')).toHaveCount(0);
  // Merge names the branch the worktree started from (not clicked here: it would start a real agent)
  await expect(item('Merge into main')).toBeVisible();
  await page.keyboard.press('Escape');
  await proj.first().click({ button: 'right' });
  await expect(item('Rename')).toBeVisible();
  await expect(item('Merge into')).toHaveCount(0);
  await page.keyboard.press('Escape');
  await wt.click({ button: 'right' });

  // Delete worktree removes the folder and the branch (nothing is uncommitted, so no question)
  await item('Delete worktree').click();
  await expect(wt).toHaveCount(0, { timeout: 20_000 });
  await expect.poll(() => existsSync(folder)).toBe(false);
  expect(execFileSync('git', ['-C', dir, 'branch', '--list', 'to-delete'], { encoding: 'utf8' }).trim()).toBe('');
});

test('settings: two alert sounds, each with its own Play and switch', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  await page.getByTestId('space-settings').click();
  await expect(page.getByText('An agent needs you')).toBeVisible();
  await expect(page.getByText('An agent finished')).toBeVisible();
  await page.evaluate(() => { (window as unknown as { __arctriSounds?: unknown[] }).__arctriSounds = []; });
  await page.getByTestId('play-attention').click();
  await page.getByTestId('play-done').click();
  const kinds = await page.evaluate(() => (window as unknown as { __arctriSounds: Array<{ kind: string }> }).__arctriSounds.map((s) => s.kind));
  expect(kinds).toEqual(['attention', 'done']);
  // each has a switch of its own
  const attention = page.getByRole('switch', { name: 'An agent needs you' });
  const done = page.getByRole('switch', { name: 'An agent finished' });
  await expect(attention).toBeChecked();
  await attention.click();
  await expect(attention).not.toBeChecked();
  await expect(done).toBeChecked();
});

test('cd moves the workspace with the tab: its name, path and window title follow the folder, unless the name was typed', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  const dir = repo();
  mkdirSync(join(dir, 'sub'));
  await page.evaluate(async (path) => {
    await (window as unknown as { arctri: { spaces: { ensureProject(c: unknown): Promise<unknown> } } }).arctri.spaces.ensureProject({ env: 'local', path });
  }, dir);
  const rows = page.getByTestId('space-row');
  const proj = rows.filter({ hasText: /proj$/ });
  await proj.first().click();
  await waitForEditor(page);
  const run = async (cmd: string) => {
    await activeEditor(page).fill(cmd);
    await activeEditor(page).press('Enter');
  };

  await run('cd sub');
  const sub = rows.filter({ hasText: /sub$/ });
  await expect(sub).toHaveCount(1, { timeout: 20_000 });
  await expect(page.getByTestId('location-space')).toHaveText('sub');
  await expect(page.getByTestId('location-path')).toContainText('/proj/sub');
  await expect.poll(() => page.title()).toBe('sub — Arctri');

  await run('cd ..');
  await expect(rows.filter({ hasText: /proj$/ })).toHaveCount(1, { timeout: 20_000 });
  await expect(rows.filter({ hasText: /sub$/ })).toHaveCount(0);

  // a name the person typed stays; the path in the title bar still follows
  await rows.filter({ hasText: /proj$/ }).first().click({ button: 'right' });
  await page.getByRole('menuitem', { name: /^Rename/ }).click();
  await page.getByRole('textbox', { name: 'Name' }).fill('My app');
  await page.keyboard.press('Enter');
  await expect(rows.filter({ hasText: /My app$/ })).toHaveCount(1);
  await run('cd sub');
  await expect(page.getByTestId('location-path')).toContainText('/proj/sub');
  await expect(rows.filter({ hasText: /My app$/ })).toHaveCount(1);
  await expect(page.getByTestId('location-space')).toHaveText('My app');
});

test('the list: a folder opened twice reads "proj", "proj 2"; the empty area has its own menu; the keyboard and a double click work', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  const dir = repo();
  const arctri = (fn: string) => fn;
  void arctri;
  await page.evaluate(async (path) => {
    const a = (window as unknown as { arctri: { spaces: { ensureProject(c: unknown): Promise<unknown>; addWorkspace(c: unknown): Promise<unknown> } } }).arctri.spaces;
    await a.ensureProject({ env: 'local', path });
    await a.addWorkspace({ env: 'local', path });
  }, dir);
  const rows = page.getByTestId('space-row');
  await expect(rows.filter({ hasText: /^Pproj$/ })).toHaveCount(1);
  await expect(rows.filter({ hasText: /^Pproj 2$/ })).toHaveCount(1);

  // the empty area under the rows: New workspace, Recent projects, Hide this column, Settings
  const list = page.getByTestId('space-list');
  await list.click({ button: 'right', position: { x: 30, y: 280 } });
  for (const name of [/^New workspace/, /^Hide this column/, /^Settings/]) await expect(page.getByRole('menuitem', { name })).toBeVisible();
  await page.keyboard.press('Escape');

  // Recent projects opens a folder that was opened before: here the one that already is a workspace is shown, not a third made
  await page.evaluate(async (path) => {
    const w = window as unknown as { arctri: { prefs: { set(p: unknown): Promise<unknown> } }; __arctriTest: { setPrefs(p: unknown): void } };
    w.__arctriTest.setPrefs(await w.arctri.prefs.set({ recentProjects: [{ env: 'local', path, openedAt: Date.now() }] }));
  }, dir);
  await list.click({ button: 'right', position: { x: 30, y: 280 } });
  await expect(page.getByText('Recent', { exact: true })).toBeVisible();
  await page.getByRole('menuitem', { name: /^proj/ }).click();
  await expect(rows.filter({ hasText: /proj/ })).toHaveCount(2);

  // Settings from the same menu
  await list.click({ button: 'right', position: { x: 30, y: 280 } });
  await page.getByRole('menuitem', { name: /^Settings/ }).click();
  await expect(page.getByText('An agent needs you')).toBeVisible();
  await page.keyboard.press('Escape');

  // a double click renames
  const first = rows.filter({ hasText: /^Pproj$/ });
  await first.dblclick();
  await expect(page.getByRole('textbox', { name: 'Name' })).toBeVisible();
  await page.keyboard.press('Escape');
  // (the click opened a terminal in that workspace, and a new terminal takes the focus: let it settle before using the keyboard)
  await waitForEditor(page);

  // the keyboard: arrows move between rows, F2 renames, Enter opens
  await first.focus();
  await page.keyboard.press('ArrowDown');
  await expect(rows.filter({ hasText: /^Pproj 2$/ })).toBeFocused();
  await page.keyboard.press('F2');
  await expect(page.getByRole('textbox', { name: 'Name' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(rows.filter({ hasText: /^Pproj 2$/ })).toBeFocused(); // the focus comes back to the row
  await page.keyboard.press('Enter');
  await expect(rows.filter({ hasText: /^Pproj 2$/ })).toHaveAttribute('data-active', 'true');
});

test('closing a workspace with a command running asks first', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  const dir = repo();
  await page.evaluate(async (path) => {
    await (window as unknown as { arctri: { spaces: { ensureProject(c: unknown): Promise<unknown> } } }).arctri.spaces.ensureProject({ env: 'local', path });
  }, dir);
  const rows = page.getByTestId('space-row');
  const proj = rows.filter({ hasText: /proj$/ });
  await proj.first().click();
  await waitForEditor(page);
  await activeEditor(page).fill('sleep 60');
  await activeEditor(page).press('Enter');
  // wait until the command is seen as running
  await expect.poll(() => page.evaluate(() => {
    const t = (window as unknown as { __arctriTest: { activeId(): string; sessions(): Array<{ id: string; phase: string }> } }).__arctriTest;
    return t.sessions().find((x) => x.id === t.activeId())?.phase;
  })).toBe('executing');

  // Cancel keeps it
  page.once('dialog', (d) => void d.dismiss());
  await proj.first().click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Close', exact: true }).click();
  await expect(proj).toHaveCount(1);
  // OK closes it
  let asked = '';
  page.once('dialog', (d) => {
    asked = d.message();
    void d.accept();
  });
  await proj.first().click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Close', exact: true }).click();
  await expect(proj).toHaveCount(0, { timeout: 20_000 });
  expect(asked).toMatch(/1 command/);
});

test('the "+" lists the folders opened lately, every way of opening one is remembered, and a click opens one', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  const dir = repo();
  const other = repo();
  await page.evaluate(async (path) => {
    await (window as unknown as { arctri: { spaces: { ensureProject(c: unknown): Promise<unknown> } } }).arctri.spaces.ensureProject({ env: 'local', path });
  }, dir);
  const rows = page.getByTestId('space-row');
  const proj = rows.filter({ hasText: /proj$/ });
  await proj.first().click();
  await waitForEditor(page);

  // Duplicate remembers the folder: it is in the list, marked as open
  await proj.first().click({ button: 'right' });
  await page.getByRole('menuitem', { name: /^Duplicate/ }).click();
  await expect(rows.filter({ hasText: /proj 2$/ })).toHaveCount(1, { timeout: 20_000 });
  await page.getByTestId('space-new').click();
  const menu = page.getByTestId('space-new-menu');
  await expect(menu).toBeVisible();
  await expect(menu.getByText('Recent', { exact: true })).toBeVisible();
  const mine = menu.getByTestId('recent-item').filter({ hasText: 'proj' });
  await expect(mine).toHaveCount(1);
  await expect(mine).toContainText('opened');
  await expect(menu.getByRole('menuitem', { name: /^Open a folder/ })).toBeVisible();
  // choosing one that is already open duplicates it
  await mine.click();
  await expect(rows.filter({ hasText: /proj 3$/ })).toHaveCount(1, { timeout: 20_000 });

  // a folder from the list that is not a workspace becomes one with a click
  await page.evaluate(async (path) => {
    const w = window as unknown as { arctri: { prefs: { get(): Promise<{ recentProjects: unknown[] }>; set(p: unknown): Promise<unknown> } }; __arctriTest: { setPrefs(p: unknown): void } };
    const cur = await w.arctri.prefs.get();
    w.__arctriTest.setPrefs(await w.arctri.prefs.set({ recentProjects: [{ env: 'local', path, openedAt: Date.now() }, ...cur.recentProjects] }));
  }, other);
  await page.getByTestId('space-new').click();
  await page.getByTestId('recent-item').first().click();
  // (a second repository that is also called "proj": the list reads "proj" … "proj 4")
  await expect(rows.filter({ hasText: /proj 4$/ })).toHaveCount(1, { timeout: 20_000 });

  // Close remembers it too: gone from the list of workspaces, found in the menu
  const last = rows.filter({ hasText: /proj 4$/ });
  await last.click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Close', exact: true }).click();
  await expect(last).toHaveCount(0);
  await page.getByTestId('space-new').click();
  await expect(page.getByTestId('recent-item').first()).toBeVisible();
});
