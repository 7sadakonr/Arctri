import { chmodSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { active, expect, launch, runCommand, test, waitForEditor } from './fixtures';
import { waitScreen } from './helpers';

test.skip(process.platform !== 'darwin', 'uses zsh and its startup files');

/** `claude` stands in for an agent: first a long reply on the main screen, then (on Enter) the fullscreen (alternate) screen. */
function home() {
  const dir = mkdtempSync(join(tmpdir(), 'arctri-scrollbar-e2e-'));
  const bin = join(dir, 'bin');
  mkdirSync(bin);
  writeFileSync(
    join(bin, 'claude'),
    `#!/bin/sh
case " $* " in *" --version "*|*" --help "*) echo 1.0.0; exit 0 ;; esac
seq 1 300
echo MAIN-READY
read x
printf '\\033[?1049h\\033[HALT-READY\\n'
exec sleep 600
`
  );
  chmodSync(join(bin, 'claude'), 0o755);
  writeFileSync(join(dir, '.zshrc'), `export PATH='${bin}':/usr/bin:/bin\n`);
  return { HOME: dir, ZDOTDIR: dir, SHELL: '/bin/zsh', PATH: `${bin}:/usr/bin:/bin` };
}

test('an agent terminal has no scroll bar, on the main screen or the fullscreen one', async () => {
  const { app, page } = await launch(home());
  try {
    await waitForEditor(page);
    await runCommand(page, 'claude');
    await expect(active(page).getByTestId('agent-bar')).toBeVisible({ timeout: 20_000 });
    await waitScreen(page, 'MAIN-READY');
    const bars = active(page).locator('.xterm-host .scrollbar.vertical, .xterm-host .agent-scroll');
    const shown = () => bars.filter({ visible: true }).count();
    await expect.poll(shown).toBe(0);
    await active(page).locator('.xterm-host').hover(); // pointing or scrolling must not bring one up either
    await page.mouse.wheel(0, -600);
    await page.waitForTimeout(500);
    expect(await shown()).toBe(0);

    await active(page).locator('.xterm-helper-textarea').press('Enter');
    await waitScreen(page, 'ALT-READY');
    await page.mouse.wheel(0, -600);
    await page.waitForTimeout(800);
    await expect(active(page).locator('.agent-scroll')).toHaveCount(0);
    expect(await shown()).toBe(0);
  } finally {
    await app.close().catch(() => undefined);
  }
});
