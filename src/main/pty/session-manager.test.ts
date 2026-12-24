import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it, vi } from 'vitest';
import { encodeB64 } from '@shared/osc/protocol';
import type { ShellProfile } from '@shared/types/env';
import { FOLDER_MISSING, type SessionInfo, type SessionSpec } from '@shared/types/session';
import type { PtyBackend, PtyProcess, PtySpawnOptions } from './pty-backend';
import { SessionManager, type FinishedCommand, type SessionManagerDeps } from './session-manager';

class FakePty implements PtyProcess {
  pid = 4242;
  written: string[] = [];
  killed = false;
  paused = false;
  private data: Array<(d: string) => void> = [];
  private exit: Array<(e: { exitCode: number }) => void> = [];
  onSpawn(cb: (pid: number) => void) { queueMicrotask(() => cb(this.pid)); }
  private err: Array<(m: string) => void> = [];
  onError(cb: (m: string) => void) { this.err.push(cb); }
  emitError(m: string) { this.err.forEach((f) => f(m)); }
  onData(cb: (d: string) => void) { this.data.push(cb); }
  onExit(cb: (e: { exitCode: number }) => void) { this.exit.push(cb); }
  write(d: string) { this.written.push(d); }
  resize() {}
  pause() { this.paused = true; }
  resume() { this.paused = false; }
  kill() { this.killed = true; queueMicrotask(() => this.emitExit(0)); }
  emit(d: string) { this.data.forEach((f) => f(d)); }
  emitExit(code: number) { this.exit.forEach((f) => f({ exitCode: code })); }
}

const profile: ShellProfile = {
  id: 'wsl:Ubuntu:bash', label: 'Ubuntu · bash', env: { kind: 'wsl', distro: 'Ubuntu' }, shell: 'bash',
  executable: 'C:\\wsl.exe', integration: 'blocks'
};

function setup(opts: { helloTimeoutMs?: number; profile?: ShellProfile; onAgentReport?: SessionManagerDeps['onAgentReport'] } = {}) {
  const pty = new FakePty();
  const infos: SessionInfo[] = [];
  const out: string[] = [];
  const cmds: FinishedCommand[] = [];
  const spawns: PtySpawnOptions[] = [];
  const backend: PtyBackend = { spawn: (o) => (spawns.push(o), pty) };
  const killed: number[] = [];
  const killedSync: number[] = [];
  const logs: Array<{ level: string; msg: string; detail?: Record<string, unknown> | undefined }> = [];
  const p = opts.profile ?? profile;
  const m = new SessionManager({
    backend,
    getProfile: (id) => (id === p.id ? p : undefined),
    toPosix: async () => '/mnt/x',
    onData: (_id, c) => out.push(c),
    onInfo: (i) => infos.push(i),
    onCommand: (c) => cmds.push(c),
    ...(opts.onAgentReport ? { onAgentReport: opts.onAgentReport } : {}),
    killTree: async (pid) => void killed.push(pid),
    killTreeSync: (pid) => void killedSync.push(pid),
    snapshotTrees: async () => new Map(), // the real one asks PowerShell on Windows, seconds per call
    busyPollMs: 0,
    log: (level, msg, detail) => logs.push({ level, msg, detail }),
    ...(opts.helloTimeoutMs ? { helloTimeoutMs: opts.helloTimeoutMs } : {})
  });
  return { m, pty, infos, out, cmds, spawns, killed, killedSync, logs, last: () => infos.at(-1)! };
}

const spec = { profileId: profile.id, kind: 'shell' as const, cols: 100, rows: 30 };
const osc = (nonce: string, b: string) => `\x1b]${b}\x07`;
const mark = (n: string, k: string, extra = '') => osc(n, `133;${k}${extra};aid=${n}`);
const hello = (n: string) => osc(n, `6973;${n};hello;bash;5.2;1`);
const cmd = (n: string, id: number, t: string) => osc(n, `6973;${n};cmd;${id};${encodeB64(t)}`);
const cwd = (n: string, p: string) => osc(n, `6973;${n};cwd;${encodeB64(p)}`);

