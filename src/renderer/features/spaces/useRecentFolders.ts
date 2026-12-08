import { useMemo } from 'react';
import { useSpaces } from '@/stores/spaces';
import { useUi } from '@/stores/ui';
import { recentFolders, type RecentFolder } from './recent-folders';

export function useRecentFolders(limit: number): RecentFolder[] {
  const recent = useUi((s) => s.prefs.recentProjects);
  const spaces = useSpaces((s) => s.spaces);
  return useMemo(() => recentFolders(recent, spaces, limit), [recent, spaces, limit]);
}
