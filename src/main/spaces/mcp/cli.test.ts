import { execFile } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { promisify } from 'node:util';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { SpaceMcpServer } from './server';
import type { ToolDeps } from './tools';

const run = promisify(execFile);
const script = join(import.meta.dirname, '../../../../resources/bin/arctri');
const calls: unknown[] = [];

const wt = { id: 'w1', name: 'fix', branch: 'task/fix', baseBranch: 'main', createdBy: 's1', state: 'active', sessionIds: [], repoRoot: { env: 'local', path: '/work/Arctri' }, kind: 'worktree' };
const ok = <T>(value: T) => ({ ok: true as const, value });
const deps = {
  service: {
    create: (o: unknown) => (calls.push(['create', o]), Promise.resolve(ok(wt))),
    get: () => wt,
    list: () => [wt],
    canManage: () => true,
    diff: () => Promise.resolve(ok({ files: ['a.ts'] })),
    diffText: () => Promise.resolve(ok('diff --git a/a.ts')),
    merge: (id: string) => (calls.push(['merge', id]), Promise.resolve({ ok: true as const })),
    remove: (id: string, force: boolean) => (calls.push(['remove', id, force]), Promise.resolve(ok(undefined))),
    spaceOfSession: () => ({ name: 'Arctri', branch: 'main', path: '/work/Arctri', repoRoot: { env: 'local', path: '/work/Arctri' } }),
    listAgents: () => [{ id: 's1', agent: 'claude-code', state: 'working', title: 't', mine: false, you: true }]
  },
  cwdOf: () => ({ env: 'local', path: '/work/Arctri' }),
  statusOf: () => 'working',
  report: (id: string, r: unknown) => (calls.push(['report', id, r]), true),
  notify: (id: string, t: string, b: string) => (calls.push(['notify', id, t, b]), true)
} as unknown as ToolDeps;

