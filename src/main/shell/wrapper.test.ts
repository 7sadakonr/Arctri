import { execFileSync } from 'node:child_process';
import { chmodSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { describe, expect, it } from 'vitest';

/** `claude` typed in a tab gets the settings and the MCP config, each as one argument even when the path has spaces. */
describe.skipIf(process.platform === 'win32')('claude wrapper of the shell integration', () => {
  for (const sh of ['zsh', 'bash']) {
    it(`${sh}: passes --mcp-config=PATH as one word and keeps the user's arguments after it`, () => {
      const dir = join(mkdtempSync(join(tmpdir(), 'arctri-wrap-')), 'with space');
      mkdirSync(dir);
      writeFileSync(join(dir, 'claude'), '#!/bin/sh\nfor a in "$@"; do echo "ARG[$a]"; done\n');
      chmodSync(join(dir, 'claude'), 0o755);
      writeFileSync(join(dir, 'hook.sh'), '');
      writeFileSync(join(dir, 's.json'), '');
      const script = resolve(`resources/shell-integration/arctri.${sh}`);
      const out = execFileSync(sh, ['-c', `. "${script}" >/dev/null; claude hello world`], {
        encoding: 'utf8',
        env: {
          PATH: `${dir}:/usr/bin:/bin`, HOME: dir, ARCTRI_NONCE: 'n', ARCTRI_EVENTS_DIR: dir, ARCTRI_HOOK_SCRIPT: join(dir, 'hook.sh'),
          ARCTRI_CLAUDE_SETTINGS: join(dir, 's.json'), ARCTRI_MCP_CONFIG: join(dir, 'm x.json'), ARCTRI_PLUGIN_DIR: join(dir, 'plug in')
        }
      });
      expect(out.split('\n').filter(Boolean)).toEqual([
        'ARG[--settings]', `ARG[${join(dir, 's.json')}]`, `ARG[--mcp-config=${join(dir, 'm x.json')}]`, `ARG[--plugin-dir=${join(dir, 'plug in')}]`, 'ARG[hello]', 'ARG[world]'
      ]);
    });
  }
});

describe.skipIf(process.platform === 'win32')('agy wrapper of the shell integration', () => {
  for (const sh of ['zsh', 'bash']) {
    it(`${sh}: injects --settings ARCTRI_AGY_SETTINGS unless the user passes --settings`, () => {
      const dir = join(mkdtempSync(join(tmpdir(), 'arctri-agy-wrap-')), 'with space');
      mkdirSync(dir);
      writeFileSync(join(dir, 'agy'), '#!/bin/sh\nfor a in "$@"; do echo "ARG[$a]"; done\n');
      chmodSync(join(dir, 'agy'), 0o755);
      writeFileSync(join(dir, 'hook.sh'), '');
      writeFileSync(join(dir, 'agy.json'), '{}');
      const script = resolve(`resources/shell-integration/arctri.${sh}`);
      const env = {
        PATH: `${dir}:/usr/bin:/bin`, HOME: dir, ARCTRI_NONCE: 'n', ARCTRI_EVENTS_DIR: dir, ARCTRI_HOOK_SCRIPT: join(dir, 'hook.sh'),
        ARCTRI_AGY_SETTINGS: join(dir, 'agy.json')
      };
      const out = execFileSync(sh, ['-c', `. "${script}" >/dev/null; agy --continue`], { encoding: 'utf8', env });
      expect(out.split('\n').filter(Boolean)).toEqual(['ARG[--settings]', `ARG[${join(dir, 'agy.json')}]`, 'ARG[--continue]']);

      const custom = execFileSync(sh, ['-c', `. "${script}" >/dev/null; agy --settings '{"colorScheme":"dark"}' --continue`], { encoding: 'utf8', env });
      expect(custom.split('\n').filter(Boolean)).toEqual(['ARG[--settings]', 'ARG[{"colorScheme":"dark"}]', 'ARG[--continue]']);
    });
  }
});

/** An alias for `claude` with its own environment (a second account, a company API) must look and behave like `claude`. */
describe.skipIf(process.platform === 'win32')('an alias of claude in the shell integration', () => {
  const decode = (b64: string) => Buffer.from(b64, 'base64').toString('utf8');
  /** The fields after `cmd;<id>;` of each command report in the output. */
  const reports = (out: string) => [...out.matchAll(/\x1b\]6973;n;cmd;\d+;([^\x07]*)\x07/g)].map((m) => m[1]!.split(';').map(decode));
  const alias = `alias claude-work='ACCOUNT="$HOME/work" claude'`;

  function fixture() {
    const dir = mkdtempSync(join(tmpdir(), 'arctri-alias-'));
    writeFileSync(join(dir, 'claude'), '#!/bin/sh\necho "ACCOUNT=$ACCOUNT"\nfor a in "$@"; do echo "ARG[$a]"; done\n');
    chmodSync(join(dir, 'claude'), 0o755);
    writeFileSync(join(dir, 'hook.sh'), '');
    writeFileSync(join(dir, 's.json'), '');
    const env = {
      PATH: `${dir}:/usr/bin:/bin`, HOME: dir, ARCTRI_NONCE: 'n', ARCTRI_EVENTS_DIR: dir, ARCTRI_HOOK_SCRIPT: join(dir, 'hook.sh'),
      ARCTRI_CLAUDE_SETTINGS: join(dir, 's.json')
    };
    return { dir, env };
  }

  it('zsh: reports what the alias expands to, and the alias still gets the settings and its environment', () => {
    const { dir, env } = fixture();
    const script = resolve('resources/shell-integration/arctri.zsh');
    const out = execFileSync('zsh', ['-f', '-i'], { encoding: 'utf8', env, input: `. "${script}"\n${alias}\nclaude-work hi\ntrue\nexit\n`, stdio: ['pipe', 'pipe', 'ignore'] });
    expect(out).toContain(`ACCOUNT=${dir}/work\nARG[--settings]\nARG[${join(dir, 's.json')}]\nARG[hi]`);
    expect(reports(out)).toContainEqual(['claude-work hi', 'ACCOUNT="$HOME/work" claude hi']);
    expect(reports(out)).toContainEqual(['true']); // nothing extra for commands that have nothing to do with an agent
  });

  it('zsh: keeps the report of a very long command small enough to be read', () => {
    const { env } = fixture();
    const script = resolve('resources/shell-integration/arctri.zsh');
    const long = `claude-work "${'x'.repeat(9000)}"`;
    const out = execFileSync('zsh', ['-f', '-i'], { encoding: 'utf8', env, input: `. "${script}"\n${alias}\n${long}\nexit\n`, stdio: ['pipe', 'pipe', 'ignore'] });
    const report = reports(out).find((r) => r[0] === long)!;
    expect(report[1]).toHaveLength(4096);
    expect(report[1]!.startsWith('ACCOUNT="$HOME/work" claude "xxx')).toBe(true);
  });

  // PS0 needs bash 4.4; the bash that comes with macOS is 3.2, so the expansion is called on its own
  const oldBash = process.platform !== 'win32' && Number(execFileSync('bash', ['-c', 'echo "${BASH_VERSINFO[0]}"'], { encoding: 'utf8' })) < 4;
  it.skipIf(oldBash)('bash: expands an alias in the first word only', () => {
    const { env } = fixture();
    const script = resolve('resources/shell-integration/arctri.bash');
    const expand = (typed: string) =>
      execFileSync('bash', ['-c', `shopt -s expand_aliases; . "${script}" >/dev/null; ${alias}\n__ad_expanded "$1"`, 'bash', typed], { encoding: 'utf8', env });
    expect(expand('claude-work hi there')).toBe('ACCOUNT="$HOME/work" claude hi there');
    expect(expand('echo claude-work')).toBe('');
    expect(expand('$(x) claude')).toBe('');
  });
});

