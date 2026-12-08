import { execFile } from 'node:child_process';
import type { EnvironmentRef } from '@shared/types/env';
import { wslExePath } from '../wsl/wsl-manager';

/** Runs the GitHub CLI where the folder lives (inside the distribution for WSL). It never prompts. */
export function runGh(env: EnvironmentRef, cwd: string, args: string[]): Promise<{ ok: true; out: string } | { ok: false; error: string }> {
  const [file, argv, opts] =
    env.kind === 'wsl'
      ? [wslExePath(), ['-d', env.distro, '--cd', cwd, '--exec', 'gh', ...args], {}]
      : ['gh', args, { cwd }];
  return new Promise((resolve) => {
    execFile(file, argv, { ...opts, timeout: 120_000, windowsHide: true, env: { ...process.env, GH_PROMPT_DISABLED: '1', NO_COLOR: '1' } }, (e, stdout, stderr) => {
      if (!e) return resolve({ ok: true, out: stdout });
      const missing = (e as NodeJS.ErrnoException).code === 'ENOENT';
      resolve({ ok: false, error: missing ? 'The GitHub CLI (gh) is not installed.' : (stderr || e.message).trim().split(/\r?\n/).slice(0, 3).join(' ').slice(0, 400) });
    });
  });
}
