import { existsSync } from 'node:fs';
import { delimiter, dirname, join } from 'node:path';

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

/** The folder with the `arctri` command that agents and people run inside a tab. */
export const binDir = (): string => join(resourcesDir(), 'bin');

/** The marketplace folder (one plugin, "arctri") that `claude plugin marketplace add` registers. */
export const pluginMarketplaceDir = (): string => join(resourcesDir(), 'plugin-marketplace');

/** The plugin itself (the /arctri:... commands): what `claude` is started with in Arctri's tabs while it is not installed in Claude Code. */
export const pluginDir = (): string => join(pluginMarketplaceDir(), 'plugin');

/** `PATH` with Arctri's `bin` first, so `arctri` works in every tab on this computer. */
export function pathWithArctriBin(path: string | undefined): string {
  const bin = binDir();
  return [bin, ...(path ?? '').split(delimiter).filter((p) => p && p !== bin)].join(delimiter);
}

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
