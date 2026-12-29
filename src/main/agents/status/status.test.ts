import { existsSync, mkdtempSync, readdirSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it, vi } from 'vitest';
import type { AgentStatus, AgentStatusEvent } from '@shared/types/agent-status';
import { reduceStatus } from '@shared/agents/status-rules';
import { AgentStatusService } from '../status-service';
import { claudeSettings, isSafeHookPath, statusLaunch } from './launch';
import { parseCodexNotify, parseEnvelope, parseClaudeHook, sentAtMs } from './parse';
import { EventSpool } from './spool';

const b = { sessionId: 's1', now: 1000 };
const env = (agent: string, payload: unknown, nonce = 'n1') => JSON.stringify({ nonce, agent, payload });

describe('what the agent is doing now', () => {
  const hook = (payload: object) => parseEnvelope(env('claude', payload), 'n1', b);
  it('comes from the tool call being made, never from the prompt', () => {
    expect(hook({ hook_event_name: 'UserPromptSubmit', prompt: 'fix the login bug' })?.activity).toBeUndefined();
    expect(hook({ hook_event_name: 'PreToolUse', tool_name: 'Bash', tool_input: { command: 'rm -rf x', description: 'Show disk space' } })?.activity).toBe('Show disk space');
    expect(hook({ hook_event_name: 'PreToolUse', tool_name: 'Edit', tool_input: { file_path: '/a/b/foo.ts', old_string: 'secret' } })?.activity).toBe('Edit foo.ts');
    expect(hook({ hook_event_name: 'PostToolUse', tool_name: 'Bash', tool_input: { description: 'x' } })?.activity).toBeUndefined();
    expect(JSON.stringify(hook({ hook_event_name: 'PreToolUse', tool_name: 'Bash', tool_input: { command: 'secret' } }))).not.toContain('secret');
  });
  it('SessionStart names the model, as an id or as an object', () => {
    expect(hook({ hook_event_name: 'SessionStart', model: 'claude-opus-5-5' })?.model).toBe('claude-opus-5-5');
    expect(hook({ hook_event_name: 'SessionStart', model: { id: 'claude-opus-5-5', display_name: 'Opus 5.5' } })?.model).toBe('Opus 5.5');
    expect(hook({ hook_event_name: 'SessionStart', model: { nope: 1 } })?.model).toBeUndefined();
    expect(hook({ hook_event_name: 'SessionStart', model: 42 })?.state).toBe('ready'); // an odd model never costs the status
  });
  it('the transcript path of the payload is carried when plain, and dropped otherwise', () => {
    const at = (t: string) => parseEnvelope(env('claude', { hook_event_name: 'Stop', transcript_path: t }), 'n1', b)?.transcriptPath;
    expect(at('/home/me/.claude/projects/x/abc.jsonl')).toBe('/home/me/.claude/projects/x/abc.jsonl');
    expect(at('rel/abc.jsonl')).toBeUndefined();
    expect(at('/home/me/../etc/abc.jsonl')).toBeUndefined();
    expect(at('/home/me/abc.txt')).toBeUndefined();
  });
  it('a model picked with /model changes only the model of the status', () => {
    const changed = vi.fn();
    let file = '';
    const dir = mkdtempSync(join(tmpdir(), 'arctri-st-'));
    file = join(dir, 't.jsonl');
    writeFileSync(file, '');
    const svc = new AgentStatusService({ root: dir, windowFocused: () => true, transcriptFile: () => file, onChanged: changed });
    svc.apply({ sessionId: 's1', agentId: 'claude-code', state: 'ready', timestamp: 1, source: 'claude-hook', confidence: 'high', model: 'claude-opus-5-5', transcriptPath: '/x/t.jsonl' });
    writeFileSync(file, 'Set model to `Sonnet 5.5`\n');
    return vi.waitFor(() => {
      const last = changed.mock.calls.at(-1)![0] as AgentStatus;
      expect(last).toMatchObject({ state: 'ready', model: 'Sonnet 5.5', since: 1 });
      expect('transcriptPath' in last).toBe(false);
      svc.forget('s1');
    }, { timeout: 3000 });
  });
  it('goes to onActivity while the agent works, is dropped from the status, and ends with the work', () => {
    const onActivity = vi.fn();
    const svc = new AgentStatusService({ root: tmpdir(), windowFocused: () => true, onActivity, onChanged: () => undefined });
    const ev = (state: AgentStatusEvent['state'], timestamp: number, activity?: string): AgentStatusEvent => ({
      sessionId: 's1', agentId: 'claude-code', state, timestamp, source: 'claude-hook', confidence: 'high', ...(activity ? { activity } : {})
    });
    svc.apply(ev('working', 1, 'Show disk space'));
    expect(onActivity).toHaveBeenLastCalledWith('s1', 'Show disk space');
    svc.apply({ ...ev('working', 2), detail: { event: 'PostToolUse', tool: 'Bash' } }); // the tool call is over: back to the session's name
    expect(onActivity).toHaveBeenLastCalledWith('s1', null);
    svc.apply(ev('working', 3, 'Edit foo.ts'));
    expect(onActivity).toHaveBeenLastCalledWith('s1', 'Edit foo.ts');
    svc.apply(ev('finished', 4));
    expect(onActivity).toHaveBeenLastCalledWith('s1', null);
  });
});