describe('SessionManager', () => {
  it('spawns with the launch plan and exposes a per-session nonce', async () => {
    const { m, spawns } = setup();
    const info = await m.create(spec);
    expect(info.state).toBe('starting'); // becomes running once the PTY reports its pid
    await Promise.resolve();
    expect(m.get(info.id)).toMatchObject({ state: 'running', pid: 4242 });
    expect(info.nonce).toMatch(/^[0-9a-f]{24}$/);
    expect(spawns[0]!.cols).toBe(100);
    expect(spawns[0]!.env['ARCTRI_NONCE']).toBe(info.nonce);
    const second = await m.create(spec);
    expect(second.nonce).not.toBe(info.nonce);
  });

  it('resumes a PTY left paused by a page that will never acknowledge', async () => {
    const { m, pty } = setup();
    const { id } = await m.create(spec);
    pty.emit('x'.repeat(3 * 1024 * 1024));
    expect(pty.paused).toBe(true);
    m.resetFlow(id);
    expect(pty.paused).toBe(false);
    expect(() => m.resetFlow('nope')).not.toThrow();
  });

  it('follows the shell through hello, prompt, command, finish, and records history', async () => {
    const { m, pty, last, cmds } = setup();
    const { nonce: n } = await m.create(spec);
    pty.emit(hello(n) + cwd(n, '/home/me/proj') + mark(n, 'A') + mark(n, 'B'));
    expect(last()).toMatchObject({ integration: 'active', phase: 'editing', cwd: { env: 'wsl', distro: 'Ubuntu', path: '/home/me/proj' } });
    expect(last().title).toBe('Ubuntu · bash · proj');
    pty.emit(cmd(n, 1, 'ls ผู้ใช้') + mark(n, 'C'));
    expect(last().phase).toBe('executing');
    pty.emit('out\r\n' + mark(n, 'D', ';2') + mark(n, 'A') + mark(n, 'B'));
    expect(last().phase).toBe('editing');
    expect(cmds).toHaveLength(1);
    expect(cmds[0]).toMatchObject({ command: 'ls ผู้ใช้', exitCode: 2, profileId: profile.id });
    expect(cmds[0]!.cwd).toEqual({ env: 'wsl', distro: 'Ubuntu', path: '/home/me/proj' });
  });

  it('forwards the PTY bytes unchanged, even when a sequence is split across chunks', async () => {
    const { m, pty, out, last } = setup();
    const { nonce: n } = await m.create(spec);
    const stream = hello(n) + 'plain text สวัสดี\r\n' + mark(n, 'A') + mark(n, 'B');
    for (let i = 0; i < stream.length; i += 5) pty.emit(stream.slice(i, i + 5));
    await new Promise((r) => setTimeout(r, 30));
    expect(out.join('')).toBe(stream);
    expect(last().integration).toBe('active');
  });

  it('ignores forged integration sequences (wrong nonce)', async () => {
    const { m, pty, last, cmds } = setup();
    await m.create(spec);
    pty.emit(hello('evil') + cmd('evil', 1, 'rm -rf /') + mark('evil', 'C') + mark('evil', 'D', ';0'));
    expect(last().integration).toBe('pending');
    expect(last().phase).toBe('unknown');
    expect(cmds).toHaveLength(0);
  });

  it('only accepts a command at a prompt, and only with active integration', async () => {
    const { m, pty } = setup();
    const { id, nonce: n } = await m.create(spec);
    expect(m.submitCommand(id, 'ls')).toEqual({ ok: false, reason: 'no-integration' });
    pty.emit(hello(n) + mark(n, 'A') + mark(n, 'B'));
    expect(m.submitCommand(id, 'ls')).toEqual({ ok: true });
    expect(pty.written.join('')).toContain('ls\r');
    pty.emit(cmd(n, 1, 'ls') + mark(n, 'C'));
    expect(m.submitCommand(id, 'pwd')).toEqual({ ok: false, reason: 'not-at-prompt' });
  });

  it('marks integration unavailable when the shell never says hello, and degraded after repeated anomalies', async () => {
    const a = setup({ helloTimeoutMs: 20 });
    await a.m.create(spec);
    await new Promise((r) => setTimeout(r, 60));
    expect(a.last().integration).toBe('unavailable');

    const b = setup();
    const { nonce: n } = await b.m.create(spec);
    b.pty.emit(hello(n) + mark(n, 'D', ';0') + mark(n, 'D', ';0') + mark(n, 'D', ';0'));
    expect(b.last().integration).toBe('degraded');
  });

  it('accepts a hello that arrives after the timeout and recovers into block mode', async () => {
    const t = setup({ helloTimeoutMs: 20 });
    const { nonce: n } = await t.m.create(spec);
    await new Promise((r) => setTimeout(r, 60));
    expect(t.last().integration).toBe('unavailable');
    t.pty.emit(hello(n) + mark(n, 'A') + mark(n, 'B'));
    expect(t.last()).toMatchObject({ integration: 'active', phase: 'editing' });
  });

  it('cmd.exe style profiles never claim blocks and keep the working folder', async () => {
    const cmdProfile: ShellProfile = { ...profile, id: 'cmd', env: { kind: 'windows' }, shell: 'cmd', integration: 'cwd-only' };
    const t = setup({ profile: cmdProfile });
    const { nonce: n } = await t.m.create({ ...spec, profileId: 'cmd' });
    expect(t.last()).toMatchObject({ integration: 'unavailable', presentation: 'classic' });
    t.pty.emit(osc(n, `6973;${n};cwdp;C:\\Users\\ผู้ใช้\\proj`));
    expect(t.last().cwd).toEqual({ env: 'windows', path: 'C:\\Users\\ผู้ใช้\\proj' });
  });

  it('reports exit, finishes a running command as unknown and removes the session on close', async () => {
    const { m, pty, last, cmds } = setup();
    const { id, nonce: n } = await m.create(spec);
    pty.emit(hello(n) + mark(n, 'A') + mark(n, 'B') + cmd(n, 1, 'sleep 100') + mark(n, 'C'));
    pty.emitExit(137);
    expect(last()).toMatchObject({ state: 'exited', exit: { code: 137 }, phase: 'unknown' });
    expect(cmds[0]).toMatchObject({ command: 'sleep 100' });
    await m.close(id);
    expect(m.list()).toHaveLength(0);
  });

  it('the activity of an agent names the tab; it goes after a tool call, but not between two that follow each other', async () => {
    vi.useFakeTimers();
    try {
      const { m, pty, last } = setup();
      const { id, nonce: n } = await m.create(spec);
      pty.emit(hello(n) + mark(n, 'A') + mark(n, 'B'));
      m.setActivity(id, 'Show disk space');
      expect(last().agentActivity).toBeUndefined(); // no agent runs in this tab: nothing to show
      pty.emit(cmd(n, 1, 'claude') + mark(n, 'C'));
      m.setActivity(id, 'Show disk space');
      expect(last().agentActivity).toBe('Show disk space');
      m.setActivity(id, null); // PostToolUse
      expect(last().agentActivity).toBe('Show disk space'); // held for a moment
      m.setActivity(id, 'Edit foo.ts'); // the next tool follows at once
      vi.advanceTimersByTime(5000);
      expect(last().agentActivity).toBe('Edit foo.ts');
      m.setActivity(id, null);
      vi.advanceTimersByTime(1300);
      expect(last().agentActivity).toBeUndefined();
    } finally {
      vi.useRealTimers();
    }
  });

  it('hands an OSC 7501 report to the status service only from a tab that runs an agent and carries its nonce', async () => {
    const reports: unknown[] = [];
    const { m, pty } = setup({ onAgentReport: (id, agent, r) => void reports.push([agent, r]) });
    const { nonce: n } = await m.create(spec);
    const report = (nonce: string, state: string, extra = '') => `\x1b]7501;nonce=${nonce};state=${state}${extra}\x07`;
    pty.emit(hello(n) + mark(n, 'A') + mark(n, 'B'));
    pty.emit(report(n, 'working')); // a plain shell: ordinary output, not an agent
    expect(reports).toEqual([]);
    pty.emit(cmd(n, 1, 'claude') + mark(n, 'C'));
    pty.emit(report('forged', 'blocked'));
    expect(reports).toEqual([]);
    pty.emit(report(n, 'blocked', ';msg=need%20OK'));
    expect(reports).toEqual([['claude-code', { state: 'blocked', message: 'need OK' }]]);
  });

  it('marks the tab while an agent CLI typed in the shell is running, and clears it afterwards', async () => {
    const { m, pty, last } = setup();
    const { nonce: n } = await m.create(spec);
    pty.emit(hello(n) + mark(n, 'A') + mark(n, 'B'));
    pty.emit(cmd(n, 1, 'cd proj && claude --resume') + mark(n, 'C'));
    expect(last().runningAgent).toMatchObject({ agentId: 'claude-code', command: 'cd proj && claude --resume' });
    pty.emit(mark(n, 'D', ';0') + mark(n, 'A') + mark(n, 'B'));
    expect(last().runningAgent).toBeUndefined();
    pty.emit(cmd(n, 2, 'claude -p hi') + mark(n, 'C'));
    expect(last().runningAgent).toBeUndefined();
    pty.emit(mark(n, 'D', ';0') + mark(n, 'A') + mark(n, 'B') + cmd(n, 3, 'codex') + mark(n, 'C'));
    expect(last().runningAgent?.agentId).toBe('codex');
    pty.emitExit(0);
    expect(last().runningAgent).toBeUndefined();
  });

  it('sees an agent started through an alias, without keeping what the alias expands to', async () => {
    const { m, pty, last, cmds, infos } = setup();
    const { nonce: n } = await m.create(spec);
    const aliased = osc(n, `6973;${n};cmd;1;${encodeB64('claude-work')};${encodeB64('TOKEN=s3cret claude')}`);
    pty.emit(hello(n) + mark(n, 'A') + mark(n, 'B') + aliased + mark(n, 'C'));
    expect(last().runningAgent).toMatchObject({ agentId: 'claude-code', command: 'claude-work', viaAlias: { name: 'claude-work' } });
    pty.emit(mark(n, 'D', ';0') + mark(n, 'A') + mark(n, 'B'));
    expect(cmds[0]).toMatchObject({ command: 'claude-work' });
    expect(JSON.stringify([infos, cmds])).not.toContain('s3cret');
  });

  it('an agent names its session with its window title; a plain shell does not', async () => {
    const { m, pty, last } = setup();
    const { nonce: n } = await m.create(spec);
    const title = (t: string) => `\x1b]0;${t}\x07`;
    pty.emit(hello(n) + mark(n, 'A') + mark(n, 'B') + title('some shell title'));
    expect(last().agentTopic).toBeUndefined();
    pty.emit(cmd(n, 1, 'claude') + mark(n, 'C') + title('✳ Fix tab status'));
    expect(last().agentTopic).toBe('Fix tab status');
    pty.emit(title('⠂ Fix tab status')); // same subject, other spinner frame
    expect(last().agentTopic).toBe('Fix tab status');
    pty.emit(title('◑ Another subject'));
    expect(last().agentTopic).toBe('Another subject'); // follows the conversation
    pty.emit(title('✳ Claude Code'));
    expect(last().agentTopic).toBeUndefined(); // /clear: the generic name means no subject, the tab's own name is back
    pty.emit(title('◐ Fresh subject'));
    expect(last().agentTopic).toBe('Fresh subject');
    pty.emit(mark(n, 'D', ';0') + mark(n, 'A') + mark(n, 'B'));
    expect(last().agentTopic).toBeUndefined();
  });

  it('close kills the process and resolves', async () => {
    const { m, pty } = setup();
    const { id } = await m.create(spec);
    await m.close(id);
    expect(pty.killed).toBe(true);
    expect(m.get(id)).toBeUndefined();
  });

  it('closing a live tab does not report its exit (the window would show it again for a moment)', async () => {
    const { m, infos } = setup();
    const { id } = await m.create(spec);
    await m.close(id);
    expect(infos.some((i) => i.id === id && i.state === 'exited')).toBe(false);
  });

  it('a crashed PTY worker fails the tab clearly: output is delivered, the running command is finished, the shell tree is ended', async () => {
    vi.useFakeTimers();
    try {
      const { m, pty, last, cmds, out, killed, logs } = setup();
      const { nonce: n, id } = await m.create(spec);
      await vi.advanceTimersByTimeAsync(1);
      pty.emit(hello(n) + mark(n, 'A') + mark(n, 'B') + cmd(n, 1, 'make build') + mark(n, 'C') + 'last words');
      pty.emitError('PTY worker stopped unexpectedly (code 3221225477)');
      expect(last()).toMatchObject({ state: 'failed', phase: 'unknown', exit: { code: null, reason: expect.stringContaining('stopped unexpectedly') } });
      expect(out.join('')).toContain('last words'); // buffered output is not thrown away
      expect(cmds.map((c) => c.command)).toEqual(['make build']); // the running block is closed and kept in history
      expect(killed).toEqual([4242]); // nothing is left running that no tab can show
      expect(logs.some((l) => l.level === 'error' && l.msg === 'pty failed')).toBe(true);
      // closing the failed tab does not try again and does not wait
      await m.close(id);
      expect(killed).toEqual([4242]);
      expect(pty.killed).toBe(false);
      expect(m.get(id)).toBeUndefined();
    } finally {
      vi.useRealTimers();
    }
  });

  it('when closing everything runs out of time, what is still alive is ended before the app exits', async () => {
    const { m, pty, killedSync } = setup();
    pty.kill = () => undefined; // a shell that ignores the hang-up
    await m.create(spec);
    await Promise.resolve();
    await m.closeAll(40);
    expect(killedSync).toEqual([4242]);
  });

  it('a tab without block integration counts as busy while a program runs below its shell', async () => {
    vi.useFakeTimers();
    try {
      const trees = new Map<number, Array<{ pid: number; startedAt: string }>>();
      const cmdProfile: ShellProfile = { id: 'cmd', label: 'Command Prompt', env: { kind: 'windows' }, shell: 'cmd', executable: 'cmd.exe', integration: 'none' };
      const pty = new FakePty();
      const m = new SessionManager({
        backend: { spawn: () => pty }, getProfile: () => cmdProfile, toPosix: async () => '/x', onData: () => {}, onInfo: () => {},
        busyPollMs: 1000, snapshotTrees: async () => trees
      });
      const { id } = await m.create({ profileId: 'cmd', kind: 'shell', cols: 80, rows: 24 });
      await vi.advanceTimersByTimeAsync(1);
      trees.set(4242, [{ pid: 4242, startedAt: '1' }]);
      await vi.advanceTimersByTimeAsync(1100);
      expect(m.isBusy(id)).toBe(false); // just the shell
      trees.set(4242, [{ pid: 4242, startedAt: '1' }, { pid: 5000, startedAt: '2' }]);
      await vi.advanceTimersByTimeAsync(1100);
      expect(m.isBusy(id)).toBe(true);
      expect(m.busyCount()).toBe(1);
      await m.closeAll(10);
    } finally {
      vi.useRealTimers();
    }
  });

  it('a failure while the tab is being closed is not reported to the window', async () => {
    const { m, pty, infos } = setup();
    const { id } = await m.create(spec);
    const p = m.close(id);
    pty.emitError('boom');
    await p;
    expect(infos.some((i) => i.id === id && i.state === 'failed')).toBe(false);
  });

  it('reports a spawn failure as a failed session instead of throwing', async () => {
    const m = new SessionManager({
      backend: { spawn: () => { throw new Error('spawn ENOENT'); } },
      getProfile: () => profile, toPosix: async () => '/mnt/x', onData: () => {}, onInfo: () => {}
    });
    const info = await m.create(spec);
    expect(info.state).toBe('failed');
    expect(info.exit?.reason).toContain('ENOENT');
  });

  it('rejects unknown profiles and agent launches that are not configured', async () => {
    const { m } = setup();
    await expect(m.create({ ...spec, profileId: 'nope' })).rejects.toThrow('Unknown profile');
    await expect(m.create({ ...spec, kind: 'agent' })).rejects.toThrow();
  });

  it('renames: user titles stick, an empty title returns to automatic', async () => {
    const { m, last } = setup();
    const { id } = await m.create(spec);
    m.rename(id, '  build server  ');
    expect(last()).toMatchObject({ title: 'build server', titleSource: 'user' });
    m.rename(id, '   ');
    expect(last().titleSource).toBe('auto');
  });
});

