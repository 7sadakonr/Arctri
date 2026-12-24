import { describe, expect, it } from 'vitest';
import { isStiliWorktree } from '@shared/stili';
import { toSnapshot } from './snapshot';

const task = (over: Record<string, unknown> = {}) => ({ id: 't1', projectId: 'p1', key: 'ARC-1', title: 'A card', status: 'running', team: { members: [] }, ...over });
const state = (over: Record<string, unknown> = {}) => ({
  projects: [{ id: 'p1', name: 'proj', path: '/w/proj' }], tasks: [task()], running: {}, terminals: { sessions: [], questions: [] }, ...over
});
const read = (raw: unknown, exists: (p: string) => boolean = () => true) => toSnapshot(raw, exists);

describe('isStiliWorktree', () => {
  it('knows the folders of cards and steps, on either separator', () => {
    for (const p of ['/w/proj/.stili/worktrees/abc', '/w/proj/.stili/worktrees/abc-w2/', 'C:\\w\\proj\\.stili\\worktrees\\abc']) expect(isStiliWorktree(p)).toBe(true);
    for (const p of ['/w/proj', '/w/proj/.stili/worktrees', '/w/proj/.stili/worktrees/abc/src', '/w/proj/stili/worktrees/abc']) expect(isStiliWorktree(p)).toBe(false);
  });
});

describe('toSnapshot', () => {
  it('refuses an answer whose main shape is wrong', () => {
    for (const raw of [null, 'x', [], {}, { projects: [] }, state({ tasks: {} }), state({ running: [] }), state({ terminals: { sessions: 1 } })]) expect(read(raw)).toBeUndefined();
  });

  it('skips only the entries that are wrong', () => {
    const s = read(state({
      projects: [{ id: 'p1', name: 'proj', path: '/w/proj' }, { id: 2 }],
      tasks: [null, task({ status: 'nonsense' }), task({ id: 't2', reason: 42, steps: [{ id: 's1', title: 'one', status: 'doing' }, { id: 's2' }] })],
      terminals: { sessions: [null, { sessionId: 'x', worker: true, projectId: 'p1' }], questions: [1] }
    }));
    expect(s?.projects).toEqual([{ id: 'p1', name: 'proj', path: '/w/proj', workers: 1 }]);
    expect(s?.cards.map((c) => c.id)).toEqual(['t2']);
    expect(s?.cards[0]).not.toHaveProperty('reason');
    expect(s?.cards[0]?.steps).toEqual([{ id: 's1', title: 'one', status: 'doing' }]);
  });

  it('keeps only the fields it names', () => {
    const s = read(state({ secret: 'no', tasks: [task({ description: 'no', ws: { dir: '/w/proj', branch: 'b', base: 'no' } })] }));
    expect(JSON.stringify(s)).not.toContain('"no"');
    expect(s?.cards[0]).toEqual({ id: 't1', projectId: 'p1', key: 'ARC-1', title: 'A card', status: 'running', branch: 'b', steps: [], agents: [], asks: 0 });
  });

  it('marks a card typed in a terminal, and keeps when it began and what it does now', () => {
    const s = read(state({ tasks: [task({ adopted: true, startedAt: 1000 }), task({ id: 't2', adopted: false, startedAt: 'x' })], running: { t1: { now: 'Reading\nmore' } } }));
    expect(s?.cards[0]).toMatchObject({ terminal: true, startedAt: 1000, now: 'Reading' });
    expect(s?.cards[1]).not.toHaveProperty('terminal');
    expect(s?.cards[1]).not.toHaveProperty('startedAt');
  });

  it('cuts long text, keeps only https PR addresses and existing stili worktrees', () => {
    const s = read(
      state({
        tasks: [
          task({
            title: `${'t'.repeat(300)}\nmore`, reason: `${'r'.repeat(400)}\nmore`, prUrl: 'https://example.com/pr/1', ws: { dir: '/w/proj/.stili/worktrees/t1' },
            steps: [{ id: 's1', title: 'one', status: 'done', ws: { dir: '/w/proj/.stili/worktrees/t1-s1' } }, { id: 's2', title: 'two', status: 'todo', ws: { dir: '/etc' } }]
          }),
          task({ id: 't2', prUrl: 'javascript:alert(1)', ws: { dir: '/w/proj/.stili/worktrees/gone' } })
        ]
      }),
      (p) => !p.endsWith('gone')
    );
    const [a, b] = s!.cards;
    expect(a).toMatchObject({ title: 't'.repeat(200), reason: 'r'.repeat(300), prUrl: 'https://example.com/pr/1', worktree: '/w/proj/.stili/worktrees/t1' });
    expect(a?.steps.map((x) => x.worktree)).toEqual(['/w/proj/.stili/worktrees/t1-s1', undefined]);
    expect(b).not.toHaveProperty('prUrl');
    expect(b).not.toHaveProperty('worktree');
  });

  it('drops closed cards, orders by status keeping the order within one, and stops at 200', () => {
    const statuses = ['backlog', 'stopped', 'done', 'pr', 'queued', 'closed', 'escalated', 'running'];
    const s = read(state({ tasks: [...statuses.map((status) => task({ id: status, status })), task({ id: 'running-2' })] }));
    expect(s?.cards.map((c) => c.id)).toEqual(['running', 'running-2', 'escalated', 'queued', 'pr', 'done', 'stopped', 'backlog']);
    const many = read(state({ tasks: Array.from({ length: 250 }, (_, i) => task({ id: `t${i}`, status: i === 249 ? 'running' : 'backlog' })) }));
    expect(many?.cards).toHaveLength(200);
    expect(many?.cards[0]?.id).toBe('t249');
  });

  it('gathers agents and questions from the run and from the card\'s terminal', () => {
    const raw = state({
      tasks: [task({ session: 'sess', steps: [{ id: 's1', title: 'Write code', status: 'doing' }], team: { members: [{ id: 'm1', name: 'Reviewer' }] } })],
      running: { t1: { agents: { s1: 'busy', m1: 'waiting', other: 'paused', quiet: 'idle' }, questions: [{}, {}] } },
      terminals: {
        sessions: [
          {
            sessionId: 'sess', projectId: 'p1', worker: true,
            agents: [{ id: 'a1', type: 'main', title: '', status: 'doing', activity: `${'a'.repeat(200)}\nmore` }, { id: 'a2', type: 'sub', title: 'Search', status: 'done', parent: 'a1' }]
          },
          { sessionId: 'elsewhere', projectId: 'p1', worker: false, agents: [{ id: 'z', type: 'main', title: 'no', status: 'doing' }] }
        ],
        questions: [{ id: 'q1', sessionId: 'sess' }, { id: 'q2', sessionId: 'elsewhere' }]
      }
    });
    const card = read(raw)!.cards[0]!;
    expect(card.sessionId).toBe('sess');
    expect(card.asks).toBe(3);
    expect(card.agents).toEqual([
      { id: 's1', title: 'Write code', state: 'working' },
      { id: 'm1', title: 'Reviewer', state: 'waiting' },
      { id: 'other', title: 'other', state: 'paused' },
      { id: 'a1', title: 'main', state: 'working', activity: 'a'.repeat(120) },
      { id: 'a2', title: 'Search', state: 'done', parent: 'a1' }
    ]);
    expect(read(raw)!.projects[0]!.workers).toBe(1);
    // a card that is no longer running takes nothing from the terminal
    const done = read({ ...raw, tasks: [task({ session: 'sess', status: 'done' })], running: {} })!.cards[0]!;
    expect(done).toMatchObject({ agents: [], asks: 0 });
  });
});