describe('claude hook parsing', () => {
  it('maps verified events and carries only event names', () => {
    expect(parseClaudeHook({ hook_event_name: 'Stop', session_id: 'c1' }, b)).toMatchObject({ state: 'finished', confidence: 'high', agentSessionId: 'c1' });
    expect(parseClaudeHook({ hook_event_name: 'Notification', notification_type: 'permission_prompt' }, b)?.state).toBe('needs-approval');
    expect(parseClaudeHook({ hook_event_name: 'Notification', notification_type: 'idle_prompt' }, b)?.state).toBe('ready');
    expect(parseClaudeHook({ hook_event_name: 'PreToolUse', tool_name: 'Bash', tool_input: { command: 'secret' } }, b)).toMatchObject({ state: 'working', detail: { tool: 'Bash' } });
    expect(JSON.stringify(parseClaudeHook({ hook_event_name: 'UserPromptSubmit', prompt: 'my secret prompt' }, b))).not.toContain('secret');
  });
  it('a question to the user (AskUserQuestion) is waiting at once; a real permission request is an approval', () => {
    expect(parseClaudeHook({ hook_event_name: 'PreToolUse', tool_name: 'AskUserQuestion' }, b)).toMatchObject({ state: 'waiting', detail: { tool: 'AskUserQuestion' } });
    expect(parseClaudeHook({ hook_event_name: 'PermissionRequest', tool_name: 'AskUserQuestion' }, b)?.state).toBe('waiting');
    expect(parseClaudeHook({ hook_event_name: 'PermissionRequest', tool_name: 'Bash' }, b)?.state).toBe('needs-approval');
    expect(parseClaudeHook({ hook_event_name: 'PostToolUse', tool_name: 'AskUserQuestion' }, b)?.state).toBe('working');
    expect(parseClaudeHook({ hook_event_name: 'PostToolUseFailure', tool_name: 'AskUserQuestion' }, b)?.state).toBe('working');
    expect(parseClaudeHook({ hook_event_name: 'Elicitation' }, b)?.state).toBe('waiting');
  });
  it('SessionEnd is not a status: /clear and resume send it while the process lives on', () => {
    expect(parseClaudeHook({ hook_event_name: 'SessionEnd', reason: 'clear' }, b)).toBeNull();
    expect(parseClaudeHook({ hook_event_name: 'SessionStart', source: 'clear' }, b)?.state).toBe('ready');
    expect(parseClaudeHook({ hook_event_name: 'Notification', notification_type: 'elicitation_dialog' }, b)?.state).toBe('waiting');
  });
  it('does not guess at events it does not know', () => {
    expect(parseClaudeHook({ hook_event_name: 'Notification', notification_type: 'something_new' }, b)).toBeNull();
    expect(parseClaudeHook({ hook_event_name: 'FutureEvent' }, b)).toBeNull();
    expect(parseClaudeHook('nope', b)).toBeNull();
  });
});

describe('subagent hooks', () => {
  const hook = (payload: object) => parseEnvelope(env('claude', payload), 'n1', b);
  it('become roster events that carry the subagent and no state of the agent', () => {
    expect(hook({ hook_event_name: 'SubagentStart', session_id: 'L1', agent_id: 'a768ba97ea0634779', agent_type: 'Explore' })?.subagent).toEqual({ phase: 'start', id: 'a768ba97ea0634779', type: 'Explore' });
    expect(hook({ hook_event_name: 'SubagentStop', agent_id: 'a1', agent_type: '' })?.subagent).toEqual({ phase: 'stop', id: 'a1', type: '' });
    expect(hook({ hook_event_name: 'SubagentStart', agent_type: 'Explore' })).toBeNull();
    expect(hook({ hook_event_name: 'SubagentStart', agent_id: '../x', agent_type: 'Explore' })).toBeNull();
  });
  it('reach the roster without touching the state of the agent', () => {
    const subs: unknown[] = [];
    const svc = new AgentStatusService({ root: mkdtempSync(join(tmpdir(), 'arctri-sub-')), windowFocused: () => true, onChanged: () => {}, onSubagent: (id, s) => subs.push([id, s]) });
    svc.apply({ ...hook({ hook_event_name: 'PreToolUse', tool_name: 'Bash' })!, sessionId: 'a' });
    const before = svc.list().find((x) => x.sessionId === 'a');
    svc.apply({ ...hook({ hook_event_name: 'SubagentStart', agent_id: 'a1', agent_type: 'Explore' })!, sessionId: 'a' });
    expect(subs).toEqual([['a', { phase: 'start', id: 'a1', type: 'Explore' }]]);
    expect(svc.list().find((x) => x.sessionId === 'a')).toBe(before);
  });
  it('have their transcript read from beside the session transcript, and only for a plain id', () => {
    const svc = new AgentStatusService({ root: mkdtempSync(join(tmpdir(), 'arctri-sub-')), windowFocused: () => true, onChanged: () => {}, transcriptFile: (_id, p) => p });
    expect(svc.subagentTranscriptFile('a', 'a1')).toBeNull(); // the session has named no transcript yet
    svc.apply({ ...hook({ hook_event_name: 'PreToolUse', tool_name: 'Bash', transcript_path: '/h/.claude/projects/p/S1.jsonl' })!, sessionId: 'a' });
    expect(svc.subagentTranscriptFile('a', 'a1')).toBe('/h/.claude/projects/p/S1/subagents/agent-a1.jsonl');
    expect(svc.subagentTranscriptFile('a', '../../etc/passwd')).toBeNull();
    expect(svc.subagentTranscriptFile('a', '')).toBeNull();
  });
  it('are in the settings Arctri hands to Claude Code', () => {
    const hooks = (JSON.parse(claudeSettings('/x/hook.sh')) as { hooks: Record<string, unknown> }).hooks;
    expect(Object.keys(hooks)).toEqual(expect.arrayContaining(['SubagentStart', 'SubagentStop']));
  });
});

