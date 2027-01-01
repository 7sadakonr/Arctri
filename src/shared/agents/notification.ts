import type { AgentStatus } from '../types/agent-status';

export type NotifyKind = AgentStatus['state'] | 'hint' | 'error';

/**
 * Which OS notification (if any) a status deserves. Only news nobody has seen (`unread`): approvals, questions, finished turns,
 * an abnormal exit, and a bare terminal signal (generic wording). The key names the event itself, so the same event is never
 * announced twice, and a different one is never swallowed because another was announced a moment ago.
 */
export function notificationFor(next: AgentStatus): { key: string; kind: NotifyKind } | null {
  if (!next.unread) return null;
  if (next.state === 'needs-approval' || next.state === 'waiting' || next.state === 'finished') {
    // a member's request is named by the member and when it asked, so that one already announced stays announced when it comes back to the front
    const key = next.member ? `member:${next.member.id}@${next.member.askedAt}` : `${next.state}@${next.since}`;
    return { key, kind: next.state };
  }
  if (next.state === 'exited' && (next.detail?.exitCode ?? 0) !== 0) return { key: `error@${next.since}`, kind: 'error' };
  if (next.state === 'unknown' && next.source === 'terminal-signal') return { key: `hint@${next.timestamp}`, kind: 'hint' };
  return null;
}

/** Which of the app's two own sounds an event gets: a finished turn is good news, everything else wants the user. */
export const soundFor = (kind: NotifyKind): 'done' | 'attention' => (kind === 'finished' ? 'done' : 'attention');

/** Remembers the events announced per tab. Reloading the window or hydrating the store never goes through it. */
export class NotificationLedger {
  private last = new Map<string, string[]>();

  /** True the first time this event is seen for the tab. */
  claim(sessionId: string, key: string): boolean {
    const seen = this.last.get(sessionId) ?? [];
    if (seen.includes(key)) return false;
    this.last.set(sessionId, [...seen.slice(-19), key]);
    return true;
  }

  forget(sessionId: string): void {
    this.last.delete(sessionId);
  }
}
