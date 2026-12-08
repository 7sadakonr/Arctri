import { describe, expect, it } from 'vitest';
import type { SessionInfo } from '@shared/types/session';
import { countRunning } from './running';

const info = (over: Partial<SessionInfo>) => ({ kind: 'shell', state: 'running', phase: 'editing', ...over }) as SessionInfo;

describe('countRunning', () => {
  it('counts agents at work and commands that are running, not idle prompts or agents waiting for you', () => {
    const infos = {
      a: info({ kind: 'agent' }), b: info({ kind: 'agent' }), c: info({}), d: info({ phase: 'executing' }),
      e: info({ runningAgent: { agentId: 'codex', startedAt: 0, command: 'codex' }, phase: 'executing' }),
      f: info({ phase: 'executing', state: 'exited' })
    };
    const status = { a: { state: 'working' as const }, b: { state: 'waiting' as const }, e: { state: 'starting' as const } };
    expect(countRunning(['a', 'b', 'c', 'd', 'e', 'f', 'gone'], infos, status)).toEqual({ agents: 2, commands: 1, total: 3 });
    expect(countRunning([], {}, {})).toEqual({ agents: 0, commands: 0, total: 0 });
  });
});
