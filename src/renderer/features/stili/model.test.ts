import { describe, expect, it } from 'vitest';
import type { AgentStatus } from '@shared/types/agent-status';
import type { SessionInfo } from '@shared/types/session';
import type { Space } from '@shared/types/space';
import type { StiliCard, StiliSnapshot } from '@shared/types/stili';
import type { AgentRow } from '../spaces/priority';
import { cardDetails, cardFive, cardName, cardsFor, tabOfCard, withCards } from './model';

const card = (patch: Partial<StiliCard> = {}): StiliCard => ({
  id: 'c1', projectId: 'p1', key: 'ARC-1', title: 'Fix the login page', status: 'running', steps: [], agents: [], asks: 0, ...patch
});
const root = { env: 'local', path: '/w/proj' } as Space['path'];
const space = (id: string, patch: Partial<Space> = {}): Space => ({
  id, kind: 'project', repoRoot: root, path: root, name: id, branch: 'main',
  baseBranch: 'main', createdBy: 'user', sessionIds: [], state: 'ready', createdAt: 1, ...patch
});
const snapshot = (cards: StiliCard[], path = '/w/proj/'): StiliSnapshot => ({ state: 'on', projects: [{ id: 'p1', name: 'proj', path, workers: 0 }], cards });

describe('cardsFor', () => {
  const ids = (cards: StiliCard[], spaces: Space[] = [space('a')]) => cardsFor(snapshot(cards), spaces).map((r) => r.card.id);

  it('lists only the cards that work or wait for the person', () => {
    const all = (['running', 'escalated', 'queued', 'pr', 'done', 'stopped', 'backlog', 'closed'] as const).map((status) => card({ id: status, status }));
    expect(ids(all)).toEqual(['running', 'escalated']);
    expect(ids([card({ id: 'asks', status: 'queued', asks: 1 })])).toEqual(['asks']);
  });

  it('leaves out a card typed in a terminal: its tab is the agent', () => {
    expect(ids([card({ terminal: true })])).toEqual([]);
  });

  it('puts a card under the open workspace of its worktree, else the oldest workspace of the project', () => {
    const tree = { env: 'local', path: '/w/proj/.stili/worktrees/c1' } as Space['path'];
    const spaces = [space('new', { createdAt: 5 }), space('old', { createdAt: 2 }), space('wt', { kind: 'worktree', path: tree })];
    const at = (c: StiliCard) => cardsFor(snapshot([c]), spaces)[0]?.spaceId;
    expect(at(card())).toBe('old');
    expect(at(card({ worktree: tree.path }))).toBe('wt');
  });

  it('matches nothing for another folder, a workspace that is not local, or a server that is off', () => {
    const there = { env: 'wsl', distro: 'u', path: '/w/proj' } as Space['path'];
    expect(cardsFor(snapshot([card()], '/w/other'), [space('a')])).toEqual([]);
    expect(cardsFor(snapshot([card()]), [space('w', { path: there, repoRoot: there })])).toEqual([]);
    expect(cardsFor({ ...snapshot([card()]), state: 'off' }, [space('a')])).toEqual([]);
  });
});

describe('withCards', () => {
  const tabRow: AgentRow = { sessionId: 'tab', spaceId: 'a', n: 1, agent: 'claude', agentId: 'claude-code', title: 'worker', since: 1, turnSince: 1, state: 'working', unread: false, rank: 20_000 };
  const statusById = { tab: { agentSessionId: 's1' } as AgentStatus };
  const infos = { tab: { state: 'running' } as SessionInfo };
  const add = (...cards: StiliCard[]) => withCards([tabRow], cards.map((c) => ({ card: c, spaceId: 'a' })), statusById, infos);

  it('puts a card on the row of its worker tab, not on a second row', () => {
    const rows = add(card({ sessionId: 's1' }));
    expect(rows.map((r) => [r.sessionId, r.card?.key])).toEqual([['tab', 'ARC-1']]);
    expect(tabRow.card).toBeUndefined();
  });

  it('adds a row for a card with no tab, and moves a waiting one first', () => {
    const rows = add(card({ id: 'x', status: 'escalated' }));
    expect(rows.map((r) => [r.sessionId, r.state])).toEqual([['stili:p1:x', 'needs-approval'], ['tab', 'working']]);
    expect(add(card({ sessionId: 's1', asks: 1 }))[0]?.state).toBe('needs-approval');
  });

  it('tells the rest of the card on hover', () => {
    const c = card({ steps: [{ id: '1', title: 'a', status: 'done' }, { id: '2', title: 'b', status: 'doing' }], agents: [{ id: 'g', title: 'Reviewer', state: 'working' }] });
    expect(cardDetails(c, 'running')).toBe('ARC-1 Fix the login page \u00b7 running \u00b7 1/2 \u00b7 Reviewer');
  });
});

describe('tabOfCard', () => {
  const status = (id: string): AgentStatus => ({ agentSessionId: id }) as AgentStatus;
  const info = (state: SessionInfo['state']): SessionInfo => ({ state }) as SessionInfo;

  it('finds the live tab of the card session', () => {
    const byId = { dead: status('s1'), other: status('s2'), live: status('s1') };
    const infos = { dead: info('exited'), other: info('running'), live: info('running') };
    expect(tabOfCard(card({ sessionId: 's1' }), byId, infos)).toBe('live');
  });

  it('finds none without a session, or when the tab failed or is gone', () => {
    expect(tabOfCard(card(), { a: {} as AgentStatus }, { a: info('running') })).toBeUndefined();
    expect(tabOfCard(card({ sessionId: 's1' }), { a: status('s1') }, { a: info('failed') })).toBeUndefined();
    expect(tabOfCard(card({ sessionId: 's1' }), { a: status('s1') }, {})).toBeUndefined();
  });
});

describe('card state and names', () => {
  it('puts waiting on the person first', () => {
    expect(cardFive(card({ asks: 1 }))).toBe('blocked');
    expect(cardFive(card({ status: 'escalated' }))).toBe('blocked');
    expect(cardFive(card())).toBe('working');
    expect(cardFive(card({ status: 'pr' }))).toBe('done');
    expect(cardFive(card({ status: 'done' }))).toBe('done');
    expect(cardFive(card({ status: 'queued' }))).toBe('idle');
    expect(cardFive(card({ status: 'stopped' }))).toBe('idle');
  });

  it('names a card and a step, cut to 60 characters', () => {
    expect(cardName(card())).toBe('ARC-1 Fix the login page');
    expect(cardName(card({ title: 'x'.repeat(100) }))).toHaveLength(60);
  });
});
