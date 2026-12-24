// electron-builder afterPack hook. On macOS node-pty starts every shell through a small helper program (spawn-helper) that
// must have its execute bit; it is unpacked next to the asar, and a lost bit shows up as "posix_spawnp failed" for every tab.
// This runs before the app is signed, so the signature covers the fixed mode.
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { makeSpawnHelpersExecutable } from './fix-spawn-helper.mjs';

export default async function afterPack(context) {
  if (context.electronPlatformName !== 'darwin') return;
  const unpacked = join(context.appOutDir, `${context.packager.appInfo.productFilename}.app`, 'Contents', 'Resources', 'app.asar.unpacked');
  if (!existsSync(unpacked)) return;
  const { found } = makeSpawnHelpersExecutable(unpacked);
  console.log(`afterPack: spawn-helper made executable (${found.length})`);
}