describe('SessionManager: the folder a session starts in', () => {
  const local = { ...profile, id: 'local:bash', env: { kind: 'local' as const }, executable: '/bin/bash', integration: 'cwd-only' as const };
  const inTemp = (name: string) => ({ env: 'local' as const, path: join(tmpdir(), name) as never });
  const start = (cwd: SessionSpec['cwd']) => ({ profileId: local.id, kind: 'shell' as const, cols: 80, rows: 24, ...(cwd ? { cwd } : {}) });

  it('does not start a shell in a folder that is gone, and says why in the log', async () => {
    const { m, spawns, logs } = setup({ profile: local });
    const gone = inTemp(`arctri-gone-${process.pid}-${Date.now()}`);
    await expect(m.create(start(gone))).rejects.toThrow(FOLDER_MISSING);
    expect(spawns).toHaveLength(0);
    expect(m.list()).toHaveLength(0);
    expect(logs).toContainEqual(expect.objectContaining({ level: 'warn', msg: 'folder missing', detail: expect.objectContaining({ code: 'ENOENT' }) }));
  });

  it('treats a file in place of the folder as gone too', async () => {
    const { m, spawns } = setup({ profile: local });
    const dir = mkdtempSync(join(tmpdir(), 'arctri-file-'));
    const file = join(dir, 'not-a-folder');
    writeFileSync(file, '');
    try {
      await expect(m.create(start({ env: 'local', path: file as never }))).rejects.toThrow(FOLDER_MISSING);
      expect(spawns).toHaveLength(0);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it('starts as usual in a folder that exists, and when no folder is asked for', async () => {
    const { m, spawns } = setup({ profile: local });
    const dir = mkdtempSync(join(tmpdir(), 'arctri-dir-'));
    try {
      await m.create(start({ env: 'local', path: dir as never }));
      await m.create(start(undefined));
      expect(spawns).toHaveLength(2);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it('leaves a WSL folder to the distribution', async () => {
    const { m, spawns } = setup();
    await m.create({ ...spec, cwd: { env: 'wsl', distro: 'Ubuntu', path: '/home/nobody/gone' as never } });
    expect(spawns).toHaveLength(1);
  });

  it('logs how long a shell lived and where it was asked to start when it exits', async () => {
    const { m, pty, logs } = setup({ profile: local });
    const dir = mkdtempSync(join(tmpdir(), 'arctri-exit-'));
    try {
      await m.create(start({ env: 'local', path: dir as never }));
      pty.emitExit(1);
      const exited = logs.find((l) => l.msg === 'pty exited');
      expect(exited?.detail).toMatchObject({ code: 1, cwd: dir, closing: false, lifetimeMs: expect.any(Number) });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe('SessionManager: the folder of an agent tab', () => {
  const agentManager = (env: SessionInfo['env'], planCwd: string) => {
    const pty = new FakePty();
    return new SessionManager({
      backend: { spawn: () => pty }, getProfile: () => undefined, toPosix: async () => '/mnt/x', onData: () => {}, onInfo: () => {},
      busyPollMs: 0, killTree: async () => {}, killTreeSync: () => {}, snapshotTrees: async () => new Map(),
      agentLaunch: async () => ({ plan: { file: 'claude', args: [], cwd: planCwd, env: {} }, env, title: 'Claude', agentId: 'claude-code' })
    });
  };
  const agent = { profileId: 'x', kind: 'agent' as const, cols: 80, rows: 24 };

  it('is the folder the agent was started in, so the file panel has something to show', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'arctri-agent-'));
    try {
      const info = await agentManager({ kind: 'local' }, dir).create({ ...agent, cwd: { env: 'local', path: dir as never } });
      expect(info.cwd).toEqual({ env: 'local', path: dir });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it('is where it actually started when no folder was asked for', async () => {
    const info = await agentManager({ kind: 'local' }, tmpdir()).create(agent);
    expect(info.cwd).toEqual({ env: 'local', path: tmpdir() });
  });

  it('is the Linux folder for WSL, never the Windows folder wsl.exe was spawned in', async () => {
    const env = { kind: 'wsl' as const, distro: 'Ubuntu' };
    const asked = { env: 'wsl' as const, distro: 'Ubuntu', path: '/home/u/proj' as never };
    expect((await agentManager(env, 'C:\\Users\\u').create({ ...agent, cwd: asked })).cwd).toEqual(asked);
    expect((await agentManager(env, 'C:\\Users\\u').create(agent)).cwd).toBeUndefined();
  });
});
