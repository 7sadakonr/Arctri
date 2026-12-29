import { chmodSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { activeEditor, expect, test, waitForEditor } from './fixtures';

/** A stand-in for `claude` that reports through the hook script of its tab, as Claude Code would, and then stays up. */
function fakeClaude(): string {
  const bin = join(mkdtempSync(join(tmpdir(), 'arctri-team-')), 'claude');
  const send = (e: object) => `printf '%s' '${JSON.stringify({ session_id: 'L1', ...e })}' | sh "$ARCTRI_HOOK_SCRIPT" claude; sleep 0.3`;
  writeFileSync(bin, [
    '#!/bin/sh',
    send({ hook_event_name: 'SessionStart' }),
    send({ hook_event_name: 'UserPromptSubmit' }),
    send({ hook_event_name: 'TaskCreated', task_id: '1', task_subject: 'read the files' }),
    send({ hook_event_name: 'SubagentStart', agent_id: 'a1', agent_type: 'Explore' }),
    send({ hook_event_name: 'SubagentStart', agent_id: 'a2', agent_type: 'Plan' }),
    send({ hook_event_name: 'PermissionRequest', agent_id: 'a2', agent_type: 'Plan', tool_name: 'Bash' }),
    'sleep 60'
  ].join('\n'));
  chmodSync(bin, 0o755);
  return bin;
}

test.skip(process.platform === 'win32', 'hooks need a POSIX shell');

test('each subagent has a row with its state, and one that asks makes the tab ask', async ({ ad }) => {
  const { page } = ad;
  await waitForEditor(page);
  await activeEditor(page).fill(fakeClaude());
  await activeEditor(page).press('Enter');
  const rows = page.getByTestId('agent-teammate');
  await expect(rows).toHaveCount(2, { timeout: 30_000 });
  await expect(rows.nth(0)).toHaveAttribute('data-state', 'working');
  await expect(rows.nth(1)).toHaveAttribute('data-state', 'needs-approval');
  await expect(rows.nth(1)).toContainText('Bash');
  await expect(page.locator('[data-testid="agent-group"]')).toContainText(/blocked|รอคุณ/);
  await expect(page.getByTestId('agent-tasks')).toContainText('0/1');
  await page.getByTestId('agent-tasks').click();
  await expect(page.getByTestId('agent-task')).toContainText('read the files');
});
