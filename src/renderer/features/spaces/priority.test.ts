import { describe, expect, it } from 'vitest';
import type { AgentStatus } from '@shared/types/agent-status';
import type { SessionInfo } from '@shared/types/session';
import { bySpace, bySpaceTree, spaceFoldKey, formatElapsed, agentRows, fiveState, spaceFive, spaceState, urgency, type AgentRow } from './priority';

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


describe('formatElapsed', () => {
  it('counts minutes and seconds, and hours past the first', () => {
    expect(formatElapsed(0)).toBe('0:00');
    expect(formatElapsed(7_400)).toBe('0:07');
    expect(formatElapsed(92_000)).toBe('1:32');
    expect(formatElapsed(3_725_000)).toBe('1:02:05');
    expect(formatElapsed(-5)).toBe('0:00');
  });
});

describe('bySpace', () => {
  const row = (sessionId: string, spaceId: string | undefined): AgentRow => ({ sessionId, spaceId, n: 1, agent: 'claude', agentId: 'claude-code', title: 'claude', since: 0, turnSince: 0, state: 'working', unread: false, rank: 0 });
  it('puts the agents of a workspace together, keeps the order of the workspaces list, and the order of the rows inside one', () => {
    const out = bySpace([row('a1', 'B'), row('b1', 'A'), row('a2', 'B'), row('x', undefined)], ['A', 'B']);
    expect(out.map((g) => [g.spaceId, g.rows.map((r) => r.sessionId)])).toEqual([['A', ['b1']], ['B', ['a1', 'a2']], [undefined, ['x']]]);
  });
});

describe('bySpaceTree', () => {
  const row = (sessionId: string, spaceId: string | undefined): AgentRow => ({ sessionId, spaceId, n: 1, agent: 'claude', agentId: 'claude-code', title: 'claude', since: 0, turnSince: 0, state: 'working', unread: false, rank: 0 });
  const tree = [{ id: 'A', depth: 0 }, { id: 'A1', depth: 1 }, { id: 'B', depth: 0 }];
  it('puts a worktree under its workspace, with the totals of the workspace counting it', () => {
    const out = bySpaceTree([row('w', 'A1'), row('a', 'A'), row('b', 'B')], tree);
    expect(out.map((g) => [g.spaceId, g.depth, g.rows.length, g.allRows.length])).toEqual([['A', 0, 1, 2], ['A1', 1, 1, 1], ['B', 0, 1, 1]]);
    expect(out[1]!.ancestors).toEqual(['A']);
  });
  it('lists a workspace without agents when a worktree of it has one, and leaves out the ones with none', () => {
    const out = bySpaceTree([row('w', 'A1'), row('x', undefined)], tree);
    expect(out.map((g) => [g.spaceId, g.rows.length])).toEqual([['A', 0], ['A1', 1], [undefined, 1]]);
  });
});

describe('the session name of a row', () => {
  const info = (extra: Partial<SessionInfo>): SessionInfo => ({ id: 'a', title: 'zsh', titleSource: 'auto', profileId: 'zsh', kind: 'agent', agentId: 'claude-code', state: 'running', createdAt: 1, ...extra }) as SessionInfo;
  const title = (i: SessionInfo) => agentRows({ order: ['a'], infos: { a: i }, status: {}, spaceOf: () => 'S' })[0]!.title;
  it('is the name the person gave the tab, else the topic of the conversation, else the tab title, else the agent; never the tool in use', () => {
    expect(title(info({ title: 'Fix login', titleSource: 'user' }))).toBe('Fix login');
    expect(title(info({ agentTopic: 'Refactor the rail' }))).toBe('Refactor the rail');
    expect(title(info({ agentActivity: 'Running tests', agentTopic: 'Refactor the rail' }))).toBe('Refactor the rail');
    expect(title(info({ title: 'Price_list' }))).toBe('Price_list');
    expect(title(info({ title: '  ' }))).toBe('claude');
  });
});

describe('spaceFoldKey', () => {
  it('names the Space only, so a folded folder stays folded when its agent moves to another state group', () => {
    expect(spaceFoldKey('A')).toBe(spaceFoldKey('A'));
    expect(spaceFoldKey('A')).not.toBe(spaceFoldKey('B'));
    expect(spaceFoldKey('A')).not.toMatch(/working|idle|done|blocked/);
  });
});
