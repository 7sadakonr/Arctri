import { Folder } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { useT } from '@/lib/i18n';
import { spaceById, spaceLabel, useSpaceNames, useSpaces } from '@/stores/spaces';
import { openTerminalIn } from './actions';

/** What the grid shows when the workspace in front has no tabs (none yet after a start, or the last one was closed). */
export function EmptySpace() {
  const t = useT();
  const space = useSpaces((s) => spaceById(s.activeSpaceId));
  const where = useSpaces((s) => (space ? s.where[space.id] : undefined));
  const label = space ? spaceLabel(space, where) : undefined;
  const shownName = useSpaceNames().get(space?.id ?? '') ?? label?.name;
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 px-6 text-center text-fg-muted" data-testid="space-empty">
      {space && (
        <div className="flex min-w-0 max-w-full flex-col items-center gap-1">
          <span className="flex items-center gap-1.5 text-sm font-medium text-fg">
            <Folder size={14} /> {shownName ?? space.name}
          </span>
          <span className="max-w-full truncate text-[11px]" dir="rtl"><bdi>{label?.path ?? space.path.path}</bdi></span>
        </div>
      )}
      <p className="text-sm">{t('spaces.emptyTitle')}</p>
      {space && (
        <Button variant="outline" onClick={() => void openTerminalIn(space)} data-testid="space-empty-open">
          {t('spaces.emptyOpen')}
        </Button>
      )}
    </div>
  );
}
