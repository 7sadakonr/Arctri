import type { EnvPath } from '@shared/types/env';
import type { Space } from '@shared/types/space';
import { tidyPath } from '../../lib/path';
import { isHomeFolder, projectName, toEnvPath, type RecentProject } from '../welcome/recent';

export interface RecentFolder {
  project: RecentProject;
  name: string;
  /** As a person reads it (`~/code/app`). */
  path: string;
  /** Already a workspace: choosing it goes there instead of making another. */
  open: boolean;
}

export const samePlace = (a: EnvPath, b: EnvPath): boolean =>
  a.env === b.env && a.path === b.path && (a.env !== 'wsl' || (b.env === 'wsl' && a.distro === b.distro));

/** The folders opened lately, newest first, for the "+" menu and the menu of the empty part of the list. */
export function recentFolders(recent: RecentProject[], spaces: Space[], limit: number): RecentFolder[] {
  return recent
    .filter((r) => !isHomeFolder(r.path))
    .slice(0, limit)
    .map((r) => ({
      project: r,
      name: projectName(r.path),
      path: tidyPath(r.path),
      open: spaces.some((s) => s.kind === 'project' && samePlace(s.path, toEnvPath(r)))
    }));
}
