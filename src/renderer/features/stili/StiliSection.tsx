import { Check, ChevronDown, ChevronRight, Circle, CircleDot, ExternalLink, GitBranch, SquareKanban, SquareTerminal, X } from 'lucide-react';
import { useMemo, useState } from 'react';
import type { StiliAgent, StiliCard, StiliStep } from '@shared/types/stili';
import { api } from '@/lib/api';
import { cn } from '@/lib/cn';
import { useT } from '@/lib/i18n';
import { useAgentStatus } from '@/stores/agent-status';
import { useSessions } from '@/stores/sessions';
import { spaceById, useSpaces } from '@/stores/spaces';
import { useStili } from '@/stores/stili';
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from '@/components/ui/context-menu';
import { Dot } from '../spaces/Dot';
import { openBoard, openCard, openCardWorktree, openStepWorktree } from './actions';
import { cardFive, cardsFor, tabOfCard, type Cards } from './model';

/** The most finished agents shown beside the ones still going. */
const MAX_DONE = 5;

const STEP_ICON = { todo: Circle, doing: CircleDot, done: Check, failed: X } as const;
const STEP_COLOR = { todo: 'text-fg-muted', doing: 'text-fg', done: 'text-ok', failed: 'text-danger' } as const;

const BUTTON = 'rounded outline-none focus-visible:ring-1 focus-visible:ring-accent';

/** What the section lists, or `undefined` while it has no place in the rail. */
export function useStiliCards(): Cards | undefined {
  const snapshot = useStili((s) => s.snapshot);
  const spaces = useSpaces((s) => s.spaces);
  return useMemo(() => {
    if (snapshot.state !== 'on') return undefined;
    const cards = cardsFor(snapshot, spaces);
    return cards.matched ? cards : undefined;
  }, [snapshot, spaces]);
}

export function StiliSection({ cards }: { cards: Cards }) {
  const t = useT();
  /** What the person opened or closed; a card they have not touched follows its status. */
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const first = cards.rows[0]?.spaceId;
  return (
    <>
      <div className="h-px shrink-0 bg-border" />
      <div data-testid="stili-section" className="flex max-h-[35%] min-h-[72px] flex-col">
        <div className="flex shrink-0 items-center justify-between px-4 pb-1 pt-4 text-fg-muted">
          <span className="text-[14px]">
            stili
            {cards.backlog > 0 && <span className="ml-2 text-[12px]">{t('stili.backlog', { n: cards.backlog })}</span>}
          </span>
          <button
            type="button"
            aria-label={t('stili.openBoard')}
            title={t('stili.openBoard')}
            className={cn('p-1 hover:bg-hover hover:text-fg', BUTTON)}
            onClick={() => void openBoard(spaceById(first ?? useSpaces.getState().activeSpaceId))}
          >
            <SquareKanban size={16} />
          </button>
        </div>
        <div className="min-h-0 overflow-y-auto px-2 pb-2" role="list">
          {cards.rows.length === 0 && <p className="px-2 py-1 text-[12px] text-fg-muted">{t('stili.noCards')}</p>}
          {cards.rows.map(({ card, spaceId }) => {
            const id = `${card.projectId}:${card.id}`;
            const expanded = open[id] ?? (card.status === 'running' || card.status === 'escalated');
            return <CardItem key={id} card={card} spaceId={spaceId} expanded={expanded} onToggle={() => setOpen((o) => ({ ...o, [id]: !expanded }))} />;
          })}
        </div>
      </div>
    </>
  );
}

