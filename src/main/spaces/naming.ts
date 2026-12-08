import { randomName } from '@shared/space-names';

export { randomName };

/** A name safe for a folder and a git branch: lowercase letters, digits and single dashes. */
export function slugify(input: string): string {
  return input
    .normalize('NFKD')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 40)
    .replace(/-+$/g, '');
}

/** The first free name: the wanted one (or a random one), then `-2`, `-3`... */
export function uniqueName(wanted: string | undefined, taken: ReadonlySet<string>, rand?: () => number): string {
  const base = slugify(wanted ?? '') || randomName(rand);
  if (!taken.has(base)) return base;
  for (let i = 2; i < 1000; i++) if (!taken.has(`${base}-${i}`)) return `${base}-${i}`;
  return `${base}-${Date.now().toString(36)}`;
}

export const branchFor = (name: string): string => `arctri/${name}`;
