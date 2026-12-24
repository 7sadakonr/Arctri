import { mkdtempSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type Server, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { StiliSnapshot } from '@shared/types/stili';
import { StiliService, type StiliDeps } from './stili-service';

const TOKEN = 'test-token-123456';
const board = { projects: [{ id: 'p1', name: 'proj', path: '/w/proj' }], tasks: [{ id: 't1', projectId: 'p1', key: 'ARC-1', title: 'A card', status: 'queued' }] };

const servers: Server[] = [];
const services: StiliService[] = [];
const folders: string[] = [];
afterEach(() => {
  for (const s of services.splice(0)) s.stop();
  for (const s of servers.splice(0)) {
    s.closeAllConnections();
    s.close();
  }
  for (const f of folders.splice(0)) rmSync(f, { recursive: true, force: true });
});

async function fakeStili(answer?: (res: ServerResponse) => void) {
  const seen: string[] = [];
  const server = createServer((req, res) => {
    seen.push(req.url ?? '');
    if (req.headers.authorization !== `Bearer ${TOKEN}`) return void res.writeHead(401).end();
    if (answer) return answer(res);
    res.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(board));
  });
  servers.push(server);
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  return { server, seen, port: (server.address() as AddressInfo).port };
}

function home(serverJson?: unknown): string {
  const dir = mkdtempSync(join(tmpdir(), 'arctri-stili-'));
  folders.push(dir);
  if (serverJson !== undefined) writeFileSync(join(dir, 'server.json'), typeof serverJson === 'string' ? serverJson : JSON.stringify(serverJson));
  return dir;
}

function service(dir: string | undefined, over: Partial<StiliDeps> = {}) {
  const emitted: StiliSnapshot[] = [];
  const opened: string[] = [];
  const logged: string[] = [];
  const svc = new StiliService({
    home: dir, focused: () => true, emit: (s) => void emitted.push(s), openUrl: async (url) => void opened.push(url), log: (m) => void logged.push(m), ...over
  });
  services.push(svc);
  return { svc, emitted, opened, logged };
}

describe('StiliService', () => {
  it('reads the board of a running server, and carries no token', async () => {
    const { port, seen } = await fakeStili();
    const { svc, emitted, logged } = service(home({ pid: 1, port, token: TOKEN }));
    await svc.refresh();
    expect(svc.get()).toMatchObject({ state: 'on', projects: [{ id: 'p1' }], cards: [{ key: 'ARC-1', status: 'queued' }] });
    expect(emitted).toEqual([svc.get()]);
    expect(seen).toEqual(['/api/state']);
    expect(JSON.stringify(svc.get())).not.toContain(TOKEN);
    expect(logged.join()).not.toContain(TOKEN);
  });

  it('emits only when something changed, and goes off when the server does', async () => {
    const { port, server } = await fakeStili();
    const { svc, emitted } = service(home({ port, token: TOKEN }));
    await svc.refresh();
    await svc.refresh();
    expect(emitted).toHaveLength(1);
    server.closeAllConnections();
    server.close();
    await svc.refresh();
    expect(emitted.map((s) => s.state)).toEqual(['on', 'off']);
    expect(svc.get()).toEqual({ state: 'off', projects: [], cards: [] });
  });

  it('is absent without a home or its folder, and notices the folder appearing', async () => {
    const none = service(undefined);
    none.svc.start();
    expect(await none.svc.refresh()).toMatchObject({ state: 'absent' });
    expect(await none.svc.openBoard()).toBe(false);
    expect(none.emitted).toHaveLength(0);

    const dir = join(home(), 'later');
    const { svc, emitted } = service(dir, { intervalMs: 10 });
    svc.start();
    expect(svc.get().state).toBe('absent');
    const { port } = await fakeStili();
    const made = home({ port, token: TOKEN });
    renameSync(made, dir);
    await vi.waitFor(() => expect(emitted.at(-1)?.state).toBe('on'), { timeout: 3000 });
  });

  it('is off for a missing or broken server.json, and sends nothing', async () => {
    const { port, seen } = await fakeStili();
    const bad = [undefined, '{not json', { port }, { port: 0, token: TOKEN }, { port: 70000, token: TOKEN }, { port: `${port}`, token: TOKEN }, { port, token: 'short' }, { port, token: 'has a space in it' }];
    for (const json of bad) {
      const { svc } = service(home(json));
      expect(await svc.refresh()).toMatchObject({ state: 'off' });
    }
    expect(seen).toHaveLength(0);
  });

  it('is off for a wrong token, a broken answer, another shape or a redirect', async () => {
    const { port } = await fakeStili();
    expect(await service(home({ port, token: 'another-token-999' })).svc.refresh()).toMatchObject({ state: 'off' });

    const answers: Array<(res: ServerResponse) => void> = [
      (res) => res.writeHead(200).end('{"projects":['),
      (res) => res.writeHead(200).end('{"hello":1}'),
      (res) => res.writeHead(500).end(JSON.stringify(board)),
      (res) => res.writeHead(302, { Location: '/elsewhere' }).end()
    ];
    for (const answer of answers) {
      const other = await fakeStili(answer);
      expect(await service(home({ port: other.port, token: TOKEN })).svc.refresh()).toMatchObject({ state: 'off' });
      expect(other.seen).toEqual(['/api/state']);
    }
  });

  it('stops polling after stop()', async () => {
    const { port, seen } = await fakeStili();
    const { svc } = service(home({ port, token: TOKEN }), { intervalMs: 10 });
    svc.start();
    await vi.waitFor(() => expect(seen.length).toBeGreaterThan(1), { timeout: 3000 });
    svc.stop();
    await new Promise((r) => setTimeout(r, 50));
    const count = seen.length;
    await new Promise((r) => setTimeout(r, 60));
    expect(seen).toHaveLength(count);
  });

  it('opens the board only when the server answers', async () => {
    const { port, server } = await fakeStili();
    const { svc, opened, logged } = service(home({ port, token: TOKEN }));
    expect(await svc.openBoard()).toBe(true);
    expect(opened).toEqual([`http://127.0.0.1:${port}/?token=${TOKEN}`]);
    server.closeAllConnections();
    server.close();
    expect(await svc.openBoard()).toBe(false);
    expect(opened).toHaveLength(1);
    expect(logged.join()).not.toContain(TOKEN);
  });

  it('answers false, without logging the address, when the browser cannot be opened', async () => {
    const { port } = await fakeStili();
    const { svc, logged } = service(home({ port, token: TOKEN }), { openUrl: async (url) => Promise.reject(new Error(url)) });
    expect(await svc.openBoard()).toBe(false);
    expect(logged.join()).not.toContain(TOKEN);
  });
});
