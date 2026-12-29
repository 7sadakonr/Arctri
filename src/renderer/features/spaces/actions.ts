import type { Space } from '@shared/types/space';
import { api } from '@/lib/api';
import { tNow } from '@/lib/i18n';
import { useAgentStatus } from '@/stores/agent-status';
import { useSessions } from '@/stores/sessions';
import { switchSpace } from '@/stores/space-layouts';
import { uniqueNames, useSpaces } from '@/stores/spaces';
import { useUi } from '@/stores/ui';
import { forgetProject, openShell, profileForFolder, rememberProject } from '../launcher/actions';
import { toEnvPath, type RecentProject } from '../welcome/recent';
import { samePlace } from './recent-folders';
import { countRunning } from './running';

const toast = (text: string, kind?: 'info' | 'error') => useUi.getState().toast(text, kind);

/** Sessions that still exist and belong to a Space. */
export function tabsOf(spaceId: string): string[] {
  const { sessionSpace } = useSpaces.getState();
  const { infos, order } = useSessions.getState();
  return order.filter((id) => infos[id] && sessionSpace[id] === spaceId);
}

/** A plain terminal in the Space's folder. */
export async function openTerminalIn(space: Space): Promise<void> {
  await openShell(await profileForFolder(space.path), { cwd: space.path, space });
}

/** The folder of a workspace is gone: it leaves the recent list and the workspace goes with it (the message already said so). */
function forgetMissing(space: Space): void {
  void forgetProject(space.path);
  void api.spaces.closeProject(space.id);
}

/** Clicking a Space shows its tabs; one with none yet gets a terminal. */
export async function selectSpace(space: Space): Promise<void> {
  if (tabsOf(space.id).length > 0 || space.sessionIds.some((id) => useSessions.getState().infos[id])) return switchSpace(space.id);
  switchSpace(space.id);
  const profile = await profileForFolder(space.path);
  await openShell(profile, { cwd: space.path, space, onFolderMissing: () => forgetMissing(space) });
}

/** The rail's "+": pick a folder and get a workspace for it, even when that folder is already one (a second one, with tabs of its own). */
export async function newSpace(): Promise<void> {
  const picked = await api.app.pickFolder();
  if (!picked) return;
  await addAndShow(() => api.spaces.addWorkspace(picked as import('@shared/types/env').EnvPath));
}

/** "Duplicate": the same folder again as another workspace. */
export async function duplicateSpace(space: Space): Promise<void> {
  await addAndShow(() => api.spaces.duplicate(space.id));
}

async function addAndShow(make: () => Promise<{ ok: true; value: Space } | { ok: false; error: string }>): Promise<void> {
  const r = await make();
  if (!r.ok) return toast(tNow('spaces.failed', { error: r.error }), 'error');
  if (!useSpaces.getState().spaces.some((s) => s.id === r.value.id)) useSpaces.getState().set([...useSpaces.getState().spaces, r.value]);
  if (r.value.kind === 'project') void rememberProject(r.value.path);
  await selectSpace(r.value);
}

/**
 * "Merge" on a worktree: its agent (one is started when none runs) commits, merges and removes the worktree. Only switches to
 * the workspace: `selectSpace` would open a spare terminal while the new agent's tab is still on its way.
 */
export async function mergeSpace(space: Space): Promise<void> {
  const r = await api.spaces.requestMerge(space.id);
  if (!r.ok) return toast(tNow('spaces.failed', { error: r.error }), 'error');
  if (r.value.merged) return toast(tNow('spaces.merged'));
  const agent = agentTabOf(space.id);
  switchSpace(space.id, agent);
  if (!r.value.opened) toast(tNow('spaces.mergeQueued'));
  else if (!agent) showAgentWhenItArrives(space.id);
}

/** The Space's running agent, if its tab has reached the page. */
function agentTabOf(spaceId: string): string | undefined {
  const { infos } = useSessions.getState();
  const ids = useSpaces.getState().spaces.find((s) => s.id === spaceId)?.sessionIds ?? [];
  return ids.find((id) => {
    const i = infos[id];
    return !!i && (i.kind === 'agent' || !!i.runningAgent) && i.state !== 'exited' && i.state !== 'failed';
  });
}

/** A just-started agent's tab arrives behind the tabs already there: bring it forward, unless the user has moved on. */
function showAgentWhenItArrives(spaceId: string): void {
  const stop = useSessions.subscribe(() => {
    const id = agentTabOf(spaceId);
    if (!id) return;
    done();
    if (useSpaces.getState().activeSpaceId === spaceId) switchSpace(spaceId, id);
  });
  const timer = setTimeout(() => stop(), 10_000);
  const done = () => { clearTimeout(timer); stop(); };
}

