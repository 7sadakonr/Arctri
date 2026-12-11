// Runs electron-builder for macOS with our dmgbuild wrapper (CUSTOM_DMGBUILD_PATH) after
// ensuring electron-builder's cached dmgbuild bundle is downloaded. Works locally and on CI.
import { spawnSync } from 'node:child_process';
import { resolve } from 'node:path';
import { dmgbuild } from './dmgbuild-bundle.mjs';

const { wrapper, env } = await dmgbuild();
const eb = resolve('node_modules/.bin/electron-builder');

const res = spawnSync(eb, process.argv.slice(2), {
  stdio: 'inherit',
  env: { ...env, CUSTOM_DMGBUILD_PATH: wrapper }
});
process.exit(res.status ?? 1);
