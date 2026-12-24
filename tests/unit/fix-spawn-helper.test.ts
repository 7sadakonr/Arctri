import { chmodSync, mkdirSync, mkdtempSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
// @ts-expect-error plain .mjs script without type declarations
import { makeSpawnHelpersExecutable } from '../../scripts/fix-spawn-helper.mjs';

let dir: string;
beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), 'arctri-spawn-helper-'));
});
afterEach(() => rmSync(dir, { recursive: true, force: true }));

function file(arch: string, name: string) {
  mkdirSync(join(dir, arch), { recursive: true });
  const path = join(dir, arch, name);
  writeFileSync(path, 'bin');
  chmodSync(path, 0o644);
  return path;
}

const mode = (path: string) => statSync(path).mode & 0o777;

// Windows has no execute bit to check
describe.skipIf(process.platform === 'win32')('makeSpawnHelpersExecutable', () => {
  it('makes the helper of both architectures executable and leaves other files alone', () => {
    const helpers = [file('darwin-arm64', 'spawn-helper'), file('darwin-x64', 'spawn-helper')];
    const addon = file('darwin-arm64', 'pty.node');
    const result = makeSpawnHelpersExecutable(dir);
    expect(result.found.sort()).toEqual(helpers);
    expect(result.fixed.sort()).toEqual(helpers);
    expect(helpers.map(mode)).toEqual([0o755, 0o755]);
    expect(mode(addon)).toBe(0o644);
  });

  it('has nothing to fix the second time', () => {
    const helper = file('darwin-arm64', 'spawn-helper');
    makeSpawnHelpersExecutable(dir);
    expect(makeSpawnHelpersExecutable(dir)).toEqual({ found: [helper], fixed: [] });
  });

  it('finds nothing in a folder without a helper', () => {
    file('darwin-arm64', 'pty.node');
    expect(makeSpawnHelpersExecutable(dir)).toEqual({ found: [], fixed: [] });
  });
});
