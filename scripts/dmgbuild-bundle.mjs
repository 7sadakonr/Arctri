// electron-builder's cached dmgbuild bundle (downloaded when missing), run through our wrapper (scripts/dmgbuild-polish.py).
import { createRequire } from 'node:module';
import { resolve } from 'node:path';

const require = createRequire(import.meta.url);
const { downloadBuilderToolset } = require('app-builder-lib/out/util/electronGet');

/** @returns the wrapper to run in place of dmgbuild, and the environment it needs */
export async function dmgbuild() {
  const arch = process.arch === 'arm64' ? 'arm64' : 'x86_64';
  const bundleDir = await downloadBuilderToolset({
    releaseName: 'dmg-builder@1.2.5',
    filenameWithExt: `dmgbuild-bundle-${arch}-75c8a6c.tar.gz`,
    checksums: {
      'dmgbuild-bundle-arm64-75c8a6c.tar.gz': '793404d0c96687e27d5ee40a668d498c92e36a64d6c2906df511031adb33cbeb',
      'dmgbuild-bundle-x86_64-75c8a6c.tar.gz': '1664972f9cc2d6e8fce3b63e42cd30078aff602669c5856939c4519921200433'
    }
  });
  return {
    wrapper: resolve(import.meta.dirname, 'dmgbuild-wrap.sh'),
    env: { ...process.env, ARCTRI_REAL_DMGBUILD: resolve(bundleDir, 'dmgbuild') }
  };
}
