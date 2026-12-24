import { ExternalLink, GitBranch, SquareKanban, SquareTerminal } from 'lucide-react';
import type { ReactNode } from 'react';
import type { StiliCard } from '@shared/types/stili';
import { api } from '@/lib/api';
import { useT } from '@/lib/i18n';
import { useAgentStatus } from '@/stores/agent-status';
import { useSessions } from '@/stores/sessions';
import { spaceById } from '@/stores/spaces';
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from '@/components/ui/context-menu';
import { openBoard, openCardWorktree } from './actions';
import { tabOfCard } from './model';

/** The right-click menu of an agent row that stands for a stili card. */
export function CardMenu({ card, spaceId, children }: { card: StiliCard; spaceId: string; children: ReactNode }) {
  const t = useT();
  const statusById = useAgentStatus((s) => s.byId);
  const infos = useSessions((s) => s.infos);
  const tab = tabOfCard(card, statusById, infos);
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>{children}</ContextMenuTrigger>
      <ContextMenuContent onCloseAutoFocus={(e) => e.preventDefault()}>
        {tab && (
          <ContextMenuItem onSelect={() => useSessions.getState().setActive(tab)}><SquareTerminal size={14} className="text-fg-muted" /> {t('stili.menu.goToWorker')}</ContextMenuItem>
        )}
        {card.worktree && (
          <ContextMenuItem onSelect={() => void openCardWorktree(card, spaceId)}><GitBranch size={14} className="text-fg-muted" /> {t('spaces.menu.openWorktree')}</ContextMenuItem>
        )}
        {card.prUrl && (
          <ContextMenuItem onSelect={() => void api.app.openExternal(card.prUrl!)}><ExternalLink size={14} className="text-fg-muted" /> {t('stili.menu.openPr')}</ContextMenuItem>
        )}
        <ContextMenuItem onSelect={() => void openBoard(spaceById(spaceId))}><SquareKanban size={14} className="text-fg-muted" /> {t('stili.openBoard')}</ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}
