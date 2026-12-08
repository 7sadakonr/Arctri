import { createHash } from 'node:crypto';
import { mkdirSync } from 'node:fs';
import { tmpdir, userInfo } from 'node:os';
import { join } from 'node:path';
import type { PtySpawnOptions } from '../pty/pty-backend';

/** Bumped when a message changes in a way an older side cannot understand. */
export const DAEMON_PROTOCOL = 1;

export interface DaemonSessionRow {
  sid: string;
  pid: number;
  cols: number;
  rows: number;
  /** What the app stored for the session (its `SessionInfo`); the daemon never looks inside. */
  meta: unknown;
  exited?: { exitCode: number; signal?: number };
}

export type ClientMsg =
  | { op: 'hello'; token: string; protocol: number; appVersion: string }
  | { op: 'spawn'; sid: string; opts: PtySpawnOptions; meta?: unknown }
  | { op: 'write'; sid: string; data: string }
  | { op: 'resize'; sid: string; cols: number; rows: number }
  | { op: 'pause' | 'resume' | 'kill' | 'forget'; sid: string }
  | { op: 'meta'; sid: string; meta: unknown }
  | { op: 'list'; rid: number }
  | { op: 'attach'; rid: number; sid: string }
  /** Ends every session and the daemon. */
  | { op: 'shutdown'; rid: number };

export type DaemonMsg =
  | { t: 'hello'; ok: true; protocol: number; appVersion: string; pid: number }
  | { t: 'hello'; ok: false; reason: string }
  | { t: 'spawned'; sid: string; pid: number }
  | { t: 'data'; sid: string; data: string }
  | { t: 'exit'; sid: string; exitCode: number; signal?: number }
  | { t: 'error'; sid: string; message: string }
  | { t: 'list'; rid: number; sessions: DaemonSessionRow[] }
  /** The screen as it is now, and the output that follows is the output after it. */
  | { t: 'attached'; rid: number; sid: string; screen: string; row?: DaemonSessionRow }
  | { t: 'attachFailed'; rid: number; sid: string }
  | { t: 'ack'; rid: number }
  /** Someone clicked the app while its window is hidden or behind others: bring it forward. */
  | { t: 'focus' };

/** One JSON message per line. */
export const encode = (m: ClientMsg | DaemonMsg): string => JSON.stringify(m) + '\n';

/** Splits a byte stream into the messages that were written to it. */
export class LineDecoder {
  private buf = '';
  push(chunk: string | Buffer): unknown[] {
    this.buf += chunk.toString();
    const out: unknown[] = [];
    for (let i = this.buf.indexOf('\n'); i >= 0; i = this.buf.indexOf('\n')) {
      const line = this.buf.slice(0, i);
      this.buf = this.buf.slice(i + 1);
      if (!line) continue;
      try {
        out.push(JSON.parse(line));
      } catch {
        /* a broken line is dropped; the rest still arrives */
      }
    }
    return out;
  }
}

/** Where the daemon of one user-data folder listens: a unix socket (kept short: the limit is about 100 characters) or a named pipe. */
export function daemonEndpoint(userData: string): string {
  const id = createHash('sha256').update(userData).digest('hex').slice(0, 10);
  if (process.platform === 'win32') return `\\\\.\\pipe\\arctri-${id}-${userInfo().username}`;
  const dir = join(tmpdir(), `arctri-${process.getuid?.() ?? 'u'}`);
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  return join(dir, `${id}.sock`);
}
