import net from 'node:net';
import type { PtyBackend, PtyProcess, PtySpawnOptions } from '../pty/pty-backend';
import { DAEMON_PROTOCOL, encode, LineDecoder, type ClientMsg, type DaemonMsg, type DaemonSessionRow } from './protocol';

interface Handlers {
  spawn: Array<(pid: number) => void>;
  error: Array<(m: string) => void>;
  data: Array<(d: string) => void>;
  exit: Array<(e: { exitCode: number; signal?: number }) => void>;
}

/** The app's side of the connection to the daemon that holds its terminals. */
export class DaemonClient implements PtyBackend {
  readonly daemonPid: number;
  readonly daemonVersion: string;
  private nextRid = 1;
  private waiting = new Map<number, (m: DaemonMsg) => void>();
  private ptys = new Map<string, { handlers: Handlers; pid: number; exited?: { exitCode: number; signal?: number } }>();
  private closed = false;
  private onCloseCb: Array<() => void> = [];
  private onFocusCb: Array<() => void> = [];

  private constructor(private readonly sock: net.Socket, hello: Extract<DaemonMsg, { t: 'hello'; ok: true }>) {
    this.daemonPid = hello.pid;
    this.daemonVersion = hello.appVersion;
  }

  /** Connects and says hello. Resolves to the reason when the daemon is there but will not talk to this app. */
  static connect(endpoint: string, token: string, appVersion: string, timeoutMs = 1500): Promise<DaemonClient | { refused: string } | undefined> {
    return new Promise((resolve) => {
      const sock = net.connect(endpoint);
      const dec = new LineDecoder();
      let settled = false;
      let client: DaemonClient | undefined;
      const done = (v: DaemonClient | { refused: string } | undefined): void => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        if (!v || 'refused' in v) sock.destroy();
        resolve(v);
      };
      const timer = setTimeout(() => done(undefined), timeoutMs);
      sock.on('error', () => done(undefined));
      sock.on('connect', () => sock.write(encode({ op: 'hello', token, protocol: DAEMON_PROTOCOL, appVersion })));
      sock.on('data', (chunk) => {
        for (const raw of dec.push(chunk)) {
          const m = raw as DaemonMsg;
          if (!client) {
            if (m.t !== 'hello') return done(undefined);
            if (!m.ok) return done({ refused: m.reason });
            client = new DaemonClient(sock, m);
            done(client);
            continue;
          }
          client.onMessage(m);
        }
      });
      sock.on('close', () => {
        if (client) client.handleClose();
        else done(undefined);
      });
    });
  }

  /** The background process was clicked (the app's icon) while this window exists: it should come forward. */
  onFocus(cb: () => void): void {
    this.onFocusCb.push(cb);
  }

  onClose(cb: () => void): void {
    this.onCloseCb.push(cb);
  }

  get isOpen(): boolean {
    return !this.closed;
  }

  private handleClose(): void {
    if (this.closed) return;
    this.closed = true;
    for (const w of this.waiting.values()) w({ t: 'ack', rid: 0 });
    this.waiting.clear();
    // terminals the daemon held are gone with it, as far as this app can tell
    for (const [, p] of this.ptys) p.handlers.exit.forEach((f) => f({ exitCode: -1 }));
    this.ptys.clear();
    this.onCloseCb.forEach((f) => f());
  }

  private send(m: ClientMsg): void {
    if (!this.closed && !this.sock.destroyed) this.sock.write(encode(m));
  }

  private request<T extends DaemonMsg>(build: (rid: number) => ClientMsg): Promise<T | undefined> {
    return new Promise((resolve) => {
      if (this.closed) return resolve(undefined);
      const rid = this.nextRid++;
      this.waiting.set(rid, (m) => resolve(m.t === 'ack' && (m as { rid: number }).rid === 0 ? undefined : (m as T)));
      this.send(build(rid));
    });
  }

  private onMessage(m: DaemonMsg): void {
    switch (m.t) {
      case 'spawned': {
        const p = this.ptys.get(m.sid);
        if (p) {
          p.pid = m.pid;
          p.handlers.spawn.forEach((f) => f(m.pid));
        }
        return;
      }
      case 'data':
        return void this.ptys.get(m.sid)?.handlers.data.forEach((f) => f(m.data));
      case 'exit':
        return void this.ptys.get(m.sid)?.handlers.exit.forEach((f) => f({ exitCode: m.exitCode, ...(m.signal !== undefined ? { signal: m.signal } : {}) }));
      case 'error': {
        const p = this.ptys.get(m.sid);
        p?.handlers.error.forEach((f) => f(m.message));
        this.ptys.delete(m.sid);
        return;
      }
      case 'focus':
        return void this.onFocusCb.forEach((f) => f());
      case 'list':
      case 'attached':
      case 'attachFailed':
      case 'ack': {
        const w = this.waiting.get(m.rid);
        if (w) {
          this.waiting.delete(m.rid);
          w(m);
        }
        return;
      }
      default:
        return;
    }
  }

  private handle(sid: string, pid: number): PtyProcess & { handlers: Handlers } {
    const handlers: Handlers = { spawn: [], error: [], data: [], exit: [] };
    this.ptys.set(sid, { handlers, pid });
    const ptys = this.ptys;
    return {
      handlers,
      get pid() {
        return ptys.get(sid)?.pid ?? pid;
      },
      onSpawn: (cb) => void handlers.spawn.push(cb),
      onError: (cb) => void handlers.error.push(cb),
      onData: (cb) => void handlers.data.push(cb),
      onExit: (cb) => {
        handlers.exit.push(cb);
        const done = ptys.get(sid)?.exited; // already over when the app came back: say so once the listener is there
        if (done) queueMicrotask(() => cb(done));
      },
      write: (data) => this.send({ op: 'write', sid, data }),
      resize: (cols, rows) => this.send({ op: 'resize', sid, cols, rows }),
      pause: () => this.send({ op: 'pause', sid }),
      resume: () => this.send({ op: 'resume', sid }),
      kill: () => this.send({ op: 'kill', sid })
    };
  }

  /** A new terminal, held by the daemon. `tag` (the session id) names it there. */
  spawn(o: PtySpawnOptions): PtyProcess {
    const sid = o.tag ?? crypto.randomUUID();
    const p = this.handle(sid, 0);
    const { tag: _tag, ...opts } = o;
    this.send({ op: 'spawn', sid, opts });
    return p;
  }

  list(): Promise<DaemonSessionRow[]> {
    return this.request<Extract<DaemonMsg, { t: 'list' }>>((rid) => ({ op: 'list', rid })).then((m) => m?.sessions ?? []);
  }

  /** Follows a terminal the daemon already holds. The screen it shows now comes back first; later output arrives through the handle. */
  async adopt(sid: string, row: DaemonSessionRow): Promise<{ pty: PtyProcess; screen: string } | undefined> {
    const pty = this.handle(sid, row.pid);
    const m = await this.request<Extract<DaemonMsg, { t: 'attached' | 'attachFailed' }>>((rid) => ({ op: 'attach', rid, sid }));
    if (!m || m.t !== 'attached') {
      this.ptys.delete(sid);
      return undefined;
    }
    const held = this.ptys.get(sid);
    if (held && row.exited) held.exited = row.exited;
    return { pty, screen: m.screen };
  }

  setMeta(sid: string, meta: unknown): void {
    this.send({ op: 'meta', sid, meta });
  }

  forget(sid: string): void {
    this.send({ op: 'forget', sid });
    this.ptys.delete(sid);
  }

  /** Stops every terminal and the daemon itself. */
  async shutdown(): Promise<void> {
    await this.request((rid) => ({ op: 'shutdown', rid }));
  }

  /** Leaves the terminals running and lets go of the connection. */
  detach(): void {
    this.closed = true;
    this.ptys.clear();
    this.sock.destroy();
  }
}
