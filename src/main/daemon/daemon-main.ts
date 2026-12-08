// The background process: the app starts its own executable again with `--arctri-daemon`, and that copy holds the terminals so they
// keep running when the window is closed. It shows nothing (no window, no Dock icon).
import { appendFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { WorkerPtyBackend } from '../pty/pty-worker-backend';
import { DaemonServer } from './daemon-server';

export const DAEMON_FLAG = '--arctri-daemon';

/** Runs the daemon; resolves once it listens. The process ends itself when there is nothing left to hold. */
export async function runDaemon(exit: (code: number) => void): Promise<DaemonServer | undefined> {
  const env = process.env;
  const userData = env['ARCTRI_DAEMON_USERDATA'] ?? '';
  const endpoint = env['ARCTRI_DAEMON_ENDPOINT'] ?? '';
  const token = env['ARCTRI_DAEMON_TOKEN'] ?? '';
  const version = env['ARCTRI_DAEMON_VERSION'] ?? '0.0.0';
  const idleMs = Number(env['ARCTRI_DAEMON_IDLE_MS'] ?? 60_000);
  // the token is a secret: the terminals it starts must not inherit it
  for (const k of Object.keys(env)) if (k.startsWith('ARCTRI_DAEMON_')) delete env[k];

  const log = (msg: string, detail?: unknown): void => {
    try {
      appendFileSync(join(userData, 'daemon.log'), `${new Date().toISOString()} ${msg}${detail ? ' ' + JSON.stringify(detail) : ''}\n`, { mode: 0o600 });
    } catch {
      /* a log is a convenience */
    }
  };
  if (!userData || !endpoint || !token) {
    log('daemon started without its settings');
    exit(2);
    return undefined;
  }
  try {
    process.chdir(homedir());
  } catch {
    /* stays where it is */
  }
  process.on('uncaughtException', (e) => log('uncaught exception', { message: String(e) }));
  process.on('unhandledRejection', (e) => log('unhandled rejection', { message: String(e) }));

  const server = new DaemonServer({
    backend: new WorkerPtyBackend(join(import.meta.dirname, 'pty-worker.js'), env['ARCTRI_CONPTY'] !== 'system'),
    token,
    appVersion: version,
    idleExitMs: idleMs,
    onIdle: () => {
      log('ending: nothing left to hold');
      void server.close().finally(() => exit(0));
    }
  });
  for (const sig of ['SIGTERM', 'SIGINT', 'SIGHUP'] as const) process.on(sig, () => void server.close().finally(() => exit(0)));
  try {
    await server.listen(endpoint);
    log('listening', { pid: process.pid, version });
    return server;
  } catch (e) {
    log('could not listen', { message: String(e) });
    exit(3);
    return undefined;
  }
}
