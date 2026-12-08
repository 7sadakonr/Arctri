import type { SessionInfo } from '@shared/types/session';
import { api } from '@/lib/api';
import type { LayoutState } from '@/features/layout/model';
import { buildSnapshot } from '@/features/layout/snapshot';
import { agentLaunchOf } from '@/features/launcher/actions';
import { packBlocks } from '@/features/blocks/persist';
import { useBlocks } from './blocks';
import { useLayout } from './layout';
import { useSessions } from './sessions';
import { useSpaces } from './spaces';

const SAVE_DELAY_MS = 1000;

/** Nothing is saved until the saved workspaces have been brought back: an empty window must not overwrite them. */
let enabled = false;
let timer: ReturnType<typeof setTimeout> | undefined;
const lastSent = new Map<string, string>();
const lastBlocks = new Map<string, string>();
/** The list each terminal's history was last packed from: an unchanged list is not turned into text again. */
const packedFrom = new Map<string, unknown>();

const liveGrid = (): LayoutState => {
  const l = useLayout.getState();
  return { root: l.root, groups: l.groups, tabs: l.tabs, focused: l.focused, zoomed: l.zoomed };
};

/** The snapshot of every workspace whose tabs this window knows (a workspace never shown yet keeps what was saved). */
export function collectSnapshots(): Record<string, string> {
  const sp = useSpaces.getState();
  const ss = useSessions.getState();
  const out: Record<string, string> = {};
  for (const space of sp.spaces) {
    const layout = space.id === sp.activeSpaceId ? liveGrid() : sp.layouts[space.id];
    if (!layout) continue;
    const sessions = ss.order.map((id) => ss.infos[id]).filter((i): i is SessionInfo => !!i && sp.sessionSpace[i.id] === space.id);
    const launchOf = (id: string) => {
      const l = agentLaunchOf(id);
      return l ? { adapterId: l.adapterId, displayName: l.displayName, options: { ...(l.options.model ? { model: l.options.model } : {}) } } : undefined;
    };
    // `savedAt` changes every time; leave it out of the comparison below by building it after
    out[space.id] = JSON.stringify(buildSnapshot(layout, sessions, { launchOf, ui: sp.ui[space.id], now: 0 }));
  }
  return out;
}

function flush(): void {
  timer = undefined;
  if (!enabled) return;
  const now = collectSnapshots();
  const changed: Record<string, string> = {};
  for (const [id, json] of Object.entries(now)) {
    if (lastSent.get(id) === json) continue;
    lastSent.set(id, json);
    changed[id] = json.replace('"savedAt":0', `"savedAt":${Date.now()}`);
  }
  if (Object.keys(changed).length > 0) api.workspace.save(changed);
  // the command history of each terminal (only what changed)
  const blocks: Record<string, string> = {};
  const live = useSessions.getState().infos;
  for (const [id, list] of Object.entries(useBlocks.getState().blocks)) {
    if (!live[id] || list.length === 0 || packedFrom.get(id) === list) continue;
    packedFrom.set(id, list);
    const json = packBlocks(list);
    if (lastBlocks.get(id) === json) continue;
    lastBlocks.set(id, json);
    blocks[id] = json;
  }
  if (Object.keys(blocks).length > 0) api.workspace.saveBlocks(blocks);
}

function schedule(): void {
  if (!enabled || timer) return;
  timer = setTimeout(flush, SAVE_DELAY_MS);
}

/** Saving starts (and the first state is written) once the workspaces have been restored. */
export function startWorkspaceSaving(): void {
  if (enabled) return;
  enabled = true;
  useLayout.subscribe(schedule);
  useSessions.subscribe(schedule);
  useBlocks.subscribe(schedule);
  useSpaces.subscribe((s, prev) => {
    schedule();
    // a project the person closed goes to the "closed" list with its last snapshot (not worktrees: they are deleted, not closed)
    if (s.spaces.length < prev.spaces.length) {
      for (const gone of prev.spaces) {
        if (gone.kind === 'project' && !s.spaces.some((x) => x.id === gone.id)) {
          lastSent.delete(gone.id);
          void api.workspace.close(gone.id, gone.name, gone.path).catch(() => undefined);
        }
      }
    }
  });
  const now = (): void => {
    if (timer) clearTimeout(timer);
    flush();
  };
  window.addEventListener('pagehide', now);
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') now();
  });
  schedule();
}
