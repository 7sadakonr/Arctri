import { describe, expect, it } from 'vitest';
import type { AgentStatus } from '@shared/types/agent-status';
import type { SessionInfo } from '@shared/types/session';
import { agentFolders, formatElapsed, agentRows, fiveState, spaceFive, spaceState, urgency, type AgentRow } from './priority';

const info = (id: string, over: Partial<SessionInfo> = {}) => ({ id, kind: 'agent', agentId: 'claude-code', state: 'running', ...over }) as SessionInfo;
const st = (state: AgentStatus['state'], unread = false) => ({ state, unread }) as AgentStatus;

describe('agent priority', () => {
  it('ranks what needs the user first', () => {
    expect(urgency('needs-approval', false)).toBeLessThan(urgency('waiting', false));
    expect(urgency('waiting', false)).toBeLessThan(urgency('finished', true));
    expect(urgency('finished', true)).toBeLessThan(urgency('working', false));
    expect(urgency('working', false)).toBeLessThan(urgency('ready', false));
    expect(urgency('finished', false)).toBeGreaterThan(urgency('ready', false));
  });

  it('lists agents across Spaces by urgency, numbers tabs per Space, and skips plain shells and ended agents', () => {
    const infos = {
      a: info('a'), b: info('b', { kind: 'shell', agentId: undefined, runningAgent: { agentId: 'codex', startedAt: 0, command: 'codex' } }),
      c: info('c', { kind: 'shell', agentId: undefined }), d: info('d'), e: info('e', { state: 'exited' }),
      f: info('f', { kind: 'shell', agentId: undefined, runningAgent: { agentId: 'antigravity', startedAt: 0, command: 'agy --dangerously-skip-permissions' } })
    };
    const space: Record<string, string> = { a: 'S1', b: 'S1', c: 'S1', d: 'S2', e: 'S2', f: 'S2' };
    const rows = agentRows({
      order: ['a', 'b', 'c', 'd', 'e', 'f'], infos,
      status: { a: st('working'), b: st('waiting'), d: st('needs-approval'), e: st('ready'), f: st('ready') },
      spaceOf: (id) => space[id]
    });
    expect(rows.map((r) => r.sessionId)).toEqual(['d', 'b', 'a', 'f']);
    expect(rows.find((r) => r.sessionId === 'b')).toMatchObject({ n: 2, agent: 'codex', spaceId: 'S1' });
    expect(rows.find((r) => r.sessionId === 'd')).toMatchObject({ n: 1, spaceId: 'S2' });
    expect(rows.find((r) => r.sessionId === 'f')).toMatchObject({ n: 3, agent: 'antigravity', agentId: 'antigravity', spaceId: 'S2' });
    expect(spaceState(rows, 'S1')).toBe('waiting');
    expect(spaceState(rows, 'S3')).toBeUndefined();
  });

  it('maps every agent state to one of the five words', () => {
    expect(fiveState('working', false)).toBe('working');
    expect(fiveState('starting', false)).toBe('working');
    expect(fiveState('waiting', false)).toBe('blocked');
    expect(fiveState('needs-approval', false)).toBe('blocked');
    expect(fiveState('finished', true)).toBe('done');
    expect(fiveState('finished', false)).toBe('idle');
    expect(fiveState('ready', false)).toBe('idle');
    expect(fiveState('unknown', false)).toBe('unknown');
    expect(fiveState(undefined, false)).toBe('unknown');
  });

  it('a workspace shows its most urgent agent, and nothing when it has none', () => {
    const row = (spaceId: string, state: AgentRow['state'], unread = false) => ({ sessionId: spaceId + state, spaceId, n: 1, agent: 'claude', agentId: 'claude-code', since: 0, state, unread, rank: 0 }) as AgentRow;
    const rows = [row('A', 'working'), row('A', 'needs-approval'), row('B', 'ready'), row('B', 'working')];
    expect(spaceFive(rows, 'A')).toBe('blocked');
    expect(spaceFive(rows, 'B')).toBe('working');
    expect(spaceFive(rows, 'C')).toBeUndefined();
  });
});


describe('agents grouped by folder', () => {
  const row = (sessionId: string, spaceId: string | undefined, rank: number, state: AgentStatus['state'] = 'working'): AgentRow =>
    ({ sessionId, spaceId, n: 1, agent: 'claude', agentId: 'claude-code', since: 0, state, unread: false, rank });
  const spaces = [
    { id: 'p', repoRoot: { path: '/work/api' } }, { id: 'w', repoRoot: { path: '/work/api' } }, { id: 'q', repoRoot: { path: 'C:\\work\\web' } }
  ];

  it('puts a worktree in the group of its repository and orders groups by their most urgent agent', () => {
    const g = agentFolders([row('1', 'q', 1, 'needs-approval'), row('2', 'p', 2), row('3', 'w', 3, 'finished')], spaces);
    expect(g.map((x) => [x.label, x.rows.map((r) => r.sessionId), x.five])).toEqual([['web', ['1'], 'blocked'], ['api', ['2', '3'], 'working']]);
  });

  it('gives an agent without a workspace its own group', () => {
    const g = agentFolders([row('1', undefined, 1), row('2', 'p', 2)], spaces);
    expect(g.map((x) => x.label)).toEqual(['—', 'api']);
  });
});

describe('formatElapsed', () => {
  it('counts minutes and seconds, and hours past the first', () => {
    expect(formatElapsed(0)).toBe('0:00');
    expect(formatElapsed(7_400)).toBe('0:07');
    expect(formatElapsed(92_000)).toBe('1:32');
    expect(formatElapsed(3_725_000)).toBe('1:02:05');
    expect(formatElapsed(-5)).toBe('0:00');
  });
});
