import { existsSync } from 'node:fs';
import { dirname, join } from 'node:path';

let override: string | undefined;

/** Called once at startup in the packaged app (process.resourcesPath). */
export function setResourcesDir(dir: string): void {
  override = dir;
}

/** Directory that contains `shell-integration/`. Works from source, vitest and the bundle. */
export function resourcesDir(): string {
  if (override) return override;
  let dir = import.meta.dirname;
  for (let i = 0; i < 6; i++) {
    const candidate = join(dir, 'resources');
    if (existsSync(join(candidate, 'shell-integration'))) return candidate;
    dir = dirname(dir);
  }
  throw new Error('shell-integration resources not found');
}

export const integrationDir = (): string => join(resourcesDir(), 'shell-integration');

/** The script agent CLIs run to report their status. */
export const hookScript = (): string => join(resourcesDir(), 'agent-hooks', 'arctri-hook.sh');

/** The skill file that teaches an agent what Arctri offers. */
export const arctriSkillFile = (): string => join(resourcesDir(), 'skills', 'arctri', 'SKILL.md');

/** Read-only PDF.js CMap, standard font and wasm folders (packaged under resources/pdfjs, or in node_modules during dev). */
export function pdfAssetDir(kind: 'cmap' | 'font' | 'wasm'): string | undefined {
  const sub = kind === 'cmap' ? 'cmaps' : kind === 'font' ? 'standard_fonts' : 'wasm';
  if (override) {
    const packaged = join(override, 'pdfjs', sub);
    if (existsSync(packaged)) return packaged;
  }
  let dir = import.meta.dirname;
  for (let i = 0; i < 8; i++) {
    const candidate = join(dir, 'node_modules', 'pdfjs-dist', sub);
    if (existsSync(candidate)) return candidate;
    dir = dirname(dir);
  }
  return undefined;
}
