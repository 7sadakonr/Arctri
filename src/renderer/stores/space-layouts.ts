import type { EnvPath } from '@shared/types/env';
import type { SessionInfo } from '@shared/types/session';
import type { Space } from '@shared/types/space';
import { api } from '@/lib/api';
import { activeSessionOf, emptyLayout, insertTab, sessionKey, type LayoutState } from '@/features/layout/model';
import { useLayout } from './layout';
import { useSessions } from './sessions';
import { spaceById, spaceForCwd, useSpaces } from './spaces';

const pick = (l: LayoutState): LayoutState => ({ root: l.root, groups: l.groups, tabs: l.tabs, focused: l.focused, zoomed: l.zoomed });

/**
 * Shows another Space's tabs. The grid on screen goes back on the shelf, the Space's own grid (or an empty one) takes its
 * place, and `sessionId` (when given) is brought to the front. Terminals keep running: they belong to sessions, not to the grid.
 */
export function switchSpace(spaceId: string, sessionId?: string): void {
  const sp = useSpaces.getState();
  if (sp.activeSpaceId !== spaceId) {
    if (sp.activeSpaceId) sp.setLayout(sp.activeSpaceId, pick(useLayout.getState()));
    const next = useSpaces.getState().layouts[spaceId] ?? emptyLayout();
    useSpaces.getState().dropLayout(spaceId);
    useSpaces.getState().setActive(spaceId);
    useLayout.setState({ ...next });
  }
  adoptOrphans(spaceId);
  if (sessionId && useLayout.getState().tabs[sessionKey(sessionId)]) useLayout.getState().activate(sessionKey(sessionId));
  else {
    useLayout.getState().apply((l) => l);
    if (!activeSessionOf(useLayout.getState())) useSessions.setState({ activeId: undefined });
  }
}

/**
 * A running session of the Space in front that no tab shows (its tab was left on another Space's grid, or never made) gets one,
 * so the Space is never blank while its agent is alive. Tabs are added beside the others without taking the focus.
 */
function adoptOrphans(spaceId: string): void {
  const { sessionSpace } = useSpaces.getState();
  const { infos, order } = useSessions.getState();
  for (const id of order) {
    if (!infos[id] || sessionSpace[id] !== spaceId || useLayout.getState().tabs[sessionKey(id)]) continue;
    useLayout.getState().apply((l) => insertTab(l, { kind: 'session', key: sessionKey(id), sessionId: id }, { activate: false }));
  }
}

useSpaces.setState({ requestSwitch: switchSpace });

// ----- opening tabs: which Space they land in -----

/**
 * The folder a new tab starts in when nothing else says: where the tab in front is now (it follows `cd`), or the folder of the
 * Space in front when that tab has none. A shell of another environment (WSL for a Windows folder) is started there too: the main
 * process translates the path, and says so when it cannot.
 */
export function activeSpaceCwd(): EnvPath | undefined {
  const { activeSpaceId, sessionSpace } = useSpaces.getState();
  const { activeId, infos } = useSessions.getState();
  const front = activeId && sessionSpace[activeId] === activeSpaceId ? infos[activeId]?.cwd : undefined;
  return front ?? spaceById(activeSpaceId)?.path;
}

/** The Space a tab opened in `cwd` belongs to: the one that holds the folder, a new project for a folder nobody holds, or the one in front. */
export async function spaceForOpening(cwd: EnvPath | undefined): Promise<Space | undefined> {
  const sp = useSpaces.getState();
  if (!cwd) return spaceById(sp.activeSpaceId);
  const known = spaceForCwd(sp.spaces, cwd);
  if (known) return known;
  const r = await api.spaces.ensureProject(cwd).catch(() => undefined);
  if (!r?.ok) return spaceById(sp.activeSpaceId);
  if (!useSpaces.getState().spaces.some((x) => x.id === r.value.id)) useSpaces.getState().set([...useSpaces.getState().spaces, r.value]);
  return r.value;
}

/** Call before the session is added to the sessions store, so the tab lands on the right grid. */
export function claimSession(sessionId: string, space: Space | undefined): void {
  if (!space) return;
  const sp = useSpaces.getState();
  sp.assign(sessionId, space.id);
  if (!sp.activeSpaceId) sp.setActive(space.id);
  void api.spaces.assign(sessionId, space.id).catch(() => undefined);
}

/** Call after the session was added: a tab opened in another Space brings that Space to the front. */
export function revealSession(sessionId: string, space: Space | undefined): void {
  if (space && useSpaces.getState().activeSpaceId !== space.id) switchSpace(space.id, sessionId);
}

const adopting = new Set<string>();
/**
 * A tab that opened before any Space existed (the first terminal of a fresh window) joins the project of the folder it turns
 * out to be in, once the shell reports it.
 */
export async function adoptSession(info: SessionInfo): Promise<void> {
  if (!info.cwd || useSpaces.getState().sessionSpace[info.id] || adopting.has(info.id)) return;
  adopting.add(info.id);
  try {
    const space = await spaceForOpening(info.cwd);
    if (space && !useSpaces.getState().sessionSpace[info.id]) claimSession(info.id, space);
  } finally {
    adopting.delete(info.id);
  }
}

// ----- where each workspace is: the folder and branch of the tab in front of it -----

function syncWhere(): void {
  const { activeId, infos } = useSessions.getState();
  const info = activeId ? infos[activeId] : undefined;
  const space = activeId ? useSpaces.getState().sessionSpace[activeId] : undefined;
  if (info?.cwd && space) useSpaces.getState().setWhere(space, { cwd: info.cwd, ...(info.gitBranch ? { branch: info.gitBranch } : {}) });
}
useSessions.subscribe(syncWhere);
useSpaces.subscribe((s, prev) => {
  if (s.sessionSpace !== prev.sessionSpace) syncWhere();
});
