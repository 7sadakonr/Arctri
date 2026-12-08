import { FolderOpen, Plus } from 'lucide-react';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuShortcut, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { useT } from '@/lib/i18n';
import { kbd } from '@/lib/platform';
import { newSpace, openRecent } from './actions';
import { useRecentFolders } from './useRecentFolders';

const BUTTON = 'rounded p-1 outline-none hover:bg-hover hover:text-fg focus-visible:ring-1 focus-visible:ring-accent';

/**
 * The "+": the folders opened lately, one click each, and "Open a folder…" at the bottom. With none yet it goes straight to the
 * folder picker, since a menu with one entry only adds a click.
 */
export function NewWorkspaceMenu() {
  const t = useT();
  const recent = useRecentFolders(8);
  if (recent.length === 0) {
    return (
      <button type="button" data-testid="space-new" aria-label={t('spaces.newTip')} title={t('spaces.newTip')} className={BUTTON} onClick={() => void newSpace()}>
        <Plus size={16} />
      </button>
    );
  }
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button type="button" data-testid="space-new" aria-label={t('spaces.newTipMenu')} title={t('spaces.newTipMenu')} className={BUTTON}>
          <Plus size={16} />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-[260px]" data-testid="space-new-menu">
        <DropdownMenuLabel className="px-2 py-1 text-[11px] text-fg-muted">{t('spaces.recent')}</DropdownMenuLabel>
        {recent.map((r) => (
          <DropdownMenuItem key={`${r.project.env}:${r.project.distro ?? ''}:${r.project.path}`} onSelect={() => void openRecent(r.project)} title={r.project.path} data-testid="recent-item">
            <span className="min-w-0 flex-1">
              <span className="block truncate font-medium">{r.name}</span>
              <span className="block truncate text-[11px] text-fg-muted">{r.path}</span>
            </span>
            {r.open && <span className="shrink-0 text-[11px] text-fg-muted">{t('spaces.opened')}</span>}
          </DropdownMenuItem>
        ))}
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={() => void newSpace()}>
          <FolderOpen size={14} className="text-fg-muted" /> {t('spaces.openFolderEllipsis')}
          <DropdownMenuShortcut>{kbd('Ctrl+Shift+N')}</DropdownMenuShortcut>
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
