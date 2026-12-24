import type { Space } from '@shared/types/space';
import type { StiliCard, StiliStep } from '@shared/types/stili';
import { api } from '@/lib/api';
import { tNow } from '@/lib/i18n';
import { useAgentStatus } from '@/stores/agent-status';
import { useSessions } from '@/stores/sessions';
import { spaceById } from '@/stores/spaces';
import { useUi } from '@/stores/ui';
import { openShell, profileForFolder, submitWhenReady } from '../launcher/actions';
// one way only: spaces/actions must not import this file
import { openCheckout } from '../spaces/actions';
import { cardName, stepName, tabOfCard } from './model';

const fail = (error: string) => useUi.getState().toast(tNow('spaces.failed', { error }), 'error');

async function openWorktree(spaceId: string, path: string, name: string): Promise<void> {
  const error = await openCheckout(spaceId, path, name);
  if (error) fail(error);
}

/** The worker's tab when there is one, else the card's worktree as a workspace, else the board. */
export async function openCard(card: StiliCard, spaceId: string): Promise<void> {
  const tab = tabOfCard(card, useAgentStatus.getState().byId, useSessions.getState().infos);
  if (tab) useSessions.getState().setActive(tab);
  else if (card.worktree) await openCardWorktree(card, spaceId);
  else await openBoard(spaceById(spaceId));
}

export async function openCardWorktree(card: StiliCard, spaceId: string): Promise<void> {
  if (card.worktree) await openWorktree(spaceId, card.worktree, cardName(card));
}

export async function openStepWorktree(card: StiliCard, step: StiliStep, spaceId: string): Promise<void> {
  if (step.worktree) await openWorktree(spaceId, step.worktree, stepName(card, step));
}

/** A new terminal in the workspace's folder with `command` typed into it. */
async function runIn(space: Space, command: string): Promise<void> {
  const info = await openShell(await profileForFolder(space.path), { cwd: space.path, space });
  if (info) await submitWhenReady(info.id, command);
}

export const startWorker = (space: Space): Promise<void> => runIn(space, 'stili work');

export async function openBoard(space?: Space): Promise<void> {
  if (await api.stili.openBoard()) return;
  // `stili open` starts the server and the browser itself
  if (space) await runIn(space, 'stili open');
  else useUi.getState().toast(tNow('stili.notRunning'), 'error');
}