function CardItem({ card, spaceId, expanded, onToggle }: { card: StiliCard; spaceId: string; expanded: boolean; onToggle: () => void }) {
  const t = useT();
  const statusById = useAgentStatus((s) => s.byId);
  const infos = useSessions((s) => s.infos);
  const activeId = useSessions((s) => s.activeId);
  const tab = tabOfCard(card, statusById, infos);
  const parts = card.steps.length > 0 || card.agents.length > 0;
  const status = t(`stili.status.${card.status}` as 'stili.status.running');
  return (
    <div role="listitem">
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <div
            data-testid="stili-card"
            data-key={card.key}
            title={[`${card.key} ${card.title}`, status, card.reason].filter(Boolean).join(' · ')}
            className={cn('flex items-center gap-1 rounded-lg pr-2.5 hover:bg-hover', tab && tab === activeId && 'bg-hover')}
            onContextMenu={(e) => e.stopPropagation()}
          >
            {parts ? (
              <button
                type="button"
                aria-expanded={expanded}
                aria-label={t(expanded ? 'stili.collapse' : 'stili.expand', { key: card.key })}
                className={cn('ml-1 shrink-0 p-0.5 text-fg-muted hover:text-fg', BUTTON)}
                onClick={onToggle}
              >
                {expanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
              </button>
            ) : (
              <span aria-hidden className="ml-1 w-[18px] shrink-0" />
            )}
            <button type="button" className={cn('flex min-w-0 flex-1 items-center gap-2 py-1.5 text-left', BUTTON)} onClick={() => void openCard(card, spaceId)}>
              <span className="shrink-0 text-[12px] text-fg-muted">{card.key}</span>
              <span className="min-w-0 flex-1 truncate font-medium text-fg">{card.title}</span>
              {card.asks > 0 && (
                <span className="shrink-0 text-[12px] text-warn" aria-label={t('stili.asks', { n: card.asks })} title={t('stili.asks', { n: card.asks })}>
                  {card.asks}
                </span>
              )}
              <Dot five={cardFive(card)} />
              <span className="sr-only">{status}</span>
            </button>
          </div>
        </ContextMenuTrigger>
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
      {expanded && parts && <Parts card={card} spaceId={spaceId} />}
    </div>
  );
}

/** The card's steps, then its agents; an agent that is one of the steps is not listed twice. */
function Parts({ card, spaceId }: { card: StiliCard; spaceId: string }) {
  const steps = new Set(card.steps.map((s) => s.id));
  const agents = card.agents.filter((a) => !steps.has(a.id));
  const crowded = agents.filter((a) => a.state !== 'done').length > MAX_DONE;
  const shown = crowded ? agents.filter((a) => a.state !== 'done') : agents;
  const ids = new Set([...steps, ...shown.map((a) => a.id)]);
  return (
    <div className="pb-1 pl-6">
      {card.steps.map((step) => (
        <Step key={step.id} card={card} step={step} spaceId={spaceId} />
      ))}
      {shown.map((a) => (
        <Agent key={a.id} agent={a} nested={!!a.parent && ids.has(a.parent)} />
      ))}
    </div>
  );
}

function Step({ card, step, spaceId }: { card: StiliCard; step: StiliStep; spaceId: string }) {
  const t = useT();
  const Icon = STEP_ICON[step.status];
  const label = t(`stili.step.${step.status}` as 'stili.step.todo');
  const body = (
    <>
      <span role="img" aria-label={label} title={label} className={cn('shrink-0', STEP_COLOR[step.status])}>
        <Icon size={12} />
      </span>
      <span className="min-w-0 flex-1 truncate">{step.title}</span>
      {step.worktree && <GitBranch size={12} aria-hidden className="shrink-0 text-fg-muted" />}
    </>
  );
  const row = 'flex w-full items-center gap-2 px-2 py-1 text-left text-[12px] text-fg';
  return step.worktree ? (
    <button type="button" data-testid="stili-step" title={step.title} className={cn(row, 'hover:bg-hover', BUTTON)} onClick={() => void openStepWorktree(card, step, spaceId)}>
      {body}
    </button>
  ) : (
    <div data-testid="stili-step" title={step.title} className={row}>
      {body}
    </div>
  );
}

function Agent({ agent, nested }: { agent: StiliAgent; nested: boolean }) {
  const t = useT();
  const state = t(`stili.agent.${agent.state}` as 'stili.agent.working');
  return (
    <div data-testid="stili-agent" title={[agent.title, state, agent.activity].filter(Boolean).join(' · ')} className={cn('flex items-start gap-2 px-2 py-1 text-[12px]', nested && 'ml-4')}>
      <span className="flex h-[18px] items-center">
        <Dot five={agent.state === 'working' ? 'working' : agent.state === 'done' ? 'done' : agent.state === 'waiting' ? 'blocked' : 'idle'} />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block truncate text-fg">{agent.title}</span>
        {agent.activity && <span className="block truncate text-[11px] text-fg-muted">{agent.activity}</span>}
        <span className="sr-only">{state}</span>
      </span>
    </div>
  );
}
