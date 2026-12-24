import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it, vi } from 'vitest';
import { readSubagentMetas, readSubagents, readTeams, TeamWatcher, type TeamMember } from './teams';

const team = (root: string, name: string, cfg: unknown) => {
  mkdirSync(join(root, name), { recursive: true });
  writeFileSync(join(root, name, 'config.json'), typeof cfg === 'string' ? cfg : JSON.stringify(cfg));
};

describe('readTeams', () => {
  it('lists the teammates by the lead session, without the lead, and survives odd folders', () => {
    const root = mkdtempSync(join(tmpdir(), 'arctri-teams-'));
    team(root, 'session-a', { leadSessionId: 'L1', members: [{ name: 'team-lead', agentType: 'team-lead' }, { name: 'researcher', agentType: 'general-purpose' }, { name: 'tester' }] });
    team(root, 'session-b', { leadSessionId: 'L2', members: [{ name: 'team-lead', agentType: 'team-lead' }] });
    team(root, 'session-c', '{ not json');
    team(root, 'session-d', { members: [{ name: 'x' }] });
    expect(readTeams(root)).toEqual(new Map([['L1', [{ name: 'researcher', kind: 'general-purpose' }, { name: 'tester', kind: '' }]]]));
    expect(readTeams(join(root, 'missing')).size).toBe(0);
  });
});

describe('TeamWatcher', () => {
  it('reports a team once, and again when it changes or ends', () => {
    let teams = new Map<string, TeamMember[]>();
    const seen = vi.fn();
    const w = new TeamWatcher({ tabs: () => [{ id: 't1', agentSessionId: 'L1' }], onChanged: seen, read: () => teams });
    w.poll();
    expect(seen).not.toHaveBeenCalled();
    teams = new Map([['L1', [{ name: 'a', kind: '' }]]]);
    w.poll();
    w.poll();
    expect(seen).toHaveBeenCalledTimes(1);
    expect(seen).toHaveBeenLastCalledWith('t1', [{ name: 'a', kind: '' }]);
    teams = new Map();
    w.poll(); // one poll of grace (a config being rewritten)
    expect(seen).toHaveBeenCalledTimes(1);
    w.poll();
    expect(seen).toHaveBeenLastCalledWith('t1', []);
  });
});

describe('readSubagents', () => {
  it('lists the subagents still running, by what they were asked to do, as Claude Code records them', () => {
    const root = mkdtempSync(join(tmpdir(), 'arctri-sub-'));
    const transcript = join(root, 'abc.jsonl');
    const dir = join(root, 'abc', 'subagents');
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, 'agent-1.meta.json'), JSON.stringify({ agentType: 'Explore', description: 'UX review notification UI', finished: false }));
    writeFileSync(join(dir, 'agent-2.meta.json'), JSON.stringify({ agentType: 'Explore', description: 'Flow review', finished: true }));
    writeFileSync(join(dir, 'agent-3.meta.json'), JSON.stringify({ agentType: 'Plan' }));
    writeFileSync(join(dir, 'agent-4.meta.json'), '{ half');
    writeFileSync(join(dir, 'agent-1.jsonl'), 'not a meta file');
    expect(readSubagents(transcript)).toEqual([{ id: '1', name: 'UX review notification UI', kind: 'Explore' }, { id: '3', name: 'Plan', kind: 'Plan' }]);
    expect(readSubagents(join(root, 'none.jsonl'))).toEqual([]);
  });

  it('is added to the teammates of a tab by the watcher', () => {
    const seen = vi.fn();
    const w = new TeamWatcher({
      tabs: () => [{ id: 't1', agentSessionId: 'L1', transcript: '/x/L1.jsonl' }], onChanged: seen,
      read: () => new Map(), readSubagents: () => [{ name: 'Flow review', kind: 'Explore' }]
    });
    w.poll();
    expect(seen).toHaveBeenCalledWith('t1', [{ name: 'Flow review', kind: 'Explore' }]);
  });
});

