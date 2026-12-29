// Run after electron-builder: moves the installers and updater files out of release/.build into release/v<version>/.
import { mkdirSync, readdirSync, renameSync } from 'node:fs';
import { join } from 'node:path';
import { buildDir, versionDir } from './release-paths.mjs';

const handedOut = /\.(dmg|zip|exe|blockmap)$|^latest.*\.yml$/;
const files = readdirSync(buildDir, { withFileTypes: true }).filter((e) => e.isFile() && handedOut.test(e.name));
mkdirSync(versionDir, { recursive: true });
for (const f of files) renameSync(join(buildDir, f.name), join(versionDir, f.name));
console.log(`${files.length} file(s) -> ${versionDir}`);
