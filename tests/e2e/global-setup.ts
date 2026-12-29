import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join } from 'node:path';

const alive = (pid: number): boolean => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

/**
 * Background terminals outlive the app by design, so a test that leaves one would leave it running. Only the holder of a
 * daemon socket inside this run's folder is stopped: never anything found by name (a real Arctri may be open).
 */
async function stopDaemons(root: string): Promise<void> {
  if (process.platform === 'win32') return; // a named pipe, not a file in the folder
  const pids = new Set<number>();
  let warned = false;
  for (const dir of readdirSync(root).filter((n) => /^arctri-(\d+|u)$/.test(n))) {
    for (const name of readdirSync(join(root, dir)).filter((n) => n.endsWith('.sock'))) {
      try {
        const out = execFileSync('lsof', ['-t', '--', join(root, dir, name)], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
        for (const pid of out.split('\n').map(Number)) if (pid > 0 && pid !== process.pid) pids.add(pid);
      } catch (e) {
        // otherwise nobody holds it: a socket left by a daemon that already ended
        if ((e as NodeJS.ErrnoException).code === 'ENOENT' && !warned) {
          warned = true;
          console.warn('e2e: lsof was not found, so background processes left by this run cannot be stopped');
        }
      }
    }
  }
  for (const pid of pids) {
    console.log(`e2e: stopping the background process ${pid} left by this run`);
    try {
      if (alive(pid)) process.kill(pid, 'SIGTERM');
    } catch (e) {
      console.warn(`e2e: could not stop the background process ${pid}: ${String(e)}`);
    }
  }
  for (let i = 0; i < 50 && [...pids].some(alive); i++) await new Promise((r) => setTimeout(r, 100));
}

/**
 * The run gets a home folder of its own, so that nothing typed into a test's shell, and nothing the app installs for
 * agents, reaches the home of the person running the tests. The specs and the apps they launch both inherit it. Not on
 * Windows, where home is not taken from HOME.
 */
function isolateHome(root: string): void {
  if (process.platform === 'win32') return;
  // the browsers were installed under the real home
  process.env['PLAYWRIGHT_BROWSERS_PATH'] ??= join(homedir(), process.platform === 'darwin' ? 'Library/Caches/ms-playwright' : '.cache/ms-playwright');
  const home = join(root, 'home');
  mkdirSync(home);
  // without a .zshrc, zsh opens its new user questions instead of a prompt
  writeFileSync(join(home, '.zshrc'), '');
  writeFileSync(join(home, '.gitconfig'), '[user]\n\tname = Test\n\temail = test@example.invalid\n');
  process.env['HOME'] = process.env['ZDOTDIR'] = home;
  delete process.env['HISTFILE'];
}

/**
 * Everything a run writes to the temporary folder goes into one folder of its own, removed afterwards.
 * ARCTRI_E2E_KEEP=1 keeps it. The name is short because the daemon's socket lives below it (a path limit of about 100 characters).
 */
export default function globalSetup(): () => Promise<void> {
  const root = mkdtempSync(join(tmpdir(), 'ad-'));
  // the workers and the apps they launch inherit these
  for (const key of ['TMPDIR', 'TEMP', 'TMP']) process.env[key] = root;
  isolateHome(root);

  return async () => {
    try {
      await stopDaemons(root);
    } catch (e) {
      console.warn(`e2e: could not stop the background processes of ${root}: ${String(e)}`);
    }
    try {
      if (process.env['ARCTRI_E2E_KEEP'] === '1') console.log(`e2e: temporary files kept in ${root}`);
      else rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
    } catch (e) {
      console.warn(`e2e: could not clean up ${root}: ${String(e)}`);
    }
  };
}
