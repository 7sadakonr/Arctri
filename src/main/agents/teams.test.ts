import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it, vi } from 'vitest';
import { readSubagents, readTeams, TeamWatcher, type TeamMember } from './teams';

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
    expect(readSubagents(transcript)).toEqual([{ name: 'UX review notification UI', kind: 'Explore' }, { name: 'Plan', kind: 'Plan' }]);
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
