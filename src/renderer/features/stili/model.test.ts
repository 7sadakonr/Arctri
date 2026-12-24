import { describe, expect, it } from 'vitest';
import type { AgentStatus } from '@shared/types/agent-status';
import type { SessionInfo } from '@shared/types/session';
import type { Space } from '@shared/types/space';
import type { StiliCard, StiliSnapshot } from '@shared/types/stili';
import { cardFive, cardName, cardsFor, stepName, tabOfCard } from './model';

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
  it('matches a project to the oldest project workspace of the repository', () => {
    const spaces = [space('wt', { kind: 'worktree', createdAt: 0 }), space('new', { createdAt: 5 }), space('old', { createdAt: 2 })];
    expect(cardsFor(snapshot([card()]), spaces).rows.map((r) => r.spaceId)).toEqual(['old']);
  });

  it('falls back to the first workspace of the repository', () => {
    const spaces = [space('a', { kind: 'worktree' }), space('b', { kind: 'worktree' })];
    expect(cardsFor(snapshot([card()]), spaces).rows[0]?.spaceId).toBe('a');
  });

  it('matches nothing for another folder or a workspace that is not local', () => {
    const there = { env: 'wsl', distro: 'u', path: '/w/proj' } as Space['path'];
    const wsl = space('w', { path: there, repoRoot: there });
    expect(cardsFor(snapshot([card()], '/w/other'), [space('a')])).toEqual({ rows: [], backlog: 0, matched: false });
    expect(cardsFor(snapshot([card()]), [wsl]).matched).toBe(false);
  });

  it('counts backlog cards apart and leaves closed ones out', () => {
    const all = (['running', 'escalated', 'queued', 'pr', 'done', 'stopped', 'backlog', 'backlog', 'closed'] as const).map((status, i) => card({ id: `${i}`, status }));
    const r = cardsFor(snapshot(all), [space('a')]);
    expect(r.rows.map((x) => x.card.status)).toEqual(['running', 'escalated', 'queued', 'pr', 'done', 'stopped']);
    expect(r.backlog).toBe(2);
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
    expect(stepName(card(), { id: 's2', title: 'Test', status: 'todo' })).toBe('ARC-1 s2 Test');
    expect(cardName(card({ title: 'x'.repeat(100) }))).toHaveLength(60);
  });
});
