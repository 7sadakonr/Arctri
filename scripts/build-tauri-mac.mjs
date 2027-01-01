// Builds the Tauri app for this Mac and wraps it in the same `Install Arctri.app` and dmg as the Electron build.
//
//   node scripts/build-tauri-mac.mjs
//   ARCTRI_FLAVOR=Rust node scripts/build-tauri-mac.mjs   -> "Arctri Rust", orange, installed beside Arctri
//
// The app lands in release/.build/tauri/, the dmg in release/v<version>/tauri/. CARGO_TARGET_DIR is honoured.
import { execFileSync } from 'node:child_process';
import { mkdirSync, rmSync } from 'node:fs';
import { homedir } from 'node:os';
import { delimiter, join, resolve } from 'node:path';
import { buildDir, ROOT, tauriDir, version } from './release-paths.mjs';

if (process.platform !== 'darwin') {
  console.error('build-tauri-mac.mjs only runs on macOS');
  process.exit(1);
}

const arch = process.arch === 'arm64' ? 'arm64' : 'x64';
const env = { ...process.env, PATH: `${process.env.PATH}${delimiter}${join(homedir(), '.cargo', 'bin')}` };
const run = (cmd, args) => execFileSync(cmd, args, { cwd: ROOT, env, stdio: 'inherit' });

const tauri = join(ROOT, 'node_modules', '.bin', 'tauri');
const flavor = process.env.ARCTRI_FLAVOR;
const appName = flavor ? `Arctri ${flavor}` : 'Arctri';
const config = [];
let icon;
if (flavor) {
  const icons = join(buildDir, 'flavor-icons');
  mkdirSync(icons, { recursive: true });
  icon = join(icons, 'source.png');
  run('swift', ['scripts/tint-icon.swift', 'build/icon.png', icon]);
  run(tauri, ['icon', icon, '--output', icons]);
  config.push('--config', JSON.stringify({
    productName: appName,
    identifier: `dev.arctri.${flavor.toLowerCase()}`,
    bundle: { icon: ['32x32.png', '128x128.png', '128x128@2x.png', 'icon.icns'].map((f) => join(icons, f)) },
  }));
}
run(tauri, ['build', '--bundles', 'app', ...config]);

const target = resolve(ROOT, process.env.CARGO_TARGET_DIR ?? 'target');
const out = join(buildDir, 'tauri', `mac-${arch}`);
const app = join(out, `${appName}.app`);
rmSync(app, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
run('/usr/bin/ditto', [join(target, 'release', 'bundle', 'macos', `${appName}.app`), app]);
run('/usr/bin/codesign', ['--verify', '--deep', '--strict', app]);

// Until the version is 1.x, the dmg must not take the name of the Electron build of the same version.
const suffix = version.startsWith('0.') ? '-tauri' : '';
const flavorArgs = flavor ? ['--flavor', flavor, '--icon', icon] : [];
run(process.execPath, ['scripts/build-mac-installer.mjs', '--arch', arch, '--payload', app, '--suffix', suffix, '--out', tauriDir, ...flavorArgs]);
