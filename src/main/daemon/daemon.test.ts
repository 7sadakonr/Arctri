import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import type { PtyBackend, PtyProcess, PtySpawnOptions } from '../pty/pty-backend';
import { DaemonClient } from './daemon-client';
import { DaemonServer } from './daemon-server';

class FakePty implements PtyProcess {
  pid = 4242;
  written: string[] = [];
  resized: Array<[number, number]> = [];
  killed = false;
  paused = false;
  private spawnCb: Array<(pid: number) => void> = [];
  private dataCb: Array<(d: string) => void> = [];
  private exitCb: Array<(e: { exitCode: number }) => void> = [];
  constructor(readonly opts: PtySpawnOptions) {
    queueMicrotask(() => this.spawnCb.forEach((f) => f(this.pid)));
  }
  onSpawn(cb: (pid: number) => void) { this.spawnCb.push(cb); }
  onError() { /* never fails */ }
  onData(cb: (d: string) => void) { this.dataCb.push(cb); }
  onExit(cb: (e: { exitCode: number }) => void) { this.exitCb.push(cb); }
  write(d: string) { this.written.push(d); }
  resize(c: number, r: number) { this.resized.push([c, r]); }
  pause() { this.paused = true; }
  resume() { this.paused = false; }
  kill() { this.killed = true; this.exitCb.forEach((f) => f({ exitCode: 0 })); }
  emit(d: string) { this.dataCb.forEach((f) => f(d)); }
}
class FakeBackend implements PtyBackend {
  ptys: FakePty[] = [];
  spawn(o: PtySpawnOptions): PtyProcess { const p = new FakePty(o); this.ptys.push(p); return p; }
}

const until = async (f: () => boolean, ms = 2000) => {
  const t0 = Date.now();
  while (!f()) {
    if (Date.now() - t0 > ms) throw new Error('timed out');
    await new Promise((r) => setTimeout(r, 10));
  }
};

const dirs: string[] = [];
const closers: Array<() => Promise<void> | void> = [];
afterEach(async () => {
  for (const c of closers.splice(0)) await c();
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

async function setup(extra: { idleExitMs?: number; onIdle?: () => void } = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'arctri-dmn-'));
  dirs.push(dir);
  const endpoint = process.platform === 'win32' ? `\\\\.\\pipe\\arctri-test-${Date.now()}` : join(dir, 'd.sock');
  const backend = new FakeBackend();
  const server = new DaemonServer({ backend, token: 'tok', appVersion: '1.0.0', ...extra });
  await server.listen(endpoint);
  closers.push(() => server.close());
  const connect = async (token = 'tok') => {
    const c = await DaemonClient.connect(endpoint, token, '1.0.0');
    if (!c || 'refused' in c) throw new Error('not connected');
    closers.push(() => c.detach());
    return c;
  };
  return { server, backend, endpoint, connect };
}

const opts = (tag: string): PtySpawnOptions => ({ file: '/bin/sh', args: [], cwd: '/', env: {}, cols: 80, rows: 24, tag });