describe('what an agent says about itself', () => {
  const hook = (payload: object) => parseEnvelope(env('claude', payload), 'n1', b);
  const mk = () => new AgentStatusService({ root: mkdtempSync(join(tmpdir(), 'arctri-rep-')), windowFocused: () => true, onChanged: () => {} });

  it('keeps the id of its Claude Code session (the team rows and pasted images follow it)', () => {
    const svc = mk();
    svc.apply({ ...hook({ hook_event_name: 'PreToolUse', tool_name: 'Bash', session_id: 'S1' })!, sessionId: 'a' });
    expect(svc.list()[0]!.agentSessionId).toBe('S1');
    svc.report('a', 'claude-code', { state: 'working' }, 'mcp-report');
    expect(svc.list()[0]!.agentSessionId).toBe('S1');
  });

  it('is not undone by the PostToolUse of the call that made it, but is by the next real event', () => {
    const svc = mk();
    const t0 = Date.now();
    svc.apply({ ...hook({ hook_event_name: 'PreToolUse', tool_name: 'mcp__arctri__agent_report_status' })!, sessionId: 'a', timestamp: t0 });
    svc.report('a', 'claude-code', { state: 'blocked', message: 'need a decision' }, 'mcp-report');
    const at = svc.list()[0]!.timestamp;
    svc.apply({ ...hook({ hook_event_name: 'PostToolUse', tool_name: 'mcp__arctri__agent_report_status' })!, sessionId: 'a', timestamp: at + 20 });
    expect(svc.list()[0]!.state).toBe('needs-approval');
    svc.apply({ ...hook({ hook_event_name: 'PreToolUse', tool_name: 'Bash' })!, sessionId: 'a', timestamp: at + 4000 });
    expect(svc.list()[0]!.state).toBe('working');
  });

  it('does not keep the transcript of an agent that ended for the next one in the tab', () => {
    const svc = new AgentStatusService({ root: mkdtempSync(join(tmpdir(), 'arctri-rep-')), windowFocused: () => true, onChanged: () => {}, transcriptFile: (_i, p) => p });
    svc.apply({ ...hook({ hook_event_name: 'PreToolUse', tool_name: 'Bash', transcript_path: '/h/p/S1.jsonl' })!, sessionId: 'a' });
    expect(svc.subagentTranscriptFile('a', 'x1')).not.toBeNull();
    svc.clear('a');
    expect(svc.subagentTranscriptFile('a', 'x1')).toBeNull();
  });
});

describe('claude Stop with background tasks', () => {
  const stop = (background_tasks: unknown) => parseClaudeHook({ hook_event_name: 'Stop', background_tasks }, b)?.state;

  it('is still working while a subagent runs', () => {
    expect(stop([{ type: 'shell', status: 'running' }, { type: 'subagent', status: 'running', id: 'x' }])).toBe('working');
  });

  it('is finished when no subagent runs, whatever else does', () => {
    expect(stop(undefined)).toBe('finished');
    expect(stop([])).toBe('finished');
    expect(stop([{ type: 'shell', status: 'running' }])).toBe('finished');
    expect(stop([{ type: 'subagent', status: 'completed' }])).toBe('finished');
  });

  it('keeps the event when the list has an unexpected shape', () => {
    expect(stop('none')).toBe('finished');
    expect(stop([null])).toBe('finished');
    expect(stop([{ type: 1 }])).toBe('finished');
  });
});

describe('codex notify parsing', () => {
  it('only a finished turn is reported, never an approval', () => {
    expect(parseCodexNotify({ type: 'agent-turn-complete', 'thread-id': 't1' }, b)).toMatchObject({ state: 'finished', agentSessionId: 't1', source: 'codex-notify' });
    expect(parseCodexNotify({ type: 'approval-requested' }, b)).toBeNull();
  });
});

describe('envelope', () => {
  it('rejects a wrong secret, bad JSON and oversize input', () => {
    expect(parseEnvelope(env('claude', { hook_event_name: 'Stop' }), 'n1', b)?.state).toBe('finished');
    expect(parseEnvelope(env('claude', { hook_event_name: 'Stop' }, 'other'), 'n1', b)).toBeNull();
    expect(parseEnvelope('{not json', 'n1', b)).toBeNull();
    expect(parseEnvelope(' '.repeat(70_000), 'n1', b)).toBeNull();
  });
});

describe('launch', () => {
  it('adds flags only when enabled and the paths are plain', () => {
    expect(statusLaunch('claude-code', false, '/a/hook.sh', '/a/s.json').args).toEqual([]);
    const c = statusLaunch('claude-code', true, '/a/hook.sh', '/a/s.json');
    expect(c.args).toEqual(['--settings', '/a/s.json']);
    expect(JSON.parse(c.settingsFile!.contents).hooks.Stop[0].hooks[0].command).toBe("sh '/a/hook.sh' claude");
    expect(statusLaunch('codex', true, '/a/hook.sh', '/a/s.json').args).toEqual(['-c', 'notify=["sh","/a/hook.sh","codex"]']);
    expect(statusLaunch('codex', true, "/a/';rm -rf x;'", '/a/s.json').args).toEqual([]);
    expect(isSafeHookPath('/mnt/d/Desktop/Arctri/resources')).toBe(true);
    expect(Object.keys(JSON.parse(claudeSettings('/x')).hooks)).toContain('Notification');
  });
});

describe('spool and service', () => {
  it('reads finished event files once, drops forged ones, and the service keeps unknown without signals', () => {
    const root = mkdtempSync(join(tmpdir(), 'arctri-spool-'));
    const seen: AgentStatus[] = [];
    const svc = new AgentStatusService({ root, windowFocused: () => false, onChanged: (s) => s && seen.push(s) });
    const dir = svc.watch('s1', 'n1');
    svc.begin('s1', 'claude-code');
    expect(seen.at(-1)).toMatchObject({ state: 'starting', source: 'pty' });
    writeFileSync(join(dir, '1.json.tmp'), 'half-written'); // not finished: ignored
    writeFileSync(join(dir, '2.json'), env('claude', { hook_event_name: 'Notification', notification_type: 'permission_prompt' }, 'forged'));
    writeFileSync(join(dir, '3.json'), env('claude', { hook_event_name: 'Notification', notification_type: 'permission_prompt' }));
    svc['spools'].get('s1')!.drain();
    expect(seen.at(-1)).toMatchObject({ state: 'needs-approval', unread: true });
    expect(svc.dropped()).toBe(1);
    // a genuine event that is not a status (SessionEnd) is read and removed, but is not counted as dropped
    writeFileSync(join(dir, '4.json'), env('claude', { hook_event_name: 'SessionEnd' }));
    svc['spools'].get('s1')!.drain();
    expect(svc.dropped()).toBe(1);
    expect(readdirSync(dir)).toEqual(['1.json.tmp']);
    svc.userInput('s1', 'interrupt');
    expect(seen.at(-1)?.state).toBe('unknown');
    svc.forget('s1');
  });

  it('plain terminal output never becomes a permission request', () => {
    const root = mkdtempSync(join(tmpdir(), 'arctri-spool-'));
    const seen: AgentStatus[] = [];
    const svc = new AgentStatusService({ root, windowFocused: () => true, onChanged: (s) => s && seen.push(s) });
    svc.terminalSignal('s2', 'codex');
    expect(seen.at(-1)).toMatchObject({ state: 'unknown', confidence: 'low', source: 'terminal-signal', unread: true });
    new EventSpool(join(root, 'x'), 's2', 'n', () => undefined).drain();
  });
});

