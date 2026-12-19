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

const deps = {
  service: {
    spaceOfSession: () => ({ name: 'Arctri', branch: 'main', path: '/work/Arctri' }),
    listAgents: () => [{ id: 's1', agent: 'claude-code', state: 'working', title: 't', mine: false, you: true }]
  },
  cwdOf: () => undefined,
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
    for (const d of [join(home, '.claude/skills/arctri'), join(proj, '.claude/skills/arctri')]) {
      expect(readFileSync(join(d, 'SKILL.md'), 'utf8')).toContain('arctri __internal skill');
      expect(readFileSync(join(d, '.gitignore'), 'utf8')).toBe('*\n');
    }
    expect((await arctri(['skill', 'status'], h, proj)).out.match(/^installed/gm)).toHaveLength(2);
    expect((await arctri(['skill', 'remove'], h, proj)).code).toBe(0);
    expect(existsSync(join(home, '.claude/skills/arctri'))).toBe(false);
    expect(existsSync(join(proj, '.claude/skills/arctri'))).toBe(false);

    const own = join(proj, '.claude/skills/arctri');
    mkdirSync(own, { recursive: true });
    writeFileSync(join(own, 'SKILL.md'), 'my own skill');
    expect((await arctri(['skill', 'setup'], h, proj)).out).toMatch(/skipped/);
    expect(readFileSync(join(own, 'SKILL.md'), 'utf8')).toBe('my own skill');
    await arctri(['skill', 'remove'], h, proj);
    expect(readFileSync(join(own, 'SKILL.md'), 'utf8')).toBe('my own skill');
  });
});
