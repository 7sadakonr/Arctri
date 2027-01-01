import type { AgentState, AgentStatus } from '../types/agent-status';
import type { TeamMember } from '../types/team';

/** What the team of an agent means for the state of its tab. */
export interface TeamSummary {
  /** The member that began to ask the person last. */
  asking?: { id: string; name: string; state: 'needs-approval' | 'waiting'; tool?: string; askedAt: number };
  /** Some member is still at work. */
  busy: boolean;
}

export function summarize(members: readonly TeamMember[]): TeamSummary {
  let asking: TeamSummary['asking'];
  for (const m of members) {
    if (m.state !== 'needs-approval' && m.state !== 'waiting') continue;
    const askedAt = m.askedAt ?? 0;
    if (asking && asking.askedAt >= askedAt) continue;
    asking = { id: m.id ?? m.name, name: m.name, state: m.state, askedAt, ...(m.tool ? { tool: m.tool } : {}) };
  }
  return { busy: members.some((m) => m.state === 'working'), ...(asking ? { asking } : {}) };
}

const wantsAttention = (s: AgentState): boolean => s === 'needs-approval' || s === 'waiting' || s === 'finished';

/**
 * The status a tab shows, from what its agent says about itself (`own`) and what its team is doing:
 * a member that asks the person makes the tab ask (unless the agent itself is asking), and an agent that has ended its turn is still
 * working while a member is. `prev` is what the tab showed before: its times and its unread mark carry on from there.
 */
export function withTeam(own: AgentStatus, team: TeamSummary | undefined, prev: AgentStatus | undefined, watching: boolean, now: number): AgentStatus {
  const asks = own.state === 'needs-approval' || own.state === 'waiting';
  const asking = own.state !== 'exited' && !asks ? team?.asking : undefined;
  const held = !asking && !!team?.busy && (own.state === 'finished' || own.state === 'ready');
  if (!asking && !held && !prev?.fromTeam) return own;
  const state: AgentState = asking ? asking.state : held ? 'working' : own.state;
  const member = asking ? { id: asking.id, name: asking.name, askedAt: asking.askedAt } : undefined;
  const changed = !prev || prev.state !== state || prev.member?.id !== member?.id || prev.member?.askedAt !== member?.askedAt;
  const unread = wantsAttention(state) && !watching ? (changed ? true : prev!.unread) : false;
  const { member: _member, ...rest } = own;
  return {
    ...rest,
    state,
    since: changed ? now : prev!.since,
    turnSince: prev?.turnSince ?? own.turnSince,
    unread,
    fromTeam: true,
    ...(member ? { member, detail: { event: 'team', ...(asking?.tool ? { tool: asking.tool } : {}) } } : {})
  };
}