describe('delay measuring and grace', () => {
  it('reads when the hook wrote the event, in nanoseconds or seconds', () => {
    expect(sentAtMs('{"nonce":"n","ts":1791927986345001126,"agent":"claude"}')).toBeCloseTo(1791927986345.001, 0);
    expect(sentAtMs('{"nonce":"n","ts":1791927986,"agent":"claude"}')).toBe(1791927986000);
    expect(sentAtMs('{"nonce":"n"}')).toBeUndefined();
  });

  it('the spool reports how long an event waited', () => {
    const root = mkdtempSync(join(tmpdir(), 'arctri-spool-'));
    const got: Array<number | undefined> = [];
    const sp = new EventSpool(root, 's9', 'n1', (_e, m) => got.push(m.latencyMs), () => 4_000_000_000_500);
    // written at 4_000_000_000_000 ms (as nanoseconds), read 500 ms later
    writeFileSync(join(root, 'a.json'), '{"nonce":"n1","ts":4000000000000000000,"agent":"claude","payload":{"hook_event_name":"Stop"}}');
    sp.drain();
    expect(got).toEqual([500]);
  });

  it('clearSoon waits, and cancelClear keeps the status of an agent that was only briefly out of sight', () => {
    vi.useFakeTimers();
    try {
      const root = mkdtempSync(join(tmpdir(), 'arctri-spool-'));
      const seen: Array<AgentStatus | null> = [];
      const svc = new AgentStatusService({ root, windowFocused: () => true, onChanged: (s) => seen.push(s) });
      svc.begin('s3', 'claude-code');
      svc.clearSoon('s3', 1500);
      vi.advanceTimersByTime(1000);
      svc.cancelClear('s3');
      vi.advanceTimersByTime(5000);
      expect(svc.has('s3')).toBe(true);
      svc.clearSoon('s3', 1500);
      vi.advanceTimersByTime(1600);
      expect(svc.has('s3')).toBe(false);
      expect(seen.at(-1)).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('service: starting, stale and simultaneous sessions', () => {
  const make = (extra: Partial<ConstructorParameters<typeof AgentStatusService>[0]> = {}) => {
    const root = mkdtempSync(join(tmpdir(), 'arctri-svc-'));
    const seen: Array<{ id: string; s: AgentStatus | null }> = [];
    const svc = new AgentStatusService({ root, windowFocused: () => true, onChanged: (s, id) => seen.push({ id, s }), ...extra });
    return { svc, seen };
  };
  const ev = (o: Partial<AgentStatus>): AgentStatus => ({
    sessionId: 's1', agentId: 'claude-code', state: 'working', timestamp: Date.now() + 60_000, source: 'claude-hook', confidence: 'high', since: 1, unread: false, ...o
  });

  it('starts as starting with hooks, becomes unknown when no event ever comes, and unknown at once without hooks', () => {
    vi.useFakeTimers();
    try {
      const { svc } = make({ noEventsMs: 1000 });
      svc.begin('a', 'claude-code');
      expect(svc.list().find((s) => s.sessionId === 'a')?.state).toBe('starting');
      vi.advanceTimersByTime(1100);
      expect(svc.list().find((s) => s.sessionId === 'a')?.state).toBe('unknown');
      svc.begin('b', 'codex', 'no-hooks-windows');
      expect(svc.list().find((s) => s.sessionId === 'b')?.reason).toBe('no-hooks-windows');
      expect(svc.list().find((s) => s.sessionId === 'b')?.state).toBe('unknown');
    } finally {
      vi.useRealTimers();
    }
  });

  it('a real event cancels the wait: a late timer never overrides what the agent said', () => {
    vi.useFakeTimers();
    try {
      const { svc } = make({ noEventsMs: 1000 });
      svc.begin('a', 'claude-code');
      svc.apply(ev({ sessionId: 'a', state: 'ready' }));
      vi.advanceTimersByTime(5000);
      expect(svc.list().find((s) => s.sessionId === 'a')?.state).toBe('ready');
    } finally {
      vi.useRealTimers();
    }
  });

  it('full agent turn: ready, working, approval, working, finished, and a new turn', () => {
    const { svc } = make();
    svc.begin('a', 'claude-code');
    const states: string[] = [];
    let t = Date.now() + 60_000;
    for (const state of ['ready', 'working', 'needs-approval', 'working', 'finished', 'working'] as const) {
      svc.apply(ev({ sessionId: 'a', state, timestamp: (t += 10) }), { sentAt: t });
      states.push(svc.list().find((s) => s.sessionId === 'a')!.state);
    }
    expect(states).toEqual(['ready', 'working', 'needs-approval', 'working', 'finished', 'working']);
  });

  it('drops an event written before one that was already seen, and keeps sessions apart', () => {
    const { svc } = make();
    const now = Date.now() + 60_000;
    svc.apply(ev({ sessionId: 'a', state: 'finished', timestamp: now }), { sentAt: 500 });
    svc.apply(ev({ sessionId: 'a', state: 'working', timestamp: now + 1 }), { sentAt: 400 }); // late arrival of an older event
    svc.apply(ev({ sessionId: 'b', agentId: 'codex', state: 'working', timestamp: now + 2 }), { sentAt: 100 }); // another tab has its own clock of events
    const by = (id: string) => svc.list().find((s) => s.sessionId === id)?.state;
    expect(by('a')).toBe('finished');
    expect(by('b')).toBe('working');
  });

  it('closing a tab while events still arrive leaves nothing behind', () => {
    const { svc, seen } = make({ acceptsEvents: () => true });
    const dir = svc.watch('c', 'n1');
    writeFileSync(join(dir, '1.json'), env('claude', { hook_event_name: 'Stop' }, 'n1'));
    svc.forget('c');
    expect(existsSync(dir)).toBe(false); // the hook script finds no directory and exits quietly
    expect(svc.list().find((s) => s.sessionId === 'c')).toBeUndefined();
    expect(seen.at(-1)?.s ?? null).toBeNull();
  });
});

describe('the late permission notification of a question', () => {
  it('does not turn a question into an approval', () => {
    const root = mkdtempSync(join(tmpdir(), 'arctri-q-'));
    const svc = new AgentStatusService({ root, windowFocused: () => true, onChanged: () => undefined });
    const now = Date.now() + 60_000;
    const base = { sessionId: 'q', agentId: 'claude-code' as const, source: 'claude-hook' as const, confidence: 'high' as const };
    svc.apply({ ...base, state: 'waiting', timestamp: now, detail: { event: 'PreToolUse', tool: 'AskUserQuestion' } });
    svc.apply({ ...base, state: 'needs-approval', timestamp: now + 6000, detail: { event: 'Notification', notificationType: 'permission_prompt' } });
    expect(svc.list().find((s) => s.sessionId === 'q')?.state).toBe('waiting');
    // but a real permission request for another tool is still an approval
    svc.apply({ ...base, state: 'working', timestamp: now + 7000, detail: { event: 'PreToolUse', tool: 'Bash' } });
    svc.apply({ ...base, state: 'needs-approval', timestamp: now + 8000, detail: { event: 'Notification', notificationType: 'permission_prompt' } });
    expect(svc.list().find((s) => s.sessionId === 'q')?.state).toBe('needs-approval');
  });
});

describe('state machine through the service', () => {
  const make = () => {
    const root = mkdtempSync(join(tmpdir(), 'arctri-sm-'));
    const seen: Array<AgentStatus | null> = [];
    const svc = new AgentStatusService({ root, windowFocused: () => true, onChanged: (s) => seen.push(s) });
    return { svc, seen };
  };
  let t = Date.now() + 60_000;
  const hook = (o: Partial<AgentStatus>): AgentStatus => ({
    sessionId: 'a', agentId: 'claude-code', state: 'working', timestamp: (t += 10), source: 'claude-hook', confidence: 'high', since: 1, unread: false, ...o
  });
  const state = (svc: AgentStatusService, id = 'a') => svc.list().find((s) => s.sessionId === id)?.state;

  it('typing, arrows and Enter while an approval is pending change nothing; Esc / Ctrl+C make it unknown with a reason', () => {
    const { svc } = make();
    svc.apply(hook({ state: 'needs-approval' }));
    svc.userInput('a', 'submit');
    expect(state(svc)).toBe('needs-approval');
    svc.userInput('a', 'interrupt');
    expect(state(svc)).toBe('unknown');
    expect(svc.list()[0]?.reason).toBe('interrupted');
    svc.apply(hook({ state: 'working' }));
    expect(state(svc)).toBe('working'); // the next trustworthy event sets it again
  });

  it('an approval is resolved by the next hook event, not by the user typing', () => {
    const { svc } = make();
    svc.apply(hook({ state: 'needs-approval' }));
    svc.apply(hook({ state: 'working', detail: { event: 'PostToolUse', tool: 'Bash' } }));
    expect(state(svc)).toBe('working');
  });

  it('Codex: a finished turn goes unconfirmed on Enter, and the next turn-complete sets finished again', () => {
    const { svc } = make();
    svc.apply(hook({ agentId: 'codex', source: 'codex-notify', state: 'finished' }));
    svc.userInput('a', 'submit');
    expect(state(svc)).toBe('unknown');
    expect(svc.list()[0]?.reason).toBe('turn-unconfirmed');
    svc.apply(hook({ agentId: 'codex', source: 'codex-notify', state: 'finished' }));
    expect(state(svc)).toBe('finished');
  });

  it('Claude: Enter after a finished turn does not touch the status (a hook follows)', () => {
    const { svc } = make();
    svc.apply(hook({ state: 'finished' }));
    svc.userInput('a', 'submit');
    expect(state(svc)).toBe('finished');
  });

  it('an abnormal exit is unread news in a background tab; a clean exit is not', () => {
    const { svc } = make();
    svc.exited('a', 'claude-code', 1);
    expect(svc.list()[0]?.unread).toBe(true);
    svc.exited('b', 'claude-code', 0);
    expect(svc.list().find((s) => s.sessionId === 'b')?.unread).toBe(false);
  });

  it('/clear (a new SessionStart) returns a finished agent to ready; exited stays final', () => {
    const { svc } = make();
    svc.apply(hook({ state: 'finished' }));
    svc.apply(hook({ state: 'ready', detail: { event: 'SessionStart' } }));
    expect(state(svc)).toBe('ready');
    svc.apply(hook({ state: 'exited', source: 'pty' }));
    svc.apply(hook({ state: 'working' }));
    expect(state(svc)).toBe('exited');
  });

  it('a terminal signal never overrides a known state and never invents approval', () => {
    const { svc } = make();
    svc.apply(hook({ state: 'working' }));
    svc.terminalSignal('a', 'claude-code');
    expect(state(svc)).toBe('working');
  });

  it('an agent report (OSC 7501 or the MCP tool) sets the state and a message, and a later hook event drops the message', () => {
    const { svc } = make();
    svc.report('a', 'claude-code', { state: 'working', message: 'running tests' }, 'osc-7501');
    expect(state(svc)).toBe('working');
    expect(svc.list().find((x) => x.sessionId === 'a')?.message).toBe('running tests');
    svc.report('a', 'claude-code', { state: 'blocked', message: 'need a decision' }, 'mcp-report');
    expect(state(svc)).toBe('needs-approval'); // a nonce-checked report may claim a blocked state
    svc.report('a', 'claude-code', { state: 'done' }, 'osc-7501');
    expect(state(svc)).toBe('finished');
    expect(svc.list().find((x) => x.sessionId === 'a')?.message).toBeUndefined();
  });

  it('events left by an ended agent are discarded, not applied to the next agent in the same tab', () => {
    const { svc } = make();
    const dir = svc.watch('a', 'n1');
    svc.apply(hook({ state: 'working' }));
    writeFileSync(join(dir, '1.json'), env('claude', { hook_event_name: 'Stop' }, 'n1'));
    svc.clear('a');
    expect(readdirSync(dir)).toEqual([]);
    expect(svc.has('a')).toBe(false);
    svc.forget('a');
  });

  it('shell tabs remember why they cannot report', () => {
    const { svc } = make();
    svc.noHooks('s', 'no-hooks-windows');
    expect(svc.noHooksReason('s')).toBe('no-hooks-windows');
    svc.expectHooks('s');
    expect(svc.noHooksReason('s')).toBeUndefined();
  });
});

describe('spool bursts and cleanup', () => {
  const mk = () => {
    const root = mkdtempSync(join(tmpdir(), 'arctri-burst-'));
    const got: string[] = [];
    const svc = new AgentStatusService({ root, windowFocused: () => true, onChanged: () => undefined, acceptsEvents: () => true });
    return { root, got, svc };
  };

  it('a burst is read in bounded passes, in order, and nothing is lost', async () => {
    const { svc } = mk();
    const dir = svc.watch('b', 'n1');
    for (let i = 0; i < 80; i++) writeFileSync(join(dir, `${String(i).padStart(4, '0')}.json`), env('claude', { hook_event_name: 'PostToolUse', tool_name: 'Bash' }, 'n1'));
    const spool = svc['spools'].get('b')!;
    spool.drain();
    expect(readdirSync(dir).filter((n) => n.endsWith('.json')).length).toBe(80 - 25); // one pass reads a bounded number
    for (let i = 0; i < 100 && readdirSync(dir).some((n) => n.endsWith('.json')); i++) await new Promise((r) => setTimeout(r, 20));
    expect(readdirSync(dir).filter((n) => n.endsWith('.json')).length).toBe(0);
    svc.forget('b');
  });

  it('watching the same tab twice leaves one spool, and forget removes the folder and the settings file', () => {
    const { svc } = mk();
    const first = svc.watch('w', 'n1');
    const old = svc['spools'].get('w')!;
    const stop = vi.spyOn(old, 'stop');
    svc.watch('w', 'n2');
    expect(stop).toHaveBeenCalledOnce();
    expect(svc['spools'].size).toBe(1);
    svc.forget('w');
    expect(existsSync(first)).toBe(false);
    expect(svc['spools'].size).toBe(0);
  });

  it('rejects a wrong secret and a traversal-looking name', () => {
    const { svc } = mk();
    const dir = svc.watch('x', 'right');
    writeFileSync(join(dir, '1.json'), env('claude', { hook_event_name: 'Stop' }, 'wrong'));
    writeFileSync(join(dir, '2.txt'), env('claude', { hook_event_name: 'Stop' }, 'right'));
    svc['spools'].get('x')!.drain();
    expect(svc.list().find((s) => s.sessionId === 'x')).toBeUndefined();
    expect(svc.dropped()).toBe(1);
    svc.forget('x');
  });
});

describe('the model in use', () => {
  const withModel = (model: unknown, agent: 'claude' | 'codex' = 'claude', payload: unknown = { hook_event_name: 'Stop' }) =>
    JSON.stringify({ nonce: 'n', agent, model, payload });
  const base = { sessionId: 's', now: 1 };

  it('is taken from the envelope when it is a plain name, and ignored otherwise', () => {
    expect(parseEnvelope(withModel('claude-opus-5-5'), 'n', base)?.model).toBe('claude-opus-5-5');
    expect(parseEnvelope(withModel('gpt-6-sol', 'codex', { type: 'agent-turn-complete' }), 'n', base)?.model).toBe('gpt-6-sol');
    for (const bad of ['', 'a  b', ' a', 'x'.repeat(81), '<script>', 'a;b']) expect(parseEnvelope(withModel(bad), 'n', base)?.model).toBeUndefined();
    expect(parseEnvelope(JSON.stringify({ nonce: 'n', agent: 'claude', payload: { hook_event_name: 'Stop' } }), 'n', base)?.model).toBeUndefined();
  });

  it('stays known across later events, and a new model replaces it', () => {
    const mk = (o: Partial<AgentStatusEvent>, t: number): AgentStatusEvent => ({
      sessionId: 's', agentId: 'claude-code', state: 'working', timestamp: t, source: 'claude-hook', confidence: 'high', ...o
    });
    let s = reduceStatus(undefined, mk({ state: 'ready', model: 'claude-sonnet-5-5' }, 1), true);
    s = reduceStatus(s, mk({ state: 'working' }, 2), true);
    expect(s.model).toBe('claude-sonnet-5-5');
    s = reduceStatus(s, mk({ state: 'finished', model: 'claude-opus-5-5' }, 3), true);
    expect(s.model).toBe('claude-opus-5-5');
    s = reduceStatus(s, mk({ state: 'finished', model: 'claude-haiku-5-5' }, 4), true); // same state, new model: still an update
    expect(s.model).toBe('claude-haiku-5-5');
  });
});

describe('Antigravity hook parsing', () => {
  const base = { sessionId: 's', now: 10 };
  const wrap = (payload: object, model = '') => JSON.stringify({ nonce: 'n', agent: 'antigravity', model, payload });

  it('maps lifecycle events, model and activity accurately', () => {
    expect(parseEnvelope(wrap({ hookEventName: 'SessionStart', conversationId: 'c1', modelName: 'gemini-4-neon-high' }), 'n', base)).toMatchObject({
      agentId: 'antigravity', state: 'ready', source: 'antigravity-hook', agentSessionId: 'c1', model: 'gemini-4-neon-high'
    });
    expect(parseEnvelope(wrap({ hookEventName: 'PreInvocation', modelName: 'auto' }, 'gemini-4-neon-high'), 'n', base)).toMatchObject({
      state: 'working', model: 'gemini-4-neon-high'
    });
    expect(parseEnvelope(wrap({ hookEventName: 'PreToolUse', toolCall: { name: 'run_command', args: { CommandLine: 'rm -rf /', toolSummary: 'Run tests' } } }), 'n', base)).toMatchObject({
      state: 'working', detail: { event: 'PreToolUse', tool: 'run_command' }, activity: 'Run tests'
    });
    expect(parseEnvelope(wrap({ hookEventName: 'PreToolUse', toolCall: { name: 'ask_question', args: {} } }), 'n', base)).toMatchObject({
      state: 'waiting', detail: { event: 'PreToolUse', tool: 'ask_question' }
    });
    expect(parseEnvelope(wrap({ hookEventName: 'PostToolUse', toolCall: { name: 'edit_file' } }), 'n', base)).toMatchObject({
      state: 'working', detail: { event: 'PostToolUse', tool: 'edit_file' }
    });
    expect(parseEnvelope(wrap({ hookEventName: 'Stop', terminationReason: 'NO_TOOL_CALL' }), 'n', base)).toMatchObject({ state: 'finished' });
    expect(parseEnvelope(wrap({ hookEventName: 'Stop', terminationReason: 'USER_CANCELED' }), 'n', base)).toMatchObject({ state: 'ready' });
  });
});

describe('Antigravity title callback (automatic status, model, topic)', () => {
  const base = { sessionId: 's', now: 100 };
  const wrap = (payload: object) => JSON.stringify({ nonce: 'n', agent: 'antigravity-title', model: '', payload });

  it('parses all agent states, approval flag, parenthesized models, and Thai conversation titles', () => {
    expect(parseEnvelope(wrap({ agent_state: 'authenticating', model: null }), 'n', base)).toMatchObject({
      agentId: 'antigravity', state: 'starting', source: 'antigravity-title', topic: null
    });
    expect(parseEnvelope(wrap({
      agent_state: 'idle',
      conversation_id: 'conv-1',
      conversation_title: 'แก้บั๊กระบบวางรูป',
      model: { id: 'Gemini 4 Neon (High)', display_name: 'Gemini 4 Neon (High)', effort: 'high' },
      transcript_path: '/Users/me/.gemini/antigravity-cli/brain/conv-1/transcript.jsonl'
    }), 'n', base)).toMatchObject({
      state: 'ready',
      agentSessionId: 'conv-1',
      model: 'Gemini 4 Neon (High)',
      topic: 'แก้บั๊กระบบวางรูป',
      transcriptPath: '/Users/me/.gemini/antigravity-cli/brain/conv-1/transcript.jsonl'
    });
    expect(parseEnvelope(wrap({ agent_state: 'working', conversation_id: 'conv-1' }), 'n', base)?.state).toBe('working');
    expect(parseEnvelope(wrap({ agent_state: 'tool_use', conversation_id: 'conv-1' }), 'n', base)?.state).toBe('working');
    expect(parseEnvelope(wrap({ agent_state: 'tool_use', tool_confirmation_pending: true, conversation_id: 'conv-1' }), 'n', base)).toMatchObject({
      state: 'needs-approval', detail: { event: 'title:approval' }
    });
    expect(parseEnvelope(wrap({ agent_state: 'reviewing', conversation_id: 'conv-1' }), 'n', base)?.state).toBe('waiting');
    expect(parseEnvelope(wrap({ agent_state: 'error', conversation_id: 'conv-1' }), 'n', base)?.state).toBe('finished');
  });

  it('transitions idle cleanly: startup->ready, working->finished, finished+idle->finished, interrupt+idle->ready, /clear->ready', () => {
    const root = mkdtempSync(join(tmpdir(), 'arctri-agy-title-'));
    const topics: Array<string | null> = [];
    const svc = new AgentStatusService({
      root,
      windowFocused: () => false,
      onTopic: (_id, t) => topics.push(t),
      onChanged: () => undefined
    });
    let t = Date.now() + 60_000;
    const send = (payload: object) => {
      const ev = parseEnvelope(wrap(payload), 'n', { sessionId: 'a', now: (t += 10) });
      expect(ev).not.toBeNull();
      svc.apply(ev!);
    };
    const cur = () => svc.list().find((x) => x.sessionId === 'a');

    svc.begin('a', 'antigravity');
    send({ agent_state: 'authenticating' });
    expect(cur()?.state).toBe('starting');

    send({ agent_state: 'idle', model: { display_name: 'Gemini 4 Neon (High)' } });
    expect(cur()).toMatchObject({ state: 'ready', model: 'Gemini 4 Neon (High)', unread: false });

    send({ agent_state: 'working', conversation_id: 'c1', conversation_title: 'Fix image paste' });
    expect(cur()?.state).toBe('working');
    expect(topics.at(-1)).toBe('Fix image paste');

    send({ agent_state: 'tool_use', tool_confirmation_pending: true, conversation_id: 'c1' });
    expect(cur()).toMatchObject({ state: 'needs-approval', unread: true });

    send({ agent_state: 'working', conversation_id: 'c1' });
    send({ agent_state: 'idle', conversation_id: 'c1', conversation_title: 'Fix image paste' });
    const finishedSince = cur()!.since;
    expect(cur()).toMatchObject({ state: 'finished', unread: true });

    // Follow-up idle tick (e.g. model switched while idle) stays finished and keeps `since`
    send({ agent_state: 'idle', conversation_id: 'c1', model: { display_name: 'Gemini 4 Argon (Medium)' } });
    expect(cur()).toMatchObject({ state: 'finished', model: 'Gemini 4 Argon (Medium)', since: finishedSince });

    // /clear drops conversation_id -> resets to ready and clears topic
    send({ agent_state: 'idle', conversation_id: '' });
    expect(cur()?.state).toBe('ready');
    expect(topics.at(-1)).toBeNull();

    // Esc/Ctrl+C interrupt during work -> unknown -> idle becomes ready (not finished)
    send({ agent_state: 'working', conversation_id: 'c2' });
    svc.userInput('a', 'interrupt');
    expect(cur()?.state).toBe('unknown');
    send({ agent_state: 'idle', conversation_id: 'c2' });
    expect(cur()?.state).toBe('ready');

    svc.forget('a');
  });

  it('builds a single --settings file combining title callback and optional altScreenMode', () => {
    const withBuf = statusLaunch('antigravity', true, '/a/hook.sh', '/a/agy.json', { keepMainScreen: true });
    expect(withBuf.args).toEqual(['--settings', '/a/agy.json']);
    expect(JSON.parse(withBuf.settingsFile!.contents)).toEqual({
      title: { type: 'command', command: "sh '/a/hook.sh' antigravity-title" },
      altScreenMode: 'never'
    });
    const plain = statusLaunch('antigravity', true, '/a/hook.sh', '/a/agy.json', { keepMainScreen: false });
    expect(JSON.parse(plain.settingsFile!.contents)).toEqual({
      title: { type: 'command', command: "sh '/a/hook.sh' antigravity-title" }
    });
  });
});

describe('a team in the status of a tab', () => {
  const hook = (payload: object) => ({ ...parseEnvelope(env('claude', payload), 'n1', b)!, sessionId: 'a' });
  const make = () => {
    const seen: string[] = [];
    const svc = new AgentStatusService({
      root: mkdtempSync(join(tmpdir(), 'arctri-team-')), windowFocused: () => false, settleMs: 0,
      onChanged: (s) => s && seen.push(`${s.state}${s.member ? `:${s.member.name}` : ''}`)
    });
    return { svc, seen, state: () => svc.list()[0]!.state };
  };

  it('what happens inside a member is the member\'s news only', () => {
    const e = parseEnvelope(env('claude', { hook_event_name: 'PermissionRequest', agent_id: 'agamma-96f9', agent_type: 'gamma', tool_name: 'Bash', transcript_path: '/h/x.jsonl' }), 'n1', b)!;
    expect(e.subagent).toEqual({ phase: 'needs-approval', id: 'agamma-96f9', type: 'gamma', tool: 'Bash' });
    expect(e.transcriptPath).toBeUndefined();
    expect(parseEnvelope(env('claude', { hook_event_name: 'TeammateIdle', agent_id: 'agamma-96f9', agent_type: 'gamma', teammate_name: 'gamma' }), 'n1', b)!.subagent?.phase).toBe('idle');
  });

  it('task changes are read from the task events and from TaskUpdate', () => {
    expect(hook({ hook_event_name: 'TaskCreated', task_id: '1', task_subject: 'read\na' }).task).toEqual({ op: 'created', id: '1', subject: 'read a' });
    // TaskCompleted is only the attempt (a check may send it back): a task is done when the TaskUpdate went through
    expect(parseEnvelope(env('claude', { hook_event_name: 'TaskCompleted', agent_id: 'aa-1', task_id: '1', teammate_name: 'alpha' }), 'n1', b)?.task).toBeUndefined();
    expect(parseEnvelope(env('claude', { hook_event_name: 'PostToolUse', tool_name: 'TaskUpdate', tool_input: { taskId: '1', status: 'completed' }, tool_response: { success: false } }), 'n1', b)?.task).toBeUndefined();
    expect(hook({ hook_event_name: 'PostToolUse', tool_name: 'TaskUpdate', tool_input: { taskId: '2', status: 'in_progress', owner: 'beta' } }).task)
      .toEqual({ op: 'update', id: '2', status: 'in_progress', owner: 'beta' });
    expect(hook({ hook_event_name: 'Stop', background_tasks: [{ id: 'a1', type: 'subagent', status: 'running' }, { id: 't9', type: 'teammate', status: 'running' }] }).running).toEqual(['a1']);
  });

  it('the notification that follows a member\'s request is not the agent\'s own', () => {
    const { svc, state } = make();
    svc.apply(hook({ hook_event_name: 'Stop' }));
    svc.setTeam('a', [{ id: 'g', name: 'gamma', kind: '', state: 'needs-approval', askedAt: 1 }]);
    svc.apply(hook({ hook_event_name: 'Notification', notification_type: 'permission_prompt' }));
    expect(state()).toBe('needs-approval');
    svc.setTeam('a', [{ id: 'g', name: 'gamma', kind: '', state: 'working' }]);
    expect(state()).toBe('working');
  });

  it('is finished once, when the whole team is', async () => {
    const { svc, seen } = make();
    svc.apply(hook({ hook_event_name: 'UserPromptSubmit' }));
    svc.setTeam('a', [{ name: 'alpha', kind: '', state: 'working' }]);
    svc.apply(hook({ hook_event_name: 'Stop' }));
    svc.apply(hook({ hook_event_name: 'Notification', notification_type: 'idle_prompt' }));
    svc.setTeam('a', [{ name: 'alpha', kind: '', state: 'idle' }]);
    expect(seen).not.toContain('finished');
    await new Promise((r) => setTimeout(r, 10));
    expect(seen.filter((s) => s === 'finished')).toHaveLength(1);
  });
});