/** Deletes a worktree Space (warning first when work would be lost) or takes a project off the rail. */
export async function discardSpace(space: Space): Promise<void> {
  if (space.kind === 'project') return closeSpaceOnly(space);
  if (!confirmClose(space)) return;
  const risk = await api.spaces.risk(space.id);
  if (risk.ok && (risk.value.dirty || risk.value.unmerged)) {
    const detail = [risk.value.dirty ? tNow('spaces.dirty') : '', risk.value.unmerged ? tNow('spaces.unmerged', { n: risk.value.unmerged }) : ''].filter(Boolean).join(', ');
    if (!window.confirm(tNow('spaces.discardAsk', { name: space.name, detail }))) return;
  }
  const r = await api.spaces.remove(space.id, true);
  if (!r.ok) toast(tNow('spaces.failed', { error: r.error }), 'error');
}

/** The rail's order: the Spaces in the order they were added. */
/** The rail's order: workspaces in the order they were added, each followed by the worktrees made from it (indented one level). */
export function railTree(spaces: Space[]): Array<{ space: Space; depth: number }> {
  const byAge = [...spaces].sort((a, b) => a.createdAt - b.createdAt);
  const out: Array<{ space: Space; depth: number }> = [];
  const seen = new Set<string>();
  const walk = (s: Space, depth: number) => {
    if (seen.has(s.id)) return;
    seen.add(s.id);
    out.push({ space: s, depth });
    for (const k of byAge.filter((x) => x.parentId === s.id)) walk(k, depth + 1);
  };
  for (const s of byAge.filter((x) => !x.parentId || !spaces.some((p) => p.id === x.parentId))) walk(s, 0);
  return out;
}
export const railList = (spaces: Space[]): Space[] => railTree(spaces).map((r) => r.space);

/** Ctrl+Alt+Down / Up: the next or previous workspace in the order of the rail. */
export function stepSpace(dir: 1 | -1): void {
  const list = railList(useSpaces.getState().spaces);
  if (list.length === 0) return;
  const at = list.findIndex((s) => s.id === useSpaces.getState().activeSpaceId);
  const next = list[(at + dir + list.length) % list.length]!;
  void selectSpace(next);
}

export function toggleRail(): void {
  const open = !useUi.getState().prefs.spacesRailOpen;
  void api.prefs.set({ spacesRailOpen: open }).then((p) => useUi.getState().setPrefs(p), () => undefined);
}

/** "New worktree": asks for the branch name first (the dialog does the rest). */
export function newWorktreeFrom(from: Space): void {
  useSpaces.getState().setDialog({ kind: 'newWorktree', spaceId: from.id });
}

export function openWorktreeOf(from: Space): void {
  useSpaces.getState().setDialog({ kind: 'openWorktree', spaceId: from.id });
}

/** Makes the worktree and shows it: its terminal is in front. Returns git's complaint, if any. */
export async function createWorktree(from: string, branch: string): Promise<string | undefined> {
  const r = await api.spaces.create(from, branch);
  if (!r.ok) return r.error;
  if (!useSpaces.getState().spaces.some((s) => s.id === r.value.id)) useSpaces.getState().set([...useSpaces.getState().spaces, r.value]);
  switchSpace(r.value.id, r.value.sessionIds[0]);
  return undefined;
}

/** Shows a checkout that exists as a workspace (opening it first when it is not one yet). */
export async function openCheckout(from: string, path: string, name?: string): Promise<string | undefined> {
  const r = await api.spaces.openCheckout(from, path, name);
  if (!r.ok) return r.error;
  if (!useSpaces.getState().spaces.some((s) => s.id === r.value.id)) useSpaces.getState().set([...useSpaces.getState().spaces, r.value]);
  if (r.value.kind === 'project') void rememberProject(r.value.path);
  void selectSpace(r.value);
  return undefined;
}

/** Asks before closing a workspace that has work running in it; true when it is fine to go on. */
export function confirmClose(space: Space): boolean {
  const run = countRunning(tabsOf(space.id), useSessions.getState().infos, useAgentStatus.getState().byId);
  if (run.total === 0) return true;
  const { spaces, where } = useSpaces.getState();
  const name = uniqueNames(spaces, where).get(space.id) ?? space.name;
  return window.confirm(tNow('spaces.closeBusy', { name, agents: run.agents, commands: run.commands }));
}

/** Closes a workspace in the app only: its files (and a worktree's branch) stay. */
export async function closeSpaceOnly(space: Space): Promise<void> {
  if (!confirmClose(space)) return;
  // a closed workspace is found again in the recent list
  if (space.kind === 'project') void rememberProject(space.path);
  const r = await api.spaces.closeProject(space.id);
  if (!r.ok) toast(tNow('spaces.failed', { error: r.error }), 'error');
}

/** A folder from the recent list: its workspace if it already is one, else a new one. */
export async function openRecent(r: RecentProject): Promise<void> {
  const p = toEnvPath(r);
  const have = useSpaces.getState().spaces.find((s) => s.kind === 'project' && samePlace(s.path, p));
  if (have) return duplicateSpace(have);
  await addAndShow(() => api.spaces.addWorkspace(p));
}
