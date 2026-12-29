import { AGENT_META } from '@shared/agents/meta';
import { NotificationLedger, notificationFor, soundFor } from '@shared/agents/notification';
import type { AgentStatus } from '@shared/types/agent-status';
import { api } from '@/lib/api';
import { tNow } from '@/lib/i18n';
import { useSessions } from '@/stores/sessions';
import { useSpaces } from '@/stores/spaces';
import { useUi } from '@/stores/ui';
import { playAlert } from './sound';

const ledger = new NotificationLedger();

/** Forget a closed tab's last announcement. */
export const forgetNotified = (id: string): void => ledger.forget(id);

/**
 * Raises an operating-system notification when a tab that nobody is looking at has a new event that needs the user.
 * Identity is the event (state + when it began), not a time window. The title says what happened (the agent and the state), the body
 * which folder it happened in: never the name of the session, a tool or any output.
 */
export function notifyStatus(_prev: AgentStatus | undefined, next: AgentStatus): void {
  const n = notificationFor(next);
  if (!n || !ledger.claim(next.sessionId, n.key)) return;
  const prefs = useUi.getState().prefs;
  // the app's own sound and the system notification are separate choices
  const sound = soundFor(n.kind);
  if (sound === 'done' ? prefs.agentSoundDone : prefs.agentSoundAttention) playAlert(sound, false, next.sessionId);
  const info = useSessions.getState().infos[next.sessionId];
  const name = next.member?.name ?? AGENT_META[next.agentId].name; // a teammate that asks is named
  const title =
    n.kind === 'hint' ? `${name}: ${tNow('agent.needsAttention')}`
    : n.kind === 'error' ? `${name}: ${tNow('agent.state.error')}`
    : `${name}: ${tNow(`agent.state.${n.kind}` as 'agent.state.waiting')}`;
  // a pop-up in the app: clicking it goes to that agent (its workspace comes to the front)
  if (prefs.agentToast) {
    const space = useSpaces.getState().spaces.find((s) => s.id === useSpaces.getState().sessionSpace[next.sessionId]);
    useUi.getState().toast(space ? `${title}\n${space.name}` : title, 'attention', { onClick: () => useSessions.getState().setActive(next.sessionId) });
  }
  if (!prefs.agentNotifications) return;
  const body = info?.cwd?.path.split(/[\\/]/).filter(Boolean).pop() ?? '';
  void api.app.notify(next.sessionId, title, body);
}

/**
 * An agent asked, with the `notify` tool, to tell the person something. It is dropped while they are looking at that very tab
 * (the window in front and the tab active); otherwise it follows the same preferences as a status notification.
 */
export function notifyFromAgent(req: { sessionId: string; title: string; body: string }): void {
  const looking = document.hasFocus() && useSessions.getState().activeId === req.sessionId;
  if (looking) return;
  const prefs = useUi.getState().prefs;
  if (prefs.agentSoundAttention) playAlert('attention', false, req.sessionId);
  if (prefs.agentToast) {
    useUi.getState().toast(req.body ? `${req.title}\n${req.body}` : req.title, 'attention', { onClick: () => useSessions.getState().setActive(req.sessionId) });
  }
  if (!prefs.agentNotifications) return;
  void api.app.notify(req.sessionId, req.title, req.body);
}
