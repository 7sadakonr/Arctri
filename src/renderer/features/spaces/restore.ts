import type { Space } from '@shared/types/space';
import { api } from '@/lib/api';
import { tNow } from '@/lib/i18n';
import { insertTab, sessionKey } from '@/features/layout/model';
import { parseSnapshot, remapLayout, restorePlan, type WorkspaceSnapshot } from '@/features/layout/snapshot';
import { unpackBlocks } from '@/features/blocks/persist';
import { useBlocks } from '@/stores/blocks';
import { useLayout } from '@/stores/layout';
import { useSessions } from '@/stores/sessions';
import { switchSpace } from '@/stores/space-layouts';
import { lastSpaceId, useSpaces } from '@/stores/spaces';
import { useUi } from '@/stores/ui';
import { defaultProfile, openAgent, openShell, rememberProject, submitWhenReady } from '../launcher/actions';
import { selectSpace } from './actions';

/** Saved command history, loaded once per start. */
let savedBlocks: Record<string, string> | undefined;
async function blocksFrom(): Promise<Record<string, string>> {
  savedBlocks ??= await api.workspace.loadBlocks().catch(() => ({}));
  return savedBlocks;
}

/** Puts a terminal's earlier commands back above its prompt. */
function giveHistory(oldId: string, newId: string, sameProcess: boolean, saved: Record<string, string>): void {
  const json = saved[oldId];
  if (!json) return;
  const list = unpackBlocks(json, newId, sameProcess);
  if (list.length === 0) return;
  // anything the terminal already printed since it came back stays after the old history
  useBlocks.setState((s) => ({ blocks: { ...s.blocks, [newId]: [...list, ...(s.blocks[newId] ?? []).filter((b) => !list.some((x) => x.id === b.id))] } }));
}

/**
 * Opens the tabs of one snapshot in `space` and puts the saved grid back over them. Returns whether anything came back.
 * Agents come back resuming their last conversation (see `restorePlan`); any other command a shell was running is not started
 * again (it could be a deploy), the shell just opens in its folder. Nothing is asked.
 */
async function restoreInto(space: Space, snap: WorkspaceSnapshot, live: ReadonlySet<string> = new Set()): Promise<boolean> {
  const history = await blocksFrom();
  if (snap.panes.length === 0) return false;
  if (snap.ui) useSpaces.getState().setSpaceUi(space.id, snap.ui);
  const idMap: Record<string, string | undefined> = {};
  for (const pane of snap.panes) {
    // a terminal the background process kept is already running: its tabs are put back where they were, nothing starts again
    if (live.has(pane.id)) {
      idMap[pane.id] = pane.id;
      giveHistory(pane.id, pane.id, true, history);
      continue;
    }
    const profile = useUi.getState().profiles.find((p) => p.id === pane.profileId) ?? defaultProfile();
    const cwd = pane.cwd ?? space.path;
    const plan = restorePlan(pane);
    let info;
    if (plan.kind === 'agent' && pane.agent) {
      info = await openAgent(pane.agent.adapterId, pane.profileId, pane.agent.displayName, { resume: 'last', ...(pane.agent.model ? { model: pane.agent.model } : {}) }, cwd, true, space);
    }
    if (!info) {
      info = await openShell(profile, { cwd, space, ...(pane.titleSource === 'user' ? { title: pane.title } : {}), onFolderMissing: () => undefined });
      // only in the folder it ran in (elsewhere "continue" would pick up another conversation); not awaited, so the other tabs do not wait
      if (info && plan.kind === 'shell' && plan.submit) void submitWhenReady(info.id, plan.submit);
    }
    info ??= await openShell(profile, { cwd: space.path, space });
    if (!info) continue;
    idMap[pane.id] = info.id;
    // an agent's screen is its own; the command blocks of a shell are what is worth bringing back
    if (info.kind === 'shell') giveHistory(pane.id, info.id, false, history);
  }
  switchSpace(space.id);
  let layout = remapLayout(snap.layout, idMap);
  // a terminal of this workspace that the snapshot does not know (started after it was saved) still gets a tab
  const { infos, order } = useSessions.getState();
  for (const id of order) {
    if (infos[id] && useSpaces.getState().sessionSpace[id] === space.id && !layout.tabs[sessionKey(id)]) layout = insertTab(layout, { kind: 'session', key: sessionKey(id), sessionId: id }, { activate: false });
  }
  useLayout.setState({ ...layout });
  useLayout.getState().apply((l) => l);
  return Object.keys(idMap).length > 0;
}

/** At launch: every workspace gets its tabs back from the last run (in their folders), the one used last in front. */
export async function restoreWorkspaces(live: ReadonlySet<string> = new Set()): Promise<void> {
  const stored = await api.workspace.load().catch(() => ({}) as Record<string, string>);
  const last = lastSpaceId();
  const todo: Array<{ space: Space; snap: WorkspaceSnapshot }> = [];
  for (const space of useSpaces.getState().spaces) {
    const snap = stored[space.id] ? parseSnapshot(stored[space.id]!) : undefined;
    if (snap && snap.panes.length > 0) todo.push({ space, snap });
  }
  if (todo.length === 0) return;
  for (const { space, snap } of todo) await restoreInto(space, snap, live);
  const front = useSpaces.getState().spaces.find((s) => s.id === last && todo.some((t) => t.space.id === s.id)) ?? todo[0]?.space;
  if (front) switchSpace(front.id);
}

/** "Reopen closed workspace": the newest one (or `id`) comes back with the tabs it had. */
export async function reopenClosedWorkspace(id?: number): Promise<void> {
  const closed = await api.workspace.reopen(id);
  if (!closed) return void useUi.getState().toast(tNow('restore.noneClosed'));
  const r = await api.spaces.addWorkspace(closed.path);
  if (!r.ok) return void useUi.getState().toast(tNow('spaces.failed', { error: r.error }), 'error');
  const space = r.value;
  if (!useSpaces.getState().spaces.some((s) => s.id === space.id)) useSpaces.getState().set([...useSpaces.getState().spaces, space]);
  if (space.kind === 'project') void rememberProject(space.path);
  const snap = parseSnapshot(closed.json);
  if (!snap || snap.panes.length === 0) return selectSpace(space);
  if (!(await restoreInto(space, snap))) await selectSpace(space);
}
