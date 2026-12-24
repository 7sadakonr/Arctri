import { isAliasName } from '@shared/agents/detect-command';
import { AGENT_META } from '@shared/agents/meta';
import type { EnvPath } from '@shared/types/env';
import type { AgentId, SessionInfo } from '@shared/types/session';
import { closeTab, fileKey, sessionKey, withoutTranscripts, type Group, type LayoutState, type TabRef } from './model';

/** What it takes to open a tab again: the terminal itself cannot be saved, only where it was and what it ran. */
export interface PaneSnapshot {
  /** The session id at the time (the tabs of `layout` name it). */
  id: string;
  profileId: string;
  kind: 'shell' | 'agent';
  title: string;
  titleSource: 'user' | 'auto';
  cwd?: EnvPath;
  agent?: { adapterId: AgentId; displayName: string; model?: string; viaAlias?: { name?: string }; stili?: true };
  /** What the shell was running when it was an agent started by hand (for the record; only a `stili work` command is typed again). */
  command?: string;
}

export interface SpaceUiSnapshot {
  sidebarView?: 'files' | 'changes' | 'branches' | 'history';
  sidebarOpen?: boolean;
}

export interface WorkspaceSnapshot {
  v: 1;
  savedAt: number;
  layout: LayoutState;
  panes: PaneSnapshot[];
  ui?: SpaceUiSnapshot;
}

export interface AgentLaunchInfo {
  adapterId: AgentId;
  displayName: string;
  options: { model?: string };
}

const pickLayout = (layout: LayoutState): LayoutState => {
  const l = withoutTranscripts(layout);
  return { root: l.root, groups: l.groups, tabs: l.tabs, focused: l.focused, zoomed: l.zoomed };
};

/** A saved `stili work` command that holds nothing a shell would act on, so it can be typed again as it is. */
const STILI_WORK = /^stili work( [A-Za-z0-9_.=:\/@-]+)*$/;

/**
 * How a saved terminal comes back: as an agent resuming its last conversation, or as a shell (with a command to run in it).
 * An agent started through an alias goes back through that alias or not at all: the alias may use another account or API,
 * so opening the plain agent would send the conversation somewhere else.
 */
export function restorePlan(pane: PaneSnapshot): { kind: 'agent' } | { kind: 'shell'; submit?: string } {
  if (!pane.agent) return { kind: 'shell' };
  const alias = pane.agent.viaAlias;
  // A stili worker is started again with `stili work`, never as the plain agent. No --continue: stili hands the new session
  // its whole task itself, and several worker tabs then do not fight over the same conversation.
  if (pane.agent.stili) {
    if (alias) return alias.name && isAliasName(alias.name) ? { kind: 'shell', submit: alias.name } : { kind: 'shell' };
    const command = pane.command?.trim() ?? '';
    return { kind: 'shell', submit: STILI_WORK.test(command) ? command : 'stili work' };
  }
  if (!alias) return { kind: 'agent' };
  if (!alias.name || !isAliasName(alias.name)) return { kind: 'shell' };
  return { kind: 'shell', submit: `${alias.name} ${pane.agent.adapterId === 'codex' ? 'resume --last' : '--continue'}` };
}

/** The tabs of a workspace as they are now. Tabs of sessions that are not given (or have failed) are left out. */
export function buildSnapshot(
  layout: LayoutState,
  sessions: SessionInfo[],
  opts: { launchOf?: (id: string) => AgentLaunchInfo | undefined; ui?: SpaceUiSnapshot; now?: number } = {}
): WorkspaceSnapshot {
  const panes: PaneSnapshot[] = [];
  for (const s of sessions) {
    if (s.state === 'failed') continue;
    const launch = s.kind === 'agent' ? opts.launchOf?.(s.id) : undefined;
    if (s.kind === 'agent' && !launch && !s.agentId) continue;
    panes.push({
      id: s.id,
      profileId: s.profileId,
      kind: s.kind,
      title: s.title,
      titleSource: s.titleSource,
      ...(s.cwd ? { cwd: s.cwd } : {}),
      ...(s.kind === 'agent'
        ? { agent: { adapterId: launch?.adapterId ?? s.agentId!, displayName: launch?.displayName ?? AGENT_META[s.agentId!].name, ...(launch?.options.model ? { model: launch.options.model } : {}) } }
        : {}),
      // an agent started by hand in a shell tab comes back like one started from the button: resuming its last conversation
      ...(s.kind === 'shell' && s.runningAgent
        ? {
            command: s.runningAgent.command,
            agent: {
              adapterId: s.runningAgent.agentId,
              displayName: AGENT_META[s.runningAgent.agentId].name,
              ...(s.runningAgent.viaAlias ? { viaAlias: s.runningAgent.viaAlias } : {}),
              ...(s.runningAgent.stili ? { stili: true as const } : {})
            }
          }
        : {})
    });
  }
  const known = new Set(panes.map((p) => p.id));
  let l = pickLayout(layout);
  for (const t of Object.values(l.tabs)) if (!known.has(t.sessionId)) l = closeTab(l, t.key);
  return { v: 1, savedAt: opts.now ?? Date.now(), layout: l, panes, ...(opts.ui && Object.keys(opts.ui).length ? { ui: opts.ui } : {}) };
}

/** A snapshot from storage; anything that does not look like one is ignored rather than trusted. */
export function parseSnapshot(json: string): WorkspaceSnapshot | undefined {
  try {
    const s = JSON.parse(json) as Partial<WorkspaceSnapshot> | null;
    if (!s || s.v !== 1 || !s.layout || typeof s.layout !== 'object' || !Array.isArray(s.panes)) return undefined;
    const l = s.layout;
    if (typeof l.tabs !== 'object' || l.tabs === null || typeof l.groups !== 'object' || l.groups === null) return undefined;
    const panes = s.panes.filter((p): p is PaneSnapshot => !!p && typeof p.id === 'string' && typeof p.profileId === 'string' && (p.kind === 'shell' || p.kind === 'agent'));
    return { v: 1, savedAt: typeof s.savedAt === 'number' ? s.savedAt : 0, layout: l, panes, ...(s.ui ? { ui: s.ui } : {}) };
  } catch {
    return undefined;
  }
}

/**
 * The saved grid with its tabs pointing at the sessions that were opened for them. `idMap` maps an old session id to the new one;
 * a session that could not be opened (missing id) takes its tabs with it, and the grid closes up.
 */
export function remapLayout(saved: LayoutState, idMap: Record<string, string | undefined>): LayoutState {
  const rename = new Map<string, string>();
  const tabs: Record<string, TabRef> = {};
  const lost: string[] = [];
  for (const t of Object.values(saved.tabs)) {
    const to = idMap[t.sessionId];
    if (!to) {
      tabs[t.key] = t;
      lost.push(t.key);
      continue;
    }
    const key = t.kind === 'session' ? sessionKey(to) : t.kind === 'file' ? fileKey(to, t.rel) : t.key;
    rename.set(t.key, key);
    tabs[key] = { ...t, key, sessionId: to };
  }
  const groups: Record<string, Group> = {};
  for (const g of Object.values(saved.groups)) {
    groups[g.id] = { ...g, tabs: g.tabs.map((k) => rename.get(k) ?? k), active: rename.get(g.active) ?? g.active };
  }
  let out: LayoutState = { ...saved, groups, tabs };
  for (const k of lost) out = closeTab(out, k);
  return out;
}
