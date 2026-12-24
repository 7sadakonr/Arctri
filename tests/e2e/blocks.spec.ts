import { expectBlockText } from './fixtures';
import { activeBlocks, activeEditor, expect, expectNewTabSelected, runCommand, settled, test, waitForEditor } from './fixtures';
import { activeId, waitScreen, modKey } from './helpers';

const blocks = activeBlocks;
const run = runCommand;
const win = process.platform === 'win32';
const exit3 = win ? 'cmd /c exit 3' : "sh -c 'exit 3'";
const twoLines = win ? 'Write-Output "line one"; Write-Output "line two"' : 'echo "line one"; echo "line two"';
const fifteenRows = win ? '1..15 | ForEach-Object { "row $_" }' : 'for i in {1..15}; do echo "row $i"; done';
const thaiText = win ? 'Write-Output "สวัสดี น้ำ ผู้ใหญ่"' : 'echo "สวัสดี น้ำ ผู้ใหญ่"';
const bigOutput = win ? '1..20000 | % { "row $_" }' : 'for i in {1..20000}; do echo "row $i"; done';
const sleep60 = win ? 'Start-Sleep 60' : 'sleep 60';

test.describe(win ? 'command blocks (PowerShell 7)' : 'command blocks (default shell)', () => {
  test('exit codes, status, collapse, copy and rerun', async ({ ad }) => {
    const { page, app } = ad;
    await waitForEditor(page);
    await run(page, exit3);
    await settled(page, 1);
    await expect(blocks(page).first()).toContainText('exit 3');

    await run(page, twoLines);
    await settled(page, 2);
    const second = blocks(page).nth(1);
    await expectBlockText(second, 'line two');

    // copy command and copy output
    await second.hover();
    await second.getByRole('button', { name: /copy command/i }).click();
    await expect.poll(() => app.evaluate(({ clipboard }) => clipboard.readText())).toBe(twoLines);
    await second.getByRole('button', { name: /copy output/i }).click();
    // the Windows clipboard stores line breaks as CRLF
    await expect
      .poll(async () => (await app.evaluate(({ clipboard }) => clipboard.readText())).replace(/\r\n/g, '\n'))
      .toBe('line one\nline two');

    // rerun creates a fresh block with the same command
    await second.hover();
    await second.getByRole('button', { name: /run again/i }).click();
    await settled(page, 3);
    await expectBlockText(blocks(page).nth(2), 'line two');

    // output can be folded away and shown again
    await run(page, fifteenRows);
    await settled(page, 4);
    const long = blocks(page).nth(3);
    // the completion popup can stay open after submitting (the command ends in "done") and cover the block
    await activeEditor(page).press('Escape');
    await expect(page.getByRole('listbox')).toBeHidden();
    await expectBlockText(long, 'row 15');
    await long.getByRole('button', { name: /collapse/i }).click();
    await expect(long).not.toContainText('row 15');
    await long.getByRole('button', { name: /expand/i }).click();
    await expect(long).toContainText('row 15');
  });

  test('keyboard navigation between blocks', async ({ ad }) => {
    const { page } = ad;
    await waitForEditor(page);
    for (const [i, c] of ['echo a1', 'echo b2', 'echo c3'].entries()) {
      await run(page, c);
      // leave the blocks folded: clicking one open also selects it, and navigation must start with no selection
      await settled(page, i + 1, undefined, { expand: false });
    }
    await page.keyboard.press(`${modKey}+ArrowUp`);
    await page.keyboard.press(`${modKey}+ArrowUp`);
    await expect(blocks(page).nth(1)).toHaveClass(/ring-accent/);
    await page.keyboard.press(`${modKey}+ArrowDown`);
    await expect(blocks(page).nth(2)).toHaveClass(/ring-accent/);
  });

  test('multi-line input, Thai text and long output', async ({ ad }) => {
    const { page } = ad;
    await waitForEditor(page);
    const editor = activeEditor(page);
    await editor.fill(thaiText);
    await editor.press('Enter');
    await settled(page, 1);
    await expect(blocks(page).first()).toContainText('สวัสดี น้ำ ผู้ใหญ่');

    await run(page, bigOutput);
    await settled(page, 2, 60_000);
    await expectBlockText(blocks(page).nth(1), 'row 1');
    // the UI stays responsive: a new command still runs promptly afterwards
    const t0 = Date.now();
    await run(page, 'echo after-big');
    await settled(page, 3, 15_000);
    await expect(blocks(page).nth(2)).toContainText('after-big');
    expect(Date.now() - t0).toBeLessThan(10_000);
  });

  test('interrupting a long-running command with Stop', async ({ ad }) => {
    const { page } = ad;
    await waitForEditor(page);
    await run(page, sleep60);
    await expect(page.getByRole('button', { name: /stop/i })).toBeVisible({ timeout: 15_000 });
    await page.getByRole('button', { name: /stop/i }).click();
    await settled(page, 1, 20_000);
  });
});

test.describe('command blocks (WSL bash)', () => {
  test.skip(!win, 'WSL is only on Windows');

  test('opens from the menu, runs commands and shows a full-screen program', async ({ ad }) => {
    const { page } = ad;
    await page.getByRole('button', { name: /new tab/i }).nth(1).click();
    await page.getByRole('menuitem', { name: /Ubuntu · bash/ }).first().click();
    await expectNewTabSelected(page, 2);
    await waitForEditor(page, 60_000);
    await run(page, 'echo from-wsl && uname -s');
    await settled(page, 1);
    await expect(blocks(page).first()).toContainText('from-wsl');
    await expect(blocks(page).first()).toContainText('Linux');

    await run(page, 'less /etc/os-release');
    // the live terminal takes over while a full-screen program runs
    await waitScreen(page, 'NAME=', 20_000);
    await page.keyboard.press('q');
    await settled(page, 2, 20_000);
    await expect(blocks(page).nth(1)).toContainText(/interactive program/i);
    expect(await activeId(page)).toBeTruthy();
  });
});
