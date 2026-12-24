import { statSync } from 'node:fs';
import { readFile, stat } from 'node:fs/promises';
import { join } from 'node:path';
import { z } from 'zod';
import type { StiliSnapshot } from '@shared/types/stili';
import { toSnapshot } from './snapshot';

const MAX_BODY = 20 * 1024 * 1024;
const TIMEOUT_MS = 3000;
const FAST_MS = 3000;
const SLOW_MS = 10_000;

/** What `server.json` holds while stili's server is open. */
const serverSchema = z.object({ port: z.number().int().min(1).max(65535), token: z.string().regex(/^[A-Za-z0-9_-]{8,200}$/) });
type Server = z.infer<typeof serverSchema>;

export interface StiliDeps {
  /** stili's data folder; `undefined` where stili is not supported or must not be read. */
  home: string | undefined;
  focused: () => boolean;
  emit: (s: StiliSnapshot) => void;
  openUrl: (url: string) => Promise<unknown>;
  log?: (message: string) => void;
  fetch?: typeof fetch;
  /** Replaces both polling intervals. */
  intervalMs?: number;
}

const empty = (state: 'absent' | 'off'): StiliSnapshot => ({ state, projects: [], cards: [] });

const isFolder = (p: string): boolean => {
  try {
    return statSync(p).isDirectory();
  } catch {
    return false;
  }
};

/**
 * Watches the stili server on this machine and keeps a trimmed snapshot of its board. Read-only.
 * The server's token stays in this class: it is not part of a snapshot and is never logged (nor is an error that could quote it).
 *
 * It polls `/api/state` and must not use `/api/stream`: stili counts a stream listener as an open web page, which changes how
 * it waits for permission requests.
 */
export class StiliService {
  private snapshot = empty('absent');
  private last = JSON.stringify(this.snapshot);
  private running: Promise<StiliSnapshot> | undefined;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private started = false;
  private stopped = false;
  /** Bumped by start and stop, so a poll that was in flight does not schedule a second chain. */
  private generation = 0;

  constructor(private readonly deps: StiliDeps) {}

  start(): void {
    if (this.started || this.deps.home === undefined) return;
    this.started = true;
    this.stopped = false;
    this.poll(++this.generation);
  }

  stop(): void {
    this.started = false;
    this.stopped = true;
    this.generation++;
    clearTimeout(this.timer);
  }

  get(): StiliSnapshot {
    return this.snapshot;
  }

  /** Looks now; a call while a look is under way shares it. */
  refresh(): Promise<StiliSnapshot> {
    return (this.running ??= this.look().finally(() => (this.running = undefined)));
  }

  /** Opens the board in the browser, only once the server has answered. The address carries the token, so it goes nowhere else. */
  async openBoard(): Promise<boolean> {
    const server = await this.readServer();
    if (!server || !(await this.fetchState(server))) return false;
    try {
      await this.deps.openUrl(`http://127.0.0.1:${server.port}/?token=${server.token}`);
      return true;
    } catch {
      this.deps.log?.('stili: the board could not be opened');
      return false;
    }
  }

  private poll(generation: number): void {
    void this.refresh()
      .catch(() => this.deps.log?.('stili: reading the board failed'))
      .finally(() => {
        if (generation !== this.generation) return;
        const wait = this.deps.intervalMs ?? (this.snapshot.state === 'on' && this.deps.focused() ? FAST_MS : SLOW_MS);
        this.timer = setTimeout(() => this.poll(generation), wait);
        this.timer.unref();
      });
  }

  private async look(): Promise<StiliSnapshot> {
    const next = await this.load();
    const json = JSON.stringify(next);
    if (json === this.last || this.stopped) return this.snapshot;
    if (next.state !== this.snapshot.state) this.deps.log?.(`stili: ${next.state}`);
    this.snapshot = next;
    this.last = json;
    this.deps.emit(next);
    return next;
  }

  private async load(): Promise<StiliSnapshot> {
    const { home } = this.deps;
    if (home === undefined || !(await stat(home).then((s) => s.isDirectory(), () => false))) return empty('absent');
    const server = await this.readServer();
    return (server && (await this.fetchState(server))) || empty('off');
  }

  /** Read every time: the port and the token change when stili restarts. */
  private async readServer(): Promise<Server | undefined> {
    if (this.deps.home === undefined) return undefined;
    try {
      return serverSchema.parse(JSON.parse(await readFile(join(this.deps.home, 'server.json'), 'utf8')));
    } catch {
      return undefined;
    }
  }

  private async fetchState({ port, token }: Server): Promise<StiliSnapshot | undefined> {
    try {
      const res = await (this.deps.fetch ?? fetch)(`http://127.0.0.1:${port}/api/state`, {
        headers: { Authorization: `Bearer ${token}` },
        redirect: 'error', // the token must not follow a redirect elsewhere
        signal: AbortSignal.timeout(TIMEOUT_MS)
      });
      if (!res.ok || !res.body) {
        await res.body?.cancel();
        return undefined;
      }
      const chunks: Uint8Array[] = [];
      let size = 0;
      // leaving the loop early cancels the stream
      for await (const chunk of res.body as unknown as AsyncIterable<Uint8Array>) {
        size += chunk.byteLength;
        if (size > MAX_BODY) return undefined;
        chunks.push(chunk);
      }
      return toSnapshot(JSON.parse(Buffer.concat(chunks).toString('utf8')), isFolder);
    } catch {
      return undefined;
    }
  }
}