describe('subagent hooks', () => {
  it('show a subagent at once (named by the folder when it has the file), and drop it when its Stop arrives, even if the folder is late', () => {
    let folder: TeamMember[] = [];
    const seen: Array<TeamMember[]> = [];
    const w = new TeamWatcher({
      tabs: () => [{ id: 't1', agentSessionId: 'L1', transcript: '/x/L1.jsonl' }], onChanged: (_id, m) => seen.push(m),
      read: () => new Map(), readSubagents: () => folder
    });
    w.noteSubagent('t1', { phase: 'start', id: 'a1', type: 'Explore' });
    expect(seen.at(-1)).toEqual([{ id: 'a1', name: 'Explore', kind: 'Explore' }]); // the file is not written yet
    folder = [{ id: 'a1', name: 'UX review', kind: 'Explore' }];
    w.poll();
    expect(seen.at(-1)).toEqual([{ id: 'a1', name: 'UX review', kind: 'Explore' }]); // named by what it was asked
    w.noteSubagent('t1', { phase: 'stop', id: 'a1', type: 'Explore' });
    expect(seen.at(-1)).toEqual([]); // the folder still says unfinished: the hook wins
  });

  it('forgets a tab that is gone', () => {
    let tabs = [{ id: 't1', agentSessionId: 'L1' }];
    const seen = vi.fn();
    const w = new TeamWatcher({ tabs: () => tabs, onChanged: seen, read: () => new Map(), readSubagents: () => [] });
    w.noteSubagent('t1', { phase: 'start', id: 'a1', type: 'Plan' });
    tabs = [];
    w.poll();
    tabs = [{ id: 't1', agentSessionId: 'L1' }];
    w.noteSubagent('t1', { phase: 'start', id: 'a2', type: 'Explore' });
    expect(seen).toHaveBeenLastCalledWith('t1', [{ id: 'a2', name: 'Explore', kind: 'Explore' }]); // a1 was forgotten with the tab
  });
});

describe('agent team teammates', () => {
  // the shape Claude Code wrote for the teammates of a real team (taskKind in_process_teammate, no `finished` ever)
  const teammate = { agentType: 'rich-ui', isBuiltIn: false, description: 'Rich answer UI + ask form', name: 'rich-ui', spawnDepth: 0, requestShape: 'background', taskKind: 'in_process_teammate', teamName: 'session-ea4fae4d' };

  it('are never listed from the subagents folder (their life is the team\'s), but are read as metas', () => {
    const root = mkdtempSync(join(tmpdir(), 'arctri-tm-'));
    const dir = join(root, 'abc', 'subagents');
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, 'agent-arich-ui-46af.meta.json'), JSON.stringify(teammate));
    writeFileSync(join(dir, 'agent-b1.meta.json'), JSON.stringify({ agentType: 'Explore', description: 'Flow review' }));
    expect(readSubagents(join(root, 'abc.jsonl'))).toEqual([{ id: 'b1', name: 'Flow review', kind: 'Explore' }]);
    expect(readSubagentMetas(join(root, 'abc.jsonl')).find((m) => m.teammate)).toMatchObject({ id: 'arich-ui-46af', name: 'rich-ui', finished: false });
  });

  it('show while the team folder lists them, with the id of their transcript, and go with the team', () => {
    let team = new Map<string, TeamMember[]>([['L1', [{ name: 'rich-ui', kind: 'rich-ui' }]]]);
    const seen: Array<TeamMember[]> = [];
    const metas = [{ id: 'arich-ui-46af', agentType: 'rich-ui', description: 'x', finished: false, teammate: true, name: 'rich-ui' }];
    const w = new TeamWatcher({
      tabs: () => [{ id: 't1', agentSessionId: 'L1', transcript: '/x/L1.jsonl' }], onChanged: (_i, m) => seen.push(m),
      read: () => team, readSubagents: () => [], readMetas: () => metas
    });
    w.poll();
    expect(seen.at(-1)).toEqual([{ id: 'arich-ui-46af', name: 'rich-ui', kind: 'rich-ui' }]);
    team = new Map(); // Claude Code removed the team folder: the metas still say "not finished", and the row must go anyway
    w.poll();
    expect(seen.at(-1)).toEqual([{ id: 'arich-ui-46af', name: 'rich-ui', kind: 'rich-ui' }]); // one poll of grace: a config being rewritten
    w.poll();
    expect(seen.at(-1)).toEqual([]);
  });

  it('clear the rows of a tab whose agent ended (a shell tab that ran claude), so a later claude there starts clean', () => {
    let tabs = [{ id: 't1', agentSessionId: 'L1' }];
    const seen: Array<TeamMember[]> = [];
    const w = new TeamWatcher({ tabs: () => tabs, onChanged: (_i, m) => seen.push(m), read: () => new Map([['L1', [{ name: 'a', kind: '' }]]]), readSubagents: () => [], readMetas: () => [] });
    w.poll();
    expect(seen.at(-1)).toEqual([{ name: 'a', kind: '' }]);
    tabs = [];
    w.poll();
    expect(seen.at(-1)).toEqual([]);
  });

  it('drop a hook-started subagent whose meta file says finished, although its Stop never came', () => {
    const seen: Array<TeamMember[]> = [];
    let metas = [] as Array<{ id: string; agentType: string; description: string; finished: boolean; teammate: boolean }>;
    const w = new TeamWatcher({
      tabs: () => [{ id: 't1', agentSessionId: 'L1', transcript: '/x/L1.jsonl' }], onChanged: (_i, m) => seen.push(m),
      read: () => new Map(), readSubagents: () => [], readMetas: () => metas
    });
    w.noteSubagent('t1', { phase: 'start', id: 'a1', type: 'Explore' });
    expect(seen.at(-1)).toEqual([{ id: 'a1', name: 'Explore', kind: 'Explore' }]);
    metas = [{ id: 'a1', agentType: 'Explore', description: 'x', finished: true, teammate: false }];
    w.poll();
    expect(seen.at(-1)).toEqual([]);
  });
});

