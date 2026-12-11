// Runs electron-builder for macOS with our dmgbuild wrapper (CUSTOM_DMGBUILD_PATH) after
// ensuring electron-builder's cached dmgbuild bundle is downloaded. Works locally and on CI.
import { spawnSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';

const require = createRequire(import.meta.url);
const { downloadBuilderToolset } = require('app-builder-lib/out/util/electronGet');

const arch = process.arch === 'arm64' ? 'arm64' : 'x86_64';
const bundleDir = await downloadBuilderToolset({
  releaseName: 'dmg-builder@1.2.5',
  filenameWithExt: `dmgbuild-bundle-${arch}-75c8a6c.tar.gz`,
  checksums: {
    'dmgbuild-bundle-arm64-75c8a6c.tar.gz': '793404d0c96687e27d5ee40a668d498c92e36a64d6c2906df511031adb33cbeb',
    'dmgbuild-bundle-x86_64-75c8a6c.tar.gz': '1664972f9cc2d6e8fce3b63e42cd30078aff602669c5856939c4519921200433'
  }
});

const realDmgbuild = resolve(bundleDir, 'dmgbuild');
const wrapper = resolve('scripts/dmgbuild-wrap.sh');
const eb = resolve('node_modules/.bin/electron-builder');

const res = spawnSync(eb, process.argv.slice(2), {
  stdio: 'inherit',
  env: {
    ...process.env,
    ARCTRI_REAL_DMGBUILD: realDmgbuild,
    CUSTOM_DMGBUILD_PATH: wrapper
  }
});
process.exit(res.status ?? 1);
