// Builds the Tauri app for this Mac and wraps it in the same `Install Arctri.app` and dmg as the Electron build.
//
//   node scripts/build-tauri-mac.mjs
//
// The app lands in release/.build/tauri/, the dmg in release/v<version>/. CARGO_TARGET_DIR is honoured.
import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { delimiter, join, resolve } from 'node:path';
import { buildDir, ROOT, version } from './release-paths.mjs';

if (process.platform !== 'darwin') {
  console.error('build-tauri-mac.mjs only runs on macOS');
  process.exit(1);
}

const arch = process.arch === 'arm64' ? 'arm64' : 'x64';
const env = { ...process.env, PATH: `${process.env.PATH}${delimiter}${join(homedir(), '.cargo', 'bin')}` };
const run = (cmd, args) => execFileSync(cmd, args, { cwd: ROOT, env, stdio: 'inherit' });

run(join(ROOT, 'node_modules', '.bin', 'tauri'), ['build', '--bundles', 'app']);

const target = resolve(ROOT, process.env.CARGO_TARGET_DIR ?? 'target');
const out = join(buildDir, 'tauri', `mac-${arch}`);
const app = join(out, 'Arctri.app');
rmSync(app, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
run('/usr/bin/ditto', [join(target, 'release', 'bundle', 'macos', 'Arctri.app'), app]);
run('/usr/bin/codesign', ['--verify', '--deep', '--strict', app]);

// Until the version is 1.x, the dmg must not take the name of the Electron build of the same version.
const suffix = version.startsWith('0.') ? '-tauri' : '';
run(process.execPath, ['scripts/build-mac-installer.mjs', '--arch', arch, '--payload', app, '--suffix', suffix]);
