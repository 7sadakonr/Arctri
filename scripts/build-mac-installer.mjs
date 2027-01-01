// Builds a native double-click macOS installer (`Install Arctri.app`) and the `.dmg` it is shared in
// from the unpacked `release/.build/mac-<arch>/Arctri.app` produced by `electron-builder --mac --dir`.
//
// Usage:
//   node scripts/build-mac-installer.mjs [--arch arm64|x64] [--payload <Arctri.app>] [--suffix <added to the dmg name>] [--out <folder for the dmg>]
import { execFileSync } from 'node:child_process';
import {
  accessSync,
  constants,
  copyFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { dmgbuild } from './dmgbuild-bundle.mjs';
import { buildDir, versionDir } from './release-paths.mjs';

if (process.platform !== 'darwin') {
  console.error('build-mac-installer.mjs only runs on macOS');
  process.exit(1);
}

const ROOT = resolve(import.meta.dirname, '..');
const pkg = JSON.parse(readFileSync(join(ROOT, 'package.json'), 'utf8'));
const version = pkg.version;

const args = process.argv.slice(2);
const archIdx = args.indexOf('--arch');
const arch = archIdx >= 0 ? args[archIdx + 1] : (process.arch === 'arm64' ? 'arm64' : 'x64');
if (!['arm64', 'x64'].includes(arch)) {
  console.error(`Unsupported arch: ${arch}`);
  process.exit(2);
}

const option = (name) => (args.includes(name) ? args[args.indexOf(name) + 1] : undefined);
// `--flavor Rust` makes "Arctri Rust": another name and icon, installed beside Arctri instead of over it.
const flavor = option('--flavor');
const appName = flavor ? `Arctri ${flavor}` : 'Arctri';
const iconPng = option('--icon') ? resolve(option('--icon')) : join(ROOT, 'build/icon.png');
const payload = option('--payload');
const unpackedCandidates = arch === 'arm64'
  ? ['mac-arm64/Arctri.app', 'mac/Arctri.app']
  : ['mac/Arctri.app', 'mac-x64/Arctri.app'];
const payloadSource = (payload ? [resolve(payload)] : unpackedCandidates.map((rel) => join(buildDir, rel))).find((p) => existsSync(p));

if (!payloadSource) {
  console.error(`Unpacked Arctri.app not found. Checked:\n  ${unpackedCandidates.join('\n  ')}`);
  console.error('Run `electron-builder --mac --dir` first.');
  process.exit(1);
}

// main.swift refuses an installed bundle without it, after the copy
accessSync(join(payloadSource, 'Contents', 'MacOS', 'Arctri'), constants.X_OK);

function run(cmd, cmdArgs) {
  execFileSync(cmd, cmdArgs, { stdio: 'inherit' });
}

function dirBytes(dir) {
  let total = 0;
  const stack = [dir];
  while (stack.length > 0) {
    const cur = stack.pop();
    for (const entry of readdirSync(cur)) {
      const full = join(cur, entry);
      const st = lstatSync(full);
      if (st.isDirectory()) {
        stack.push(full);
      } else if (st.isFile()) {
        total += st.size;
      }
    }
  }
  return total;
}

function buildIcns(pngPath, outIcns) {
  const work = mkdtempSync(join(tmpdir(), 'arctri-icns-'));
  const iconset = join(work, 'AppIcon.iconset');
  mkdirSync(iconset, { recursive: true });
  const sizes = [16, 32, 128, 256, 512];
  try {
    for (const s of sizes) {
      run('sips', ['-z', String(s), String(s), pngPath, '--out', join(iconset, `icon_${s}x${s}.png`)]);
      const s2 = s * 2;
      run('sips', ['-z', String(s2), String(s2), pngPath, '--out', join(iconset, `icon_${s}x${s}@2x.png`)]);
    }
    run('iconutil', ['-c', 'icns', iconset, '-o', outIcns]);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

const outApp = join(buildDir, `Install ${appName}.app`);
const outDir = option('--out') ? resolve(option('--out')) : versionDir;
const outDmg = join(outDir, `${appName.replace(' ', '-')}-${version}${option('--suffix') ?? ''}-${arch}.dmg`);
mkdirSync(outDir, { recursive: true });

rmSync(outApp, { recursive: true, force: true });
rmSync(outDmg, { force: true });

const contentsDir = join(outApp, 'Contents');
const macosDir = join(contentsDir, 'MacOS');
const resourcesDir = join(contentsDir, 'Resources');
const uiDir = join(resourcesDir, 'ui');
const fontsDir = join(uiDir, 'fonts');
const payloadDir = join(resourcesDir, 'payload');

mkdirSync(macosDir, { recursive: true });
mkdirSync(fontsDir, { recursive: true });
mkdirSync(payloadDir, { recursive: true });

// 1. Compile native Swift installer binary
const swiftTarget = arch === 'arm64' ? 'arm64-apple-macos12.0' : 'x86_64-apple-macos12.0';
const binPath = join(macosDir, 'InstallArctri');
let swiftSource = join(ROOT, 'installer/macos/main.swift');
if (flavor) {
  const work = mkdtempSync(join(tmpdir(), 'arctri-flavor-'));
  swiftSource = join(work, 'main.swift');
  const source = readFileSync(join(ROOT, 'installer/macos/main.swift'), 'utf8')
    .replaceAll('Arctri.app', `${appName}.app`)
    .replaceAll('dev.arctri.app', `dev.arctri.${flavor.toLowerCase()}`)
    .replaceAll('Install Arctri', `Install ${appName}`)
    // the agents keep the commands of the Arctri that is already installed
    .replace('let skills = self.installAgentSkills(app: targetApp)', 'let skills: [String: String]? = nil');
  writeFileSync(swiftSource, source);
}
console.log(`Compiling native installer (${swiftTarget})...`);
run('swiftc', [
  '-O',
  '-target', swiftTarget,
  '-framework', 'Cocoa',
  '-framework', 'WebKit',
  swiftSource,
  '-o', binPath,
]);

// 2. Write Info.plist
const infoPlist = `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Install ${appName}</string>
  <key>CFBundleExecutable</key>
  <string>InstallArctri</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>dev.arctri.installer${flavor ? `.${flavor.toLowerCase()}` : ''}</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Install ${appName}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${version}</string>
  <key>CFBundleVersion</key>
  <string>${version}</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
`;
writeFileSync(join(contentsDir, 'Info.plist'), infoPlist, 'utf8');

// 3. Build AppIcon.icns
console.log('Building AppIcon.icns...');
buildIcns(iconPng, join(resourcesDir, 'AppIcon.icns'));

// 4. Copy UI assets + local fonts + installer-meta.json
const ui = readFileSync(join(ROOT, 'installer/macos/ui.html'), 'utf8');
writeFileSync(join(uiDir, 'index.html'), flavor ? ui.replace(/\bArctri\b/g, appName) : ui);
copyFileSync(iconPng, join(uiDir, 'icon.png'));

const fontFiles = [
  ['@fontsource/roboto/files/roboto-latin-400-normal.woff2', 'roboto-latin-400-normal.woff2'],
  ['@fontsource/roboto/files/roboto-latin-500-normal.woff2', 'roboto-latin-500-normal.woff2'],
  ['@fontsource/roboto-mono/files/roboto-mono-latin-400-normal.woff2', 'roboto-mono-latin-400-normal.woff2'],
  ['@fontsource/roboto-mono/files/roboto-mono-latin-500-normal.woff2', 'roboto-mono-latin-500-normal.woff2'],
  ['@fontsource/roboto-mono/files/roboto-mono-latin-600-normal.woff2', 'roboto-mono-latin-600-normal.woff2'],
];
for (const [srcRel, dstName] of fontFiles) {
  copyFileSync(join(ROOT, 'node_modules', srcRel), join(fontsDir, dstName));
}

const installBytes = dirBytes(payloadSource);
const installSizeMB = Math.max(1, Math.round(installBytes / 1_000_000));
const meta = {
  version,
  arch,
  installBytes,
  installSizeLabel: `${installSizeMB} MB`,
};
writeFileSync(join(uiDir, 'installer-meta.json'), JSON.stringify(meta, null, 2) + '\n', 'utf8');

// 5. Embed Arctri.app payload via ditto (preserves symlinks & signatures)
console.log(`Embedding payload (${installSizeMB} MB)...`);
run('/usr/bin/ditto', [payloadSource, join(payloadDir, `${appName}.app`)]);

// 6. Ad-hoc sign the installer wrapper (without --deep so embedded Arctri.app stays untouched)
console.log('Signing Install Arctri.app (ad-hoc)...');
run('/usr/bin/codesign', ['--force', '--sign', '-', outApp]);
// Finder may have cached a blank icon while the bundle was still being filled; a new modification time makes it look again.
run('/usr/bin/touch', [outApp]);

// 7. Put it in a disk image: one icon, double-click to install
console.log(`Packaging ${outDmg}...`);
const { wrapper, env } = await dmgbuild();
const settingsDir = mkdtempSync(join(tmpdir(), 'arctri-dmg-'));
try {
  const settings = join(settingsDir, 'settings.json');
  writeFileSync(settings, JSON.stringify({
    title: `Install ${appName}`,
    icon: join(resourcesDir, 'AppIcon.icns'),
    background: join(ROOT, 'build/dmg-installer-background.png'),
    format: 'UDZO',
    'icon-size': 112,
    'text-size': 13,
    window: { position: { x: 400, y: 200 }, size: { width: 660, height: 456 } },
    contents: [{ x: 330, y: 206, type: 'file', path: outApp }],
  }));
  execFileSync(wrapper, ['-s', settings, `Install ${appName}`, outDmg], { stdio: 'inherit', env });
} finally {
  rmSync(settingsDir, { recursive: true, force: true });
}

console.log('Done:');
console.log(`  App: ${outApp}`);
console.log(`  Disk image: ${outDmg}`);
