import { execFile } from 'node:child_process';
import { chmodSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { SpaceMcpServer } from '../spaces/mcp/server';
import { toolList, type ToolDeps } from '../spaces/mcp/tools';

const hooks = join(import.meta.dirname, '../../../resources/plugin-marketplace/plugin/hooks');

/** Runs a hook script with a fake `arctri` first on the PATH: it answers the check and records what it was told. */
function setup(check: string) {
  const root = mkdtempSync(join(tmpdir(), 'arctri-hooks-'));
  writeFileSync(join(root, 'arctri'), `#!/bin/sh\nif [ "$2" = task-gate ]; then echo "$3" > "${root}/asked"; cat "${root}/check"; else echo "$*" >> "${root}/told"; fi\n`);
  chmodSync(join(root, 'arctri'), 0o755);
  writeFileSync(join(root, 'check'), check);
  const env = { PATH: `${root}:${process.env['PATH']}`, TMPDIR: root, ARCTRI_SESSION: 's', ARCTRI_MCP_URL: 'http://127.0.0.1:1/mcp' };
  const run = (script: string, input: object, extra: Record<string, string> = env) =>
    new Promise<{ code: number; out: string; err: string }>((resolve) => {
      const p = execFile('sh', [join(hooks, script)], { env: extra, cwd: root }, (e, out, err) => resolve({ code: e ? Number(e.code) : 0, out, err }));
      p.stdin!.end(JSON.stringify(input));
    });
  const done = (task: string, more: object = { teammate_name: 'alpha' }) => run('task-completed.sh', { hook_event_name: 'TaskCompleted', task_id: task, team_name: 'T', cwd: root, ...more });
  return { root, run, done, env };
}

describe.skipIf(process.platform === 'win32')('the hooks of the plugin', () => {
  it('say where Claude is, only inside Arctri', async () => {
    const { run, env } = setup('');
    expect((await run('session-start.sh', {})).out).toContain('--worktree');
    expect(await run('session-start.sh', {}, { PATH: env.PATH })).toMatchObject({ code: 0, out: '' });
  });

  it('let a passing task through and send a failing one back, three times at most', async () => {
    const { root, done } = setup('echo broken here; exit 1');
    const first = await done('1');
    expect(first.code).toBe(2);
    expect(first.err).toContain('broken here');
    expect((await done('1')).code).toBe(2);
    expect((await done('1')).code).toBe(0);
    expect(readFileSync(join(root, 'told'), 'utf8')).toContain('notify');
    expect(readFileSync(join(root, 'asked'), 'utf8').trim()).toBe(root); // the folder the teammate works in decides
    writeFileSync(join(root, 'check'), 'true');
    expect((await done('2')).code).toBe(0);
  });

  it('check nothing without a command, for the lead, or outside Arctri', async () => {
    const none = setup('');
    expect((await none.done('1')).code).toBe(0);
    const lead = setup('exit 1');
    expect((await lead.done('1', {})).code).toBe(0);
    expect((await lead.run('task-completed.sh', { teammate_name: 'a', task_id: '1' }, { PATH: lead.env.PATH })).code).toBe(0);
  });

  it('run one check at a time in a folder', async () => {
    const { done } = setup('[ ! -e busy ] || exit 1; touch busy; sleep 1; rm busy');
    expect((await Promise.all([done('1'), done('2')])).map((r) => r.code)).toEqual([0, 0]);
  }, 20_000);
});

describe.skipIf(process.platform === 'win32')('arctri __internal task-gate', () => {
  it('prints the command the app holds for the caller, without offering it as a tool', async () => {
    const server = new SpaceMcpServer({ taskGate: (id: string, dir: string) => (id === 'tab-1' && dir === '/p/app' ? 'npm test' : '') } as unknown as ToolDeps);
    await server.start();
    try {
      const out = await new Promise<string>((resolve, reject) => {
        execFile('sh', [join(hooks, '../../../bin/arctri'), '__internal', 'task-gate', '/p/app'],
          { env: { PATH: process.env['PATH'], ARCTRI_MCP_URL: server.url, ARCTRI_MCP_TOKEN: server.issue('tab-1') } },
          (e, o) => (e ? reject(e) : resolve(o)));
      });
      expect(out).toBe('npm test');
      expect(toolList().map((t) => t.name)).not.toContain('task_gate');
    } finally {
      server.stop();
    }
  });
});