describe('daemon', () => {
  it('refuses an app with the wrong token', async () => {
    const { endpoint } = await setup();
    const r = await DaemonClient.connect(endpoint, 'nope', '1.0.0');
    expect(r).toEqual({ refused: 'token' });
  });

  it('runs a terminal for the app: output comes back, input and resizes reach it', async () => {
    const { backend, connect } = await setup();
    const c = await connect();
    const pty = c.spawn(opts('s1'));
    const got: string[] = [];
    pty.onData((d) => got.push(d));
    let pid = 0;
    pty.onSpawn((p) => (pid = p));
    await until(() => pid === 4242 && backend.ptys.length === 1);
    backend.ptys[0]!.emit('hello\r\n');
    await until(() => got.join('') === 'hello\r\n');
    pty.write('ls\r');
    pty.resize(100, 30);
    await until(() => backend.ptys[0]!.written.length === 1 && backend.ptys[0]!.resized.length === 1);
    expect(backend.ptys[0]!.written).toEqual(['ls\r']);
    expect(backend.ptys[0]!.resized).toEqual([[100, 30]]);
  });

  it('keeps the terminal when the app goes away, and a new app finds it with its screen and what the app stored', async () => {
    const { backend, connect } = await setup();
    const first = await connect();
    first.spawn(opts('s1'));
    await until(() => backend.ptys.length === 1);
    first.setMeta('s1', { title: 'build', cwd: '/proj' });
    backend.ptys[0]!.emit('line one\r\nline two\r\n');
    await new Promise((r) => setTimeout(r, 50));
    first.detach();
    backend.ptys[0]!.emit('while away\r\n'); // output nobody is following

    const second = await connect();
    const rows = await second.list();
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ sid: 's1', pid: 4242, meta: { title: 'build', cwd: '/proj' } });
    const live: string[] = [];
    const adopted = await second.adopt('s1', rows[0]!);
    adopted!.pty.onData((d) => live.push(d));
    expect(backend.ptys[0]!.killed).toBe(false);
    expect(adopted!.screen).toContain('line one');
    expect(adopted!.screen).toContain('line two');
    expect(adopted!.screen).toContain('while away');

    backend.ptys[0]!.emit('after\r\n');
    await until(() => live.join('').includes('after'));
  });

  it('a newer app takes over; the older connection is closed', async () => {
    const { connect } = await setup();
    const a = await connect();
    let aClosed = false;
    a.onClose(() => (aClosed = true));
    await connect();
    await until(() => aClosed);
  });

  it('tells the app when a terminal exits, and still lists it until it is forgotten', async () => {
    const { backend, connect } = await setup();
    const c = await connect();
    const pty = c.spawn(opts('s1'));
    let code: number | undefined;
    pty.onExit((e) => (code = e.exitCode));
    await until(() => backend.ptys.length === 1);
    backend.ptys[0]!.kill();
    await until(() => code === 0);
    expect((await c.list())[0]!.exited).toEqual({ exitCode: 0 });
    c.forget('s1');
    await until(() => backend.ptys[0]!.killed);
    expect(await c.list()).toEqual([]);
  });

  it('releases a paused terminal when the app disconnects, so output is not stuck', async () => {
    const { backend, connect } = await setup();
    const c = await connect();
    const pty = c.spawn(opts('s1'));
    await until(() => backend.ptys.length === 1);
    pty.pause();
    await until(() => backend.ptys[0]!.paused);
    c.detach();
    await until(() => !backend.ptys[0]!.paused);
  });

  it('shutdown ends every terminal and then the daemon', async () => {
    let idle = false;
    const { backend, connect } = await setup({ onIdle: () => (idle = true) });
    const c = await connect();
    c.spawn(opts('a'));
    c.spawn(opts('b'));
    await until(() => backend.ptys.length === 2);
    await c.shutdown();
    expect(backend.ptys.every((p) => p.killed)).toBe(true);
    await until(() => idle);
  });

  it('ends itself after a quiet time with no terminal running and no app attached', async () => {
    let idle = false;
    const { connect } = await setup({ idleExitMs: 200, onIdle: () => (idle = true) });
    const c = await connect();
    c.detach();
    await until(() => idle, 3000);
  });

  it('stays while a terminal still runs', async () => {
    let idle = false;
    const { backend, connect } = await setup({ idleExitMs: 150, onIdle: () => (idle = true) });
    const c = await connect();
    c.spawn(opts('s1'));
    await until(() => backend.ptys.length === 1);
    c.detach();
    await new Promise((r) => setTimeout(r, 600));
    expect(idle).toBe(false);
  });

  it('tells an attached window to come forward, and says whether one is attached', async () => {
    const { server, connect } = await setup();
    expect(server.hasClient).toBe(false);
    const c = await connect();
    let told = 0;
    c.onFocus(() => told++);
    expect(server.hasClient).toBe(true);
    server.focusClient();
    await until(() => told === 1);
    c.detach();
    await until(() => !server.hasClient);
  });

  it('an app that comes back to a terminal that already ended is told so once it listens', async () => {
    const { backend, connect } = await setup();
    const first = await connect();
    first.spawn(opts('s1'));
    await until(() => backend.ptys.length === 1);
    first.setMeta('s1', { n: 1 });
    backend.ptys[0]!.kill();
    await new Promise((r) => setTimeout(r, 50));
    first.detach();
    const second = await connect();
    const row = (await second.list())[0]!;
    const adopted = await second.adopt('s1', row);
    let code: number | undefined;
    adopted!.pty.onExit((e) => (code = e.exitCode));
    await until(() => code === 0);
  });
});
