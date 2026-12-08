import { chmodSync, rmSync } from 'node:fs';
import net from 'node:net';
import { SerializeAddon } from '@xterm/addon-serialize';
import { Terminal } from '@xterm/headless';
import type { PtyBackend, PtyProcess } from '../pty/pty-backend';
import { DAEMON_PROTOCOL, encode, LineDecoder, type ClientMsg, type DaemonMsg, type DaemonSessionRow } from './protocol';

export interface DaemonServerOptions {
  backend: PtyBackend;
  token: string;
  appVersion: string;
  /** Lines of history the daemon keeps per terminal, to show again when the app comes back. */
  scrollback?: number;
  /** The daemon ends itself after this long with no running terminal and no app attached (0 = never). */
  idleExitMs?: number;
  onIdle?: () => void;
  log?: (msg: string, detail?: Record<string, unknown>) => void;
}

interface Held {
  sid: string;
  pty: PtyProcess;
  term: Terminal;
  ser: SerializeAddon;
  meta: unknown;
  cols: number;
  rows: number;
  pid: number;
  exited?: { exitCode: number; signal?: number };
  /** The app is following this terminal's output. */
  attached: boolean;
  /** Output that arrived while the screen was being taken for an attach. */
  holding?: string[];
}

/**
 * Holds terminals for the app: they keep running when the app closes, and the app finds them again. Each terminal also has a
 * headless screen, so what was on it can be drawn again. One app at a time is attached; a newer one takes over.
 */
export class DaemonServer {
  private sessions = new Map<string, Held>();
  private server: net.Server | undefined;
  private client: net.Socket | undefined;
  private idleTimer: ReturnType<typeof setInterval> | undefined;
  private idleSince = Date.now();

  constructor(private readonly o: DaemonServerOptions) {}

  async listen(endpoint: string): Promise<void> {
    if (process.platform !== 'win32') rmSync(endpoint, { force: true });
    this.server = net.createServer((sock) => this.accept(sock));
    await new Promise<void>((resolve, reject) => {
      this.server!.once('error', reject);
      this.server!.listen(endpoint, () => resolve());
    });
    if (process.platform !== 'win32') chmodSync(endpoint, 0o600);
    if ((this.o.idleExitMs ?? 0) > 0) {
      this.idleTimer = setInterval(() => this.checkIdle(), Math.max(50, Math.min(5000, this.o.idleExitMs! / 4)));
      this.idleTimer.unref?.();
    }
  }

  get hasClient(): boolean {
    return !!this.client && !this.client.destroyed;
  }

  /** Asks the attached window to come forward. */
  focusClient(): void {
    this.send({ t: 'focus' });
  }

  get sessionCount(): number {
    return this.sessions.size;
  }

  private alive(): number {
    return [...this.sessions.values()].filter((s) => !s.exited).length;
  }

  private checkIdle(): void {
    if (this.client || this.alive() > 0) {
      this.idleSince = Date.now();
      return;
    }
    if (Date.now() - this.idleSince >= this.o.idleExitMs!) this.o.onIdle?.();
  }

  private send(m: DaemonMsg): void {
    if (this.client && !this.client.destroyed) this.client.write(encode(m));
  }

  private accept(sock: net.Socket): void {
    const dec = new LineDecoder();
    let ok = false;
    sock.on('data', (chunk) => {
      for (const raw of dec.push(chunk)) {
        const m = raw as ClientMsg;
        if (!ok) {
          if (m.op !== 'hello') return void sock.destroy();
          if (m.token !== this.o.token) {
            sock.end(encode({ t: 'hello', ok: false, reason: 'token' }));
            return;
          }
          if (m.protocol !== DAEMON_PROTOCOL) {
            sock.end(encode({ t: 'hello', ok: false, reason: `protocol ${m.protocol} != ${DAEMON_PROTOCOL}` }));
            return;
          }
          ok = true;
          this.takeOver(sock);
          sock.write(encode({ t: 'hello', ok: true, protocol: DAEMON_PROTOCOL, appVersion: this.o.appVersion, pid: process.pid }));
          continue;
        }
        if (sock === this.client) void this.handle(m);
      }
    });
    sock.on('error', () => undefined);
    sock.on('close', () => {
      if (sock !== this.client) return;
      this.client = undefined;
      this.idleSince = Date.now();
      for (const s of this.sessions.values()) {
        s.attached = false;
        s.holding = undefined;
        if (!s.exited) s.pty.resume(); // nobody is left to say "slow down"
      }
    });
  }

