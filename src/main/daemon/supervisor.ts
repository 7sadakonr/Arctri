import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { DaemonClient } from './daemon-client';
import { daemonEndpoint } from './protocol';

interface DaemonFile {
  token: string;
  endpoint: string;
  version: string;
}

export interface SupervisorOptions {
  userData: string;
  appVersion: string;
  /** How to start this app's executable as the daemon (the flag, and in development the app folder before it). */
  args: string[];
  conptyBundled: boolean;
  log?: (level: 'info' | 'warn', msg: string, detail?: Record<string, unknown>) => void;
  /** For tests: how long to wait for a new daemon to listen. */
  startTimeoutMs?: number;
  idleExitMs?: number;
}

const readFile = (path: string): DaemonFile | undefined => {
  try {
    const f = JSON.parse(readFileSync(path, 'utf8')) as Partial<DaemonFile>;
    return typeof f.token === 'string' && typeof f.endpoint === 'string' ? (f as DaemonFile) : undefined;
  } catch {
    return undefined;
  }
};

/**
 * Finds the daemon that holds this profile's terminals, or starts one. Anything that goes wrong (it will not start, it speaks
 * another protocol) gives `undefined` and the app runs its terminals itself, as before.
 */
export async function connectToDaemon(o: SupervisorOptions): Promise<DaemonClient | undefined> {
  const file = join(o.userData, 'daemon.json');
  const endpoint = daemonEndpoint(o.userData);
  const known = readFile(file);
  if (known) {
    const r = await DaemonClient.connect(endpoint, known.token, o.appVersion, 1000);
    if (r && !('refused' in r)) return r;
    if (r && 'refused' in r) {
      o.log?.('warn', 'a background process is running but will not talk to this version', { reason: r.refused });
      return undefined;
    }
  }
  // none is running (a file left by one that ended is no reason to stop): start one
  const token = randomBytes(24).toString('hex');
  writeFileSync(file, JSON.stringify({ token, endpoint, version: o.appVersion } satisfies DaemonFile), { mode: 0o600 });
  const child = spawn(process.execPath, o.args, {
    detached: true,
    stdio: 'ignore',
    windowsHide: true,
    env: {
      ...process.env,
      ARCTRI_DAEMON_USERDATA: o.userData,
      ARCTRI_DAEMON_ENDPOINT: endpoint,
      ARCTRI_DAEMON_TOKEN: token,
      ARCTRI_DAEMON_VERSION: o.appVersion,
      ARCTRI_CONPTY: o.conptyBundled ? 'bundled' : 'system',
      ...(o.idleExitMs !== undefined ? { ARCTRI_DAEMON_IDLE_MS: String(o.idleExitMs) } : {})
    }
  });
  child.on('error', (e) => o.log?.('warn', 'background process did not start', { message: e.message }));
  child.unref();
  // an Electron process takes a moment longer to start than plain Node
  const deadline = Date.now() + (o.startTimeoutMs ?? 6000);
  while (Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 100));
    const r = await DaemonClient.connect(endpoint, token, o.appVersion, 500);
    if (r && !('refused' in r)) {
      o.log?.('info', 'background process started', { pid: r.daemonPid });
      return r;
    }
  }
  o.log?.('warn', 'background process did not answer in time');
  return undefined;
}
