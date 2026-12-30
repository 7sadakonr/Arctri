// Where builds go. release/.build holds what electron-builder writes and the unpacked apps (scratch, safe to delete);
// release/v<version>/ holds the files of one version that are handed out. electron-builder.yml names .build too.
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

export const ROOT = resolve(import.meta.dirname, '..');
export const version = JSON.parse(readFileSync(join(ROOT, 'package.json'), 'utf8')).version;
export const buildDir = join(ROOT, 'release', '.build');
export const versionDir = join(ROOT, 'release', `v${version}`);
// The two desktop shells of 1.x are handed out from folders of their own.
export const gpuiDir = join(versionDir, 'gpui');
export const tauriDir = join(versionDir, 'tauri');