  private takeOver(sock: net.Socket): void {
    const old = this.client;
    this.client = sock;
    for (const s of this.sessions.values()) s.attached = false;
    old?.destroy();
  }

  private row(s: Held): DaemonSessionRow {
    return { sid: s.sid, pid: s.pid, cols: s.cols, rows: s.rows, meta: s.meta, ...(s.exited ? { exited: s.exited } : {}) };
  }

  private async handle(m: ClientMsg): Promise<void> {
    switch (m.op) {
      case 'spawn':
        return this.spawn(m.sid, m.opts, m.meta);
      case 'write':
        return void this.sessions.get(m.sid)?.pty.write(m.data);
      case 'resize': {
        const s = this.sessions.get(m.sid);
        if (!s) return;
        s.cols = Math.max(2, m.cols);
        s.rows = Math.max(1, m.rows);
        s.term.resize(s.cols, s.rows);
        s.pty.resize(m.cols, m.rows);
        return;
      }
      case 'pause':
        return void this.sessions.get(m.sid)?.pty.pause();
      case 'resume':
        return void this.sessions.get(m.sid)?.pty.resume();
      case 'kill':
        return void this.sessions.get(m.sid)?.pty.kill();
      case 'forget':
        return this.forget(m.sid);
      case 'meta': {
        const s = this.sessions.get(m.sid);
        if (s) s.meta = m.meta;
        return;
      }
      case 'list':
        return this.send({ t: 'list', rid: m.rid, sessions: [...this.sessions.values()].map((s) => this.row(s)) });
      case 'attach':
        return this.attach(m.rid, m.sid);
      case 'shutdown':
        for (const s of this.sessions.values()) if (!s.exited) s.pty.kill();
        this.send({ t: 'ack', rid: m.rid });
        setTimeout(() => this.o.onIdle?.(), 200);
        return;
    }
  }

  private spawn(sid: string, opts: Parameters<PtyBackend['spawn']>[0], meta: unknown): void {
    if (this.sessions.has(sid)) return;
    const term = new Terminal({ cols: opts.cols, rows: opts.rows, scrollback: this.o.scrollback ?? 5000, allowProposedApi: true });
    const ser = new SerializeAddon();
    term.loadAddon(ser);
    const pty = this.o.backend.spawn(opts);
    const s: Held = { sid, pty, term, ser, meta, cols: opts.cols, rows: opts.rows, pid: 0, attached: true };
    this.sessions.set(sid, s);
    pty.onSpawn((pid) => {
      s.pid = pid;
      this.send({ t: 'spawned', sid, pid });
    });
    pty.onError((message) => {
      this.send({ t: 'error', sid, message });
      this.sessions.delete(sid);
      s.term.dispose();
    });
    pty.onData((data) => {
      s.term.write(data);
      if (s.holding) s.holding.push(data);
      else if (s.attached) this.send({ t: 'data', sid, data });
    });
    pty.onExit((e) => {
      s.exited = { exitCode: e.exitCode, ...(e.signal !== undefined ? { signal: e.signal } : {}) };
      this.send({ t: 'exit', sid, exitCode: e.exitCode, ...(e.signal !== undefined ? { signal: e.signal } : {}) });
    });
  }

  private forget(sid: string): void {
    const s = this.sessions.get(sid);
    if (!s) return;
    if (!s.exited) s.pty.kill();
    s.term.dispose();
    this.sessions.delete(sid);
  }

  /** The screen as it is now, then the output after it, without a gap or a repeat between the two. */
  private async attach(rid: number, sid: string): Promise<void> {
    const s = this.sessions.get(sid);
    if (!s) return this.send({ t: 'attachFailed', rid, sid });
    s.attached = false;
    s.holding = [];
    await new Promise<void>((r) => s.term.write('', r)); // everything received so far is on the screen
    const screen = s.ser.serialize();
    const held = s.holding;
    s.holding = undefined;
    s.attached = true;
    this.send({ t: 'attached', rid, sid, screen, row: this.row(s) });
    // output that arrived after the screen was taken comes right behind it
    for (const data of held) this.send({ t: 'data', sid, data });
  }

  async close(): Promise<void> {
    if (this.idleTimer) clearInterval(this.idleTimer);
    this.client?.destroy();
    for (const s of this.sessions.values()) {
      if (!s.exited) s.pty.kill();
      s.term.dispose();
    }
    this.sessions.clear();
    await new Promise<void>((r) => (this.server ? this.server.close(() => r()) : r()));
  }
}
