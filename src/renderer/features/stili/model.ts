import type { AgentStatus } from '@shared/types/agent-status';
import type { SessionInfo } from '@shared/types/session';
import type { Space } from '@shared/types/space';
import type { StiliCard, StiliCardStatus, StiliSnapshot, StiliStep } from '@shared/types/stili';
import type { FiveState } from '../spaces/priority';

export interface CardRow {
  card: StiliCard;
  spaceId: string;
}

export interface Cards {
  rows: CardRow[];
  /** Backlog cards are counted, not listed. */
  backlog: number;
  /** A workspace is open on one of stili's projects. */
  matched: boolean;
}

const LISTED: ReadonlySet<StiliCardStatus> = new Set(['running', 'escalated', 'queued', 'pr', 'done', 'stopped']);
const MAX_NAME = 60;

const trimEnd = (p: string): string => p.replace(/[\\/]+$/, '');
const cut = (s: string): string => [...s].slice(0, MAX_NAME).join('').trimEnd();

/** The cards of the projects that are open as workspaces, each with the workspace it is opened from. */
export function cardsFor(snapshot: StiliSnapshot, spaces: Space[]): Cards {
  const spaceOfProject = new Map<string, string>();
  for (const project of snapshot.projects) {
    const path = trimEnd(project.path);
    const own = spaces.filter((s) => s.path.env === 'local' && trimEnd(s.repoRoot.path) === path);
    const space = own.filter((s) => s.kind === 'project').sort((a, b) => a.createdAt - b.createdAt)[0] ?? own[0];
    if (space) spaceOfProject.set(project.id, space.id);
  }
  const rows: CardRow[] = [];
  let backlog = 0;
  for (const card of snapshot.cards) {
    const spaceId = spaceOfProject.get(card.projectId);
    if (!spaceId) continue;
    if (card.status === 'backlog') backlog++;
    else if (LISTED.has(card.status)) rows.push({ card, spaceId });
  }
  return { rows, backlog, matched: spaceOfProject.size > 0 };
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

export function cardFive(card: StiliCard): FiveState {
  if (card.asks > 0 || card.status === 'escalated') return 'blocked';
  if (card.status === 'running') return 'working';
  return card.status === 'pr' || card.status === 'done' ? 'done' : 'idle';
}

export const cardName = (card: StiliCard): string => cut(`${card.key} ${card.title}`);
export const stepName = (card: StiliCard, step: StiliStep): string => cut(`${card.key} ${step.id} ${step.title}`);
