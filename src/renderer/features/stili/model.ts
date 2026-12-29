import type { AgentStatus } from '@shared/types/agent-status';
import type { SessionInfo } from '@shared/types/session';
import type { Space } from '@shared/types/space';
import type { StiliCard, StiliSnapshot } from '@shared/types/stili';
import { urgency, type AgentRow, type FiveState } from '../spaces/priority';

export interface CardRow {
  card: StiliCard;
  spaceId: string;
}

const MAX_NAME = 60;

const trimEnd = (p: string): string => p.replace(/[\\/]+$/, '');
const cut = (s: string): string => [...s].slice(0, MAX_NAME).join('').trimEnd();

export function cardFive(card: StiliCard): FiveState {
  if (card.asks > 0 || card.status === 'escalated') return 'blocked';
  if (card.status === 'running') return 'working';
  return card.status === 'pr' || card.status === 'done' ? 'done' : 'idle';
}

/**
 * The cards that are agents right now (working, or waiting for the person), each under the workspace it belongs to: the open
 * workspace of its worktree, else that of its project. The rest is read on stili's board. A card typed in a terminal is left
 * out: the tab it was typed in is the agent.
 */
export function cardsFor(snapshot: StiliSnapshot, spaces: Space[]): CardRow[] {
  if (snapshot.state !== 'on') return [];
  const local = spaces.filter((s) => s.path.env === 'local');
  const spaceOfProject = new Map<string, string>();
  for (const project of snapshot.projects) {
    const path = trimEnd(project.path);
    const own = local.filter((s) => trimEnd(s.repoRoot.path) === path);
    const space = own.filter((s) => s.kind === 'project').sort((a, b) => a.createdAt - b.createdAt)[0] ?? own[0];
    if (space) spaceOfProject.set(project.id, space.id);
  }
  return snapshot.cards.flatMap((card) => {
    const five = cardFive(card);
    const project = spaceOfProject.get(card.projectId);
    if (!project || card.terminal || (five !== 'working' && five !== 'blocked')) return [];
    const own = card.worktree ? local.find((s) => trimEnd(s.path.path) === trimEnd(card.worktree!))?.id : undefined;
    return [{ card, spaceId: own ?? project }];
  });
}

/** The tab whose agent is the card's worker, while that tab is still alive. */
export function tabOfCard(
  card: StiliCard,
  statusById: Record<string, AgentStatus | undefined>,
  infos: Record<string, SessionInfo | undefined>
): string | undefined {
  if (!card.sessionId) return undefined;
  return Object.keys(statusById).find((id) => {
    const info = infos[id];
    return statusById[id]?.agentSessionId === card.sessionId && !!info && info.state !== 'exited' && info.state !== 'failed';
  });
}

/**
 * The rows of the Agents list with stili's cards in them: a card whose worker has a tab goes onto that tab's row, any other
 * card gets a row of its own. Most urgent first, like `agentRows`.
 */
export function withCards(
  rows: AgentRow[],
  cards: CardRow[],
  statusById: Record<string, AgentStatus | undefined>,
  infos: Record<string, SessionInfo | undefined>
): AgentRow[] {
  if (cards.length === 0) return rows;
  const out = rows.map((r) => ({ ...r }));
  cards.forEach(({ card, spaceId }, index) => {
    const blocked = cardFive(card) === 'blocked';
    const state = blocked ? ('needs-approval' as const) : ('working' as const);
    const tab = tabOfCard(card, statusById, infos);
    const own = out.find((r) => r.sessionId === tab && !r.card);
    if (own) {
      own.card = card;
      if (blocked) Object.assign(own, { state, rank: urgency(state, false) * 10_000 + (own.rank % 10_000) });
      return;
    }
    out.push({
      sessionId: `stili:${card.projectId}:${card.id}`, spaceId, n: 0, agent: 'claude', agentId: 'claude-code', title: card.title,
      since: card.startedAt ?? 0, turnSince: card.startedAt ?? 0, state, unread: false, card,
      rank: urgency(state, false) * 10_000 + 9_000 + index
    });
  });
  return out.sort((a, b) => a.rank - b.rank);
}

/** What the pointer reads over a card's row: the rest of the card, which the row has no room for. */
export function cardDetails(card: StiliCard, status: string): string {
  const done = card.steps.filter((s) => s.status === 'done').length;
  return [
    `${card.key} ${card.title}`,
    status,
    card.reason,
    card.now,
    card.steps.length > 0 ? `${done}/${card.steps.length}` : '',
    ...card.agents.filter((a) => a.state === 'working').map((a) => a.title)
  ].filter(Boolean).join(' · ');
}

export const cardName = (card: StiliCard): string => cut(`${card.key} ${card.title}`);
