import { chmodSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { active, expect, launch, runCommand, test, waitForEditor } from './fixtures';

test.skip(process.platform !== 'darwin', 'uses zsh and its startup files');

/** A home of its own: `claude` is a stand-in that notes how it was started, and `claude-work` is an alias with its own account. */
function home() {
  const dir = mkdtempSync(join(tmpdir(), 'arctri-alias-e2e-'));
  const bin = join(dir, 'bin');
  mkdirSync(bin);
  const log = join(dir, 'claude.log');
  writeFileSync(log, '');
  writeFileSync(
    join(bin, 'claude'),
    `#!/bin/sh
case " $* " in *" --version "*|*" --help "*) echo 1.0.0; exit 0 ;; esac
echo "ACCOUNT=$ACCOUNT ARGS=$*" >> '${log}'
echo FAKE-AGENT ready
exec sleep 600
`
  );
  chmodSync(join(bin, 'claude'), 0o755);
  writeFileSync(join(dir, '.zshrc'), `export PATH='${bin}':/usr/bin:/bin\nalias claude-work='ACCOUNT=work claude'\n`);
  return {
    env: { HOME: dir, ZDOTDIR: dir, SHELL: '/bin/zsh', PATH: `${bin}:/usr/bin:/bin` },
    runs: () => readFileSync(log, 'utf8').split('\n').filter(Boolean)
  };
}

test('an alias of claude gets the agent bar and comes back through the same alias', async () => {
  const h = home();
  const first = await launch(h.env);
  try {
    await waitForEditor(first.page);
    await runCommand(first.page, 'claude-work');
    await expect(active(first.page).getByTestId('agent-bar')).toHaveAttribute('data-agent', 'claude-code', { timeout: 20_000 });
    await expect.poll(h.runs).toHaveLength(1);
    expect(h.runs()[0]).toMatch(/^ACCOUNT=work ARGS=--settings /); // its own account, and Arctri's status hooks
    await first.page.screenshot({ path: 'test-results/alias-agent-bar.png' });
    await first.page.waitForTimeout(2500); // the autosave runs a second after the last change
  } finally {
    await first.app.close().catch(() => undefined);
  }

  const second = await launch(h.env, first.userData);
  try {
    await expect.poll(h.runs, { timeout: 40_000 }).toHaveLength(2);
    expect(h.runs()[1]).toMatch(/^ACCOUNT=work ARGS=--settings .* --continue$/);
    await expect(active(second.page).getByTestId('agent-bar')).toHaveAttribute('data-agent', 'claude-code', { timeout: 20_000 });
    await second.page.waitForTimeout(3000); // nothing else may be started on the plain account
    expect(h.runs()).toHaveLength(2);
  } finally {
    await second.app.close().catch(() => undefined);
  }
});
