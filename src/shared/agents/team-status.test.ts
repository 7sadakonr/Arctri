import { describe, expect, it } from 'vitest';
import type { AgentStatus } from '../types/agent-status';
import { summarize, withTeam } from './team-status';

const own = (o: Partial<AgentStatus>): AgentStatus => ({
  sessionId: 's', agentId: 'claude-code', state: 'working', timestamp: 1, source: 'claude-hook', confidence: 'high', since: 1, turnSince: 1, unread: false, ...o
});
const asking = (name: string, askedAt: number) => ({ id: name, name, kind: '', state: 'needs-approval' as const, askedAt, tool: 'Bash' });

describe('summarize', () => {
  it('names the member that asked last, and says whether any is at work', () => {
    expect(summarize([asking('a', 1), asking('b', 2), { name: 'c', kind: '', state: 'working' }])).toEqual({
      busy: true, asking: { id: 'b', name: 'b', state: 'needs-approval', askedAt: 2, tool: 'Bash' }
    });
    expect(summarize([{ name: 'c', kind: '', state: 'idle' }, { name: 'd', kind: '' }])).toEqual({ busy: false });
  });
});

describe('withTeam', () => {
  const ask = summarize([asking('bug-core', 5)]);

  it('leaves a tab without team news exactly as it was', () => {
    const o = own({});
    expect(withTeam(o, undefined, o, false, 9)).toBe(o);
    expect(withTeam(o, { busy: false }, o, false, 9)).toBe(o);
  });

  it('asks for the person while a member does, then goes back to what the agent said', () => {
    const o = own({ state: 'working' });
    const a = withTeam(o, ask, o, false, 9);
    expect(a).toMatchObject({ state: 'needs-approval', unread: true, since: 9, member: { id: 'bug-core', name: 'bug-core' }, detail: { tool: 'Bash' } });
    const back = withTeam(o, { busy: true }, a, false, 12);
    expect(back).toMatchObject({ state: 'working', unread: false, since: 12, turnSince: 1 });
    expect(back.member).toBeUndefined();
  });

  it('an agent that ended its turn is still working while a member is, and finishes when the team does', () => {
    const before = own({ state: 'working' });
    const o = own({ state: 'finished', unread: true, since: 3 });
    const busy = withTeam(o, { busy: true }, before, false, 3);
    expect(busy).toMatchObject({ state: 'working', unread: false, turnSince: 1 });
    expect(withTeam(o, { busy: false }, busy, false, 20)).toMatchObject({ state: 'finished', unread: true, since: 20 });
  });

  it('keeps a read mark, and lets the agent\'s own request come first', () => {
    const o = own({ state: 'finished', since: 3 });
    const a = withTeam(o, { busy: false }, { ...own({ state: 'finished', since: 8 }), fromTeam: true }, false, 30);
    expect(a).toMatchObject({ unread: false, since: 8 });
    const mine = own({ state: 'needs-approval', unread: true });
    expect(withTeam(mine, ask, mine, false, 9)).toBe(mine);
    const gone = own({ state: 'exited' });
    expect(withTeam(gone, ask, gone, false, 9)).toBe(gone);
  });
});
