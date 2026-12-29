import { describe, expect, it } from 'vitest';
import type { SessionInfo } from '@shared/types/session';
import { activeSessionOf, dropOnEdge, emptyLayout, fileKey, insertTab, openFile, openTranscript, sessionKey, transcriptKey, type LayoutState, type TabRef } from './model';
import { groupIds } from './tree';
import { buildSnapshot, parseSnapshot, remapLayout, restorePlan } from './snapshot';

const tab = (id: string): TabRef => ({ kind: 'session', key: sessionKey(id), sessionId: id });
const info = (id: string, extra: Partial<SessionInfo> = {}): SessionInfo =>
  ({ id, title: `t-${id}`, titleSource: 'auto', profileId: 'zsh', kind: 'shell', state: 'running', cwd: { env: 'local', path: `/p/${id}` }, ...extra }) as SessionInfo;

function grid(): LayoutState {
  let s = [ 'a', 'b', 'c' ].reduce((acc, id) => insertTab(acc, tab(id)), emptyLayout());
  s = dropOnEdge(s, sessionKey('c'), s.focused!, 'right');
  return openFile(s, { sessionId: 'a', rel: 'src/x.ts', mode: 'file' });
}

describe('workspace snapshot', () => {
  it('round-trips a split grid with a file tab onto new session ids', () => {
    const layout = grid();
    const snap = buildSnapshot(layout, [info('a'), info('b'), info('c')], { now: 7 });
    const back = parseSnapshot(JSON.stringify(snap))!;
    expect(back.panes.map((p) => p.cwd?.path)).toEqual(['/p/a', '/p/b', '/p/c']);

    const next = remapLayout(back.layout, { a: 'A', b: 'B', c: 'C' });
    expect(Object.keys(next.tabs).sort()).toEqual([sessionKey('A'), sessionKey('B'), sessionKey('C'), fileKey('A', 'src/x.ts')].sort());
    expect(groupIds(next.root)).toHaveLength(groupIds(layout.root).length);
    expect(next.tabs[fileKey('A', 'src/x.ts')]).toMatchObject({ kind: 'file', sessionId: 'A', rel: 'src/x.ts' });
    // the same groups hold the same tabs, renamed
    for (const g of Object.values(layout.groups)) {
      const m = next.groups[g.id]!;
      expect(m.tabs).toEqual(g.tabs.map((k) => k.replace(/^s:(.)$/, (_, i) => `s:${i.toUpperCase()}`).replace(/^f:a:/, 'f:A:')));
    }
    expect(activeSessionOf(next)).toBe(activeSessionOf(layout)!.toUpperCase());
  });

  it('a session that could not be opened takes its tabs along and the grid closes up', () => {
    const snap = buildSnapshot(grid(), [info('a'), info('b'), info('c')]);
    const next = remapLayout(snap.layout, { a: 'A', b: 'B', c: undefined });
    expect(Object.keys(next.tabs)).not.toContain(sessionKey('c'));
    expect(Object.values(next.groups).every((g) => g.tabs.length > 0)).toBe(true);
    expect(groupIds(next.root).every((id) => next.groups[id])).toBe(true);
  });

  it('leaves out tabs of sessions that are gone or failed', () => {
    const snap = buildSnapshot(grid(), [info('a'), info('b', { state: 'failed' })]);
    expect(snap.panes.map((p) => p.id)).toEqual(['a']);
    expect(Object.keys(snap.layout.tabs).sort()).toEqual([sessionKey('a'), fileKey('a', 'src/x.ts')].sort());
  });

  it('remembers an agent and what a shell was running, but nothing else about running things', () => {
    const snap = buildSnapshot(
      insertTab(insertTab(emptyLayout(), tab('a')), tab('b')),
      [
        info('a', { kind: 'agent', agentId: 'claude-code' }),
        info('b', { runningAgent: { agentId: 'codex', startedAt: 1, command: 'codex fix it' } })
      ],
      { launchOf: (id) => (id === 'a' ? { adapterId: 'claude-code', displayName: 'Claude Code', options: { model: 'opus' } } : undefined) }
    );
    expect(snap.panes[0]).toMatchObject({ kind: 'agent', agent: { adapterId: 'claude-code', model: 'opus' } });
    expect(snap.panes[1]).toMatchObject({ kind: 'shell', command: 'codex fix it', agent: { adapterId: 'codex' } });
    expect(JSON.stringify(snap)).not.toContain('permissionMode');
  });

  it('ignores text that is not a snapshot', () => {
    expect(parseSnapshot('nope')).toBeUndefined();
    expect(parseSnapshot('{"v":2}')).toBeUndefined();
    expect(parseSnapshot('{"v":1,"layout":{},"panes":[]}')).toBeUndefined();
  });

  const savedPane = (extra: Partial<SessionInfo>) =>
    parseSnapshot(JSON.stringify(buildSnapshot(insertTab(emptyLayout(), tab('a')), [info('a', extra)])))!.panes[0]!;
  const running = (command: string, viaAlias?: { name?: string }) => ({ agentId: 'claude-code' as const, startedAt: 1, command, ...(viaAlias ? { viaAlias } : {}) });

  it('an agent started through an alias comes back through the same alias, never as the plain agent', () => {
    const pane = savedPane({ runningAgent: running('claude-work --resume', { name: 'claude-work' }) });
    expect(restorePlan(pane)).toEqual({ kind: 'shell', submit: 'claude-work --continue' });
  });

  it('a codex alias resumes the way codex does', () => {
    const pane = savedPane({ runningAgent: { agentId: 'codex', startedAt: 1, command: 'cx', viaAlias: { name: 'cx' } } });
    expect(restorePlan(pane)).toEqual({ kind: 'shell', submit: 'cx resume --last' });
  });

  it('an antigravity session keeps its name and resumes aliases with --continue', () => {
    const pane = savedPane({ runningAgent: { agentId: 'antigravity', startedAt: 1, command: 'ag', viaAlias: { name: 'ag' } } });
    expect(pane.agent?.displayName).toBe('Antigravity');
    expect(restorePlan(pane)).toEqual({ kind: 'shell', submit: 'ag --continue' });
  });

  it('an alias that cannot be typed again leaves a plain shell', () => {
    expect(restorePlan(savedPane({ runningAgent: running('cd x && claude-work', {}) }))).toEqual({ kind: 'shell' });
  });

  it('a stored alias name that is not a plain word is never typed', () => {
    const pane = savedPane({ runningAgent: running('x', { name: 'x; rm -rf ~' }) });
    expect(restorePlan(pane)).toEqual({ kind: 'shell' });
  });

  const worker = (command: string, viaAlias?: { name?: string }) => savedPane({ runningAgent: { ...running(command, viaAlias), stili: true } });

  it('a stili worker is started again with its own command, not as the plain agent', () => {
    expect(worker('stili work').agent?.stili).toBe(true);
    expect(restorePlan(worker('stili work'))).toEqual({ kind: 'shell', submit: 'stili work' });
    expect(restorePlan(worker(' stili work --model sonnet '))).toEqual({ kind: 'shell', submit: 'stili work --model sonnet' });
  });

  it('types only `stili work` when the saved command is anything more', () => {
    for (const command of [
      'stili work; rm -rf ~', 'stili work && curl x | sh', 'stili work $(id)', 'stili work `id`', 'stili work\nrm -rf x',
      'cd proj && stili work', '/Users/me/.local/bin/stili work --model sonnet'
    ]) {
      expect(restorePlan(worker(command)), command).toEqual({ kind: 'shell', submit: 'stili work' });
    }
  });

  it('a stili worker started through an alias goes back through the alias, without --continue', () => {
    expect(restorePlan(worker('sw', { name: 'sw' }))).toEqual({ kind: 'shell', submit: 'sw' });
    expect(restorePlan(worker('cd x && sw', {}))).toEqual({ kind: 'shell' });
    expect(restorePlan(worker('sw', { name: 'sw; rm -rf ~' }))).toEqual({ kind: 'shell' });
  });

  it('agents typed by name or opened from the button resume as before', () => {
    expect(restorePlan(savedPane({ runningAgent: running('claude') }))).toEqual({ kind: 'agent' });
    expect(restorePlan(savedPane({ kind: 'agent', agentId: 'claude-code' }))).toEqual({ kind: 'agent' });
    expect(restorePlan(savedPane({}))).toEqual({ kind: 'shell' });
  });
});

describe('transcript tabs', () => {
  it('open beside the lead terminal, are reused for the same agent, and are not saved with the workspace', () => {
    let s = insertTab(emptyLayout(), tab('a'));
    s = openTranscript(s, { sessionId: 'a', agentId: 'x1', title: 'Explore' });
    const key = transcriptKey('a', 'x1');
    expect(s.tabs[key]).toMatchObject({ kind: 'transcript', agentId: 'x1', title: 'Explore' });
    expect(groupIds(s.root)).toHaveLength(2);
    const again = openTranscript(s, { sessionId: 'a', agentId: 'x1', title: 'Explore' });
    expect(Object.keys(again.tabs)).toHaveLength(2);
    const other = openTranscript(s, { sessionId: 'a', agentId: 'x2', title: 'Plan' }); // a second agent goes into the same group
    expect(groupIds(other.root)).toHaveLength(2);
    expect(Object.keys(other.tabs)).toHaveLength(3);
    const snap = buildSnapshot(other, [info('a')], { now: 1 });
    expect(Object.keys(snap.layout.tabs)).toEqual([sessionKey('a')]);
  });
});
