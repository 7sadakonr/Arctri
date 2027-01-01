// Builds the GPUI app for this Mac and wraps it in an `Install Arctri GPUI.app` and dmg.
//
//   node scripts/build-gpui-mac.mjs
//
// While the port is being completed the app is "Arctri GPUI": it installs beside Arctri and keeps its own data
// (ARCTRI_FLAVOR is compiled in). The app lands in release/.build/gpui/, the dmg with its checksum and notes in
// release/v<version>/gpui/. CARGO_TARGET_DIR is honoured.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, cpSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { delimiter, join, resolve } from 'node:path';
import { buildDir, gpuiDir, ROOT, version } from './release-paths.mjs';

if (process.platform !== 'darwin') {
  console.error('build-gpui-mac.mjs only runs on macOS');
  process.exit(1);
}

const arch = process.arch === 'arm64' ? 'arm64' : 'x64';
const flavor = 'GPUI';
const appName = `Arctri ${flavor}`;
const env = {
  ...process.env,
  ARCTRI_FLAVOR: flavor,
  PATH: `${process.env.PATH}${delimiter}${join(homedir(), '.cargo', 'bin')}`,
};
const run = (cmd, args) => execFileSync(cmd, args, { cwd: ROOT, env, stdio: 'inherit' });

run('cargo', ['build', '--release', '-p', 'arctri-app']);

const out = join(buildDir, 'gpui', `mac-${arch}`);
const app = join(out, `${appName}.app`);
const contents = join(app, 'Contents');
const resources = join(contents, 'Resources');
rmSync(app, { recursive: true, force: true });
mkdirSync(join(contents, 'MacOS'), { recursive: true });
mkdirSync(resources, { recursive: true });
const target = resolve(ROOT, process.env.CARGO_TARGET_DIR ?? 'target');
// the installer and the agents' commands look for Contents/MacOS/Arctri, whatever the bundle is called
copyFileSync(join(target, 'release', 'arctri-gpui'), join(contents, 'MacOS', 'Arctri'));
for (const dir of ['agent-hooks', 'bin', 'plugin-marketplace', 'shell-integration']) {
  cpSync(join(ROOT, 'resources', dir), join(resources, dir), { recursive: true });
}

// An orange icon, so it is not taken for the installed Arctri.
const icons = join(buildDir, 'gpui', 'icons');
const iconset = join(icons, 'AppIcon.iconset');
rmSync(icons, { recursive: true, force: true });
mkdirSync(iconset, { recursive: true });
const icon = join(icons, 'source.png');
run('swift', ['scripts/tint-icon.swift', 'build/icon.png', icon]);
for (const size of [16, 32, 128, 256, 512]) {
  for (const [scale, suffix] of [[1, ''], [2, '@2x']]) {
    run('sips', ['-z', `${size * scale}`, `${size * scale}`, icon, '--out', join(iconset, `icon_${size}x${size}${suffix}.png`)]);
  }
}
run('iconutil', ['-c', 'icns', iconset, '-o', join(resources, 'AppIcon.icns')]);

const plist = {
  CFBundleDevelopmentRegion: 'en',
  CFBundleDisplayName: appName,
  CFBundleExecutable: 'Arctri',
  CFBundleIconFile: 'AppIcon',
  CFBundleIdentifier: `dev.arctri.${flavor.toLowerCase()}`,
  CFBundleInfoDictionaryVersion: '6.0',
  CFBundleName: appName,
  CFBundlePackageType: 'APPL',
  CFBundleShortVersionString: version,
  CFBundleVersion: version,
  LSApplicationCategoryType: 'public.app-category.developer-tools',
  LSMinimumSystemVersion: '12.0',
};
const entries = Object.entries(plist).map(([k, v]) => `  <key>${k}</key>\n  <string>${v}</string>`).join('\n');
writeFileSync(join(contents, 'Info.plist'), `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
${entries}
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
`);
// the file icons are compiled in; their licence travels with them
copyFileSync(join(ROOT, 'src/renderer/public/file-icons/LICENSE.material-icon-theme.txt'), join(resources, 'LICENSE.material-icon-theme.txt'));
run('/usr/bin/codesign', ['--force', '--deep', '--sign', '-', app]);
run('/usr/bin/codesign', ['--verify', '--deep', '--strict', app]);

run(process.execPath, ['scripts/build-mac-installer.mjs', '--arch', arch, '--payload', app, '--flavor', flavor, '--icon', icon, '--out', gpuiDir]);

const sums = readdirSync(gpuiDir)
  .filter((f) => f.endsWith('.dmg'))
  .map((f) => `${createHash('sha256').update(readFileSync(join(gpuiDir, f))).digest('hex')}  ${f}\n`);
writeFileSync(join(gpuiDir, 'SHA256SUMS'), sums.join(''));
writeFileSync(join(gpuiDir, 'README.txt'), `${appName} ${version} (preview of the native interface)

Install
  1. Open the .dmg and double-click "Install ${appName}".
  2. It installs beside Arctri, with its own settings and data. Arctri is not changed.
  The app is signed ad hoc: macOS may ask you to allow it in System Settings > Privacy & Security.

Not finished yet
  Thai text in a terminal can show small gaps, because every letter keeps a column of its own. In the interface
  and the Markdown preview a Thai line can wrap inside a word. The input menu, find and replace, and the diff view
  have no Thai. Twice in about 40 early test runs the app opened on the welcome page without its tabs; one cause
  of that symptom is fixed, but 420 further rounds never showed it, so it is not known to be gone.

Not checked
  Codex. macOS notifications delivered from the installed app, the sounds by ear, Quit from the Dock, typing with
  a Thai input source, and pasting or dragging from Finder in a real window. The 30-minute memory soak was stopped
  after 14 minutes (no growth until then). Windows compiles and passes its tests in CI but has never been run.
  docs/gpui-parity.md lists every old case and how it was checked.
`);