describe('the arctri command', () => {
  const srv = new SpaceMcpServer(deps);
  let env: Record<string, string>;
  beforeAll(async () => {
    await srv.start();
    env = { PATH: process.env['PATH'] ?? '', ARCTRI_MCP_URL: srv.url, ARCTRI_MCP_TOKEN: srv.issue('s1') };
  });
  afterAll(() => srv.stop());

  const arctri = (args: string[], over: Record<string, string> = {}, cwd?: string) =>
    run('sh', [script, ...args], { env: { ...env, ...over }, ...(cwd ? { cwd } : {}) }).then((r) => ({ code: 0, out: r.stdout, err: r.stderr }), (e: { code: number; stdout: string; stderr: string }) => ({ code: e.code, out: e.stdout, err: e.stderr }));

  it('reports a status with a message that has spaces and quotes, through the same tool as MCP', async () => {
    const r = await arctri(['status', 'blocked', 'need', 'your "OK" now']);
    expect(r.code).toBe(0);
    expect(calls.at(-1)).toEqual(['report', 's1', { state: 'blocked', message: 'need your "OK" now' }]);
  });

  it('sends a notification, lists agents and says who it is', async () => {
    expect((await arctri(['notify', 'Build done', '42 tests'])).code).toBe(0);
    expect(calls.at(-1)).toEqual(['notify', 's1', 'Build done', '42 tests']);
    expect(JSON.parse((await arctri(['agents'])).out)).toEqual([expect.objectContaining({ id: 's1', you: true })]);
    expect(JSON.parse((await arctri(['whoami', '--json'])).out)).toEqual({ session: 's1', workspace: 'Arctri', branch: 'main', cwd: '/work/Arctri', state: 'working' });
  });

  it('takes its options in any order, says what is missing, and never puts the token on a command line', async () => {
    const noValue = await arctri(['spawn', 'do it', '--agent']);
    expect(noValue.code).toBe(1);
    expect(noValue.err).toContain('--agent needs a value');
    expect((await arctri(['wait', '--until'])).err).toContain('--until needs a value');
    expect((await arctri(['spawn', '--bogus'])).err).toContain('unknown option');
    // the token travels on curl's stdin: the script must not pass it as an argument
    expect(readFileSync(script, 'utf8')).not.toMatch(/-H "Authorization: Bearer \$ARCTRI_MCP_TOKEN"/);
  });

  it('fails with a reason and a non-zero code', async () => {
    const bad = await arctri(['status', 'thinking']);
    expect(bad.code).toBe(1);
    expect(bad.err).toMatch(/Invalid arguments/);
    expect((await arctri(['status'])).code).toBe(1);
    const outside = await arctri(['whoami'], { ARCTRI_MCP_URL: '', ARCTRI_MCP_TOKEN: '' });
    expect(outside.code).toBe(1);
    expect(outside.err).toMatch(/not an Arctri tab/);
    expect((await arctri(['whoami'], { ARCTRI_MCP_TOKEN: 'a'.repeat(48) })).code).toBe(1);
    expect((await arctri(['nope'])).code).toBe(2);
  });

  it('prints the guide, and installs, reports and removes the stub skill without touching a skill that is not its own', async () => {
    expect((await arctri(['__internal', 'skill'])).out).toContain('arctri status');
    const home = mkdtempSync(join(tmpdir(), 'arctri-home-'));
    const proj = mkdtempSync(join(tmpdir(), 'arctri-proj-'));
    const h = { HOME: home };
    const setup = await arctri(['skill', 'setup'], h, proj);
    expect(setup.code).toBe(0);
    for (const d of [join(home, '.claude/skills/arctri'), join(proj, '.claude/skills/arctri'), join(home, '.claude/skills/arctri-spawn'), join(proj, '.claude/skills/arctri-worktree'), join(proj, '.claude/skills/arctri-merge'), join(home, '.claude/skills/arctri-help')]) {
      expect(readFileSync(join(d, 'SKILL.md'), 'utf8')).toContain('arctri __internal skill');
      expect(readFileSync(join(d, '.gitignore'), 'utf8')).toBe('*\n');
    }
    expect((await arctri(['skill', 'status'], h, proj)).out.match(/^installed/gm)).toHaveLength(10); // five skills, for the person and for the project
    expect((await arctri(['skill', 'remove'], h, proj)).code).toBe(0);
    expect(existsSync(join(home, '.claude/skills/arctri'))).toBe(false);
    expect(existsSync(join(proj, '.claude/skills/arctri'))).toBe(false);
    expect(existsSync(join(proj, '.claude/skills/arctri-worktree'))).toBe(false);
    expect(existsSync(join(home, '.claude/skills/arctri-help'))).toBe(false);

    const own = join(proj, '.claude/skills/arctri');
    mkdirSync(own, { recursive: true });
    writeFileSync(join(own, 'SKILL.md'), 'my own skill');
    expect((await arctri(['skill', 'setup'], h, proj)).out).toMatch(/skipped/);
    expect(readFileSync(join(own, 'SKILL.md'), 'utf8')).toBe('my own skill');
    await arctri(['skill', 'remove'], h, proj);
    expect(readFileSync(join(own, 'SKILL.md'), 'utf8')).toBe('my own skill');
  });

  it('hands coding work to a separate worktree and brings it back, with the same commands as the MCP tools', async () => {
    calls.length = 0;
    const out = await arctri(['spawn', 'fix the tab title', '--worktree', '--name', 'fix', '--base', 'main', '--agent', 'codex']);
    expect(out.code).toBe(0);
    expect(out.out).toContain('"id": "w1"');
    expect(calls).toContainEqual(['create', expect.objectContaining({ prompt: 'fix the tab title', name: 'fix', baseBranch: 'main', agentId: 'codex' })]);
    expect((await arctri(['worktrees'])).out).toContain('task/fix');
    expect((await arctri(['worktree', 'w1'])).out).toContain('a.ts');
    expect((await arctri(['diff', 'w1', '--full'])).out).toContain('diff --git');
    expect((await arctri(['diff', 'w1'])).out).toContain('"files"');
    expect((await arctri(['merge', 'w1'])).out).toContain('task/fix');
    expect(calls).toContainEqual(['merge', 'w1']);
    expect((await arctri(['discard', 'w1', '--force'])).code).toBe(0);
    expect(calls).toContainEqual(['remove', 'w1', true]);
    expect((await arctri(['spawn', 'x', '--name', 'n'])).err).toContain('for --worktree');
    expect((await arctri(['spawn', 'x', '--base'])).err).toContain('--base needs a value');
    expect((await arctri(['discard'])).err).toContain('usage');
  });

  it('prints the guide of each / command, and the main guide leads with the one question', async () => {
    for (const n of ['spawn', 'worktree', 'merge', 'help']) expect((await arctri(['__internal', 'skill', n])).out).toContain(`/arctri-${n}`);
    expect((await arctri(['__internal', 'skill', 'nope'])).code).toBe(1);
    expect((await arctri(['__internal', 'skill'])).out).toContain('will it edit files?');
  });
});
