import { ChevronRight } from 'lucide-react';
import { useT } from '@/lib/i18n';
import { toggleRail } from './actions';

/** What is left of the workspaces column when it is hidden: a thin strip that brings it back. */
export function RailHandle() {
  const t = useT();
  return (
    <button
      type="button"
      data-testid="space-rail-show"
      aria-label={t('spaces.show')}
      title={t('spaces.show')}
      onClick={() => toggleRail()}
      className="flex w-5 shrink-0 items-start justify-center border-r border-border bg-bg pt-3 text-fg-muted hover:bg-hover hover:text-fg"
    >
      <ChevronRight size={14} />
    </button>
  );
}
