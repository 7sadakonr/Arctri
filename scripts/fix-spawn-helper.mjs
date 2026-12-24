// node-pty starts every shell on macOS through spawn-helper, which must have its execute bit. npm 12 skips dependency
// install scripts, so node-pty's postinstall does not set it, and every shell fails with "posix_spawnp failed".
// Run before the dev/test scripts; scripts/after-pack.mjs uses the same function for packaged apps.
import { chmodSync, existsSync, readdirSync, realpathSync, statSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

function helpers(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) helpers(p, out);
    else if (name === 'spawn-helper') out.push(p);
  }
  return out;
}

export function makeSpawnHelpersExecutable(dir) {
  const found = helpers(dir);
  const fixed = [];
  for (const p of found) {
    if ((statSync(p).mode & 0o111) === 0o111) continue;
    chmodSync(p, 0o755);
    fixed.push(p);
  }
  return { found, fixed };
}

function runDirectly() {
  if (!process.argv[1]) return false;
  try {
    return realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return false; // argv[1] is not a file, e.g. an argument to node -e
  }
}

function main() {
  if (process.platform !== 'darwin') return;
  let root;
  try {
    // Resolved rather than assumed: a worktree can use the node_modules of a parent folder
    root = dirname(createRequire(import.meta.url).resolve('node-pty/package.json'));
  } catch {
    return; // not installed; the next command reports that itself
  }
  try {
    let count = 0;
    for (const dir of [join(root, 'prebuilds'), join(root, 'build')]) {
      if (existsSync(dir)) count += makeSpawnHelpersExecutable(dir).fixed.length;
    }
    if (count) console.log(`fix-spawn-helper: spawn-helper made executable (${count})`);
  } catch (error) {
    // Never block the command that follows
    console.warn(`fix-spawn-helper: ${error.message}\nRun it yourself: chmod +x "${error.path ?? join(root, 'prebuilds', 'darwin-' + process.arch, 'spawn-helper')}"`);
  }
}

if (runDirectly()) main();
