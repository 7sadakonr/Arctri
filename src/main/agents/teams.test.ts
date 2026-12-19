import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it, vi } from 'vitest';
import { readTeams, TeamWatcher, type TeamMember } from './teams';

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