describe('TeamWatcher upkeep', () => {
  it('says every tab again after the window was reloaded', () => {
    const seen: Array<[string, TeamMember[]]> = [];
    const w = new TeamWatcher({ tabs: () => [{ id: 't1', agentSessionId: 'L1' }], onChanged: (i, m) => seen.push([i, m]), read: () => new Map([['L1', [{ name: 'a', kind: '' }]]]), readSubagents: () => [], readMetas: () => [] });
    w.poll();
    w.poll();
    expect(seen).toHaveLength(1);
    w.resend();
    expect(seen).toHaveLength(2);
  });

  it('forgets what the hooks said when the tab starts a new Claude Code session, and keeps it for a tab not seen yet', () => {
    let sid = 'L1';
    let tabs: Array<{ id: string; agentSessionId: string }> = [];
    const seen: Array<TeamMember[]> = [];
    const w = new TeamWatcher({ tabs: () => tabs, onChanged: (_i, m) => seen.push(m), read: () => new Map(), readSubagents: () => [], readMetas: () => [] });
    w.noteSubagent('t1', { phase: 'start', id: 'a1', type: 'Explore' }); // the Start came before the tab's first status
    tabs = [{ id: 't1', agentSessionId: sid }];
    w.poll();
    expect(seen.at(-1)).toEqual([{ id: 'a1', name: 'Explore', kind: 'Explore' }]);
    sid = 'L2';
    tabs = [{ id: 't1', agentSessionId: sid }]; // /clear: a new session, its Stop for a1 will never come
    w.poll();
    expect(seen.at(-1)).toEqual([]);
  });

  it('opens the transcript of the newest teammate when two metas carry the same name', () => {
    const w = new TeamWatcher({
      tabs: () => [{ id: 't1', agentSessionId: 'L1', transcript: '/x/L1.jsonl' }], onChanged: (_i, m) => seen.push(m),
      read: () => new Map([['L1', [{ name: 'qa', kind: 'qa' }]]]), readSubagents: () => [],
      readMetas: () => [
        { id: 'aqa-1', agentType: 'qa', description: '', finished: false, teammate: true, name: 'qa' },
        { id: 'aqa-2', agentType: 'qa', description: '', finished: false, teammate: true, name: 'qa' }
      ]
    });
    const seen: Array<TeamMember[]> = [];
    w.poll();
    expect(seen.at(-1)).toEqual([{ id: 'aqa-2', name: 'qa', kind: 'qa' }]);
  });
});
