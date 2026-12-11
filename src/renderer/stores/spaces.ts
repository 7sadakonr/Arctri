import { useMemo } from 'react';
import { create } from 'zustand';
import type { EnvPath } from '@shared/types/env';
import type { SessionInfo } from '@shared/types/session';
import type { Space } from '@shared/types/space';
import type { LayoutState } from '@/features/layout/model';

export type SidebarView = 'files' | 'changes' | 'branches' | 'history';
/** What the right-hand panel shows in one Space. Anything missing falls back to the window's preference. */
export interface SpaceUi {
  sidebarView?: SidebarView;
  sidebarOpen?: boolean;
}

export interface Where {
  cwd: EnvPath;
  branch?: string;
}

const UI_KEY = 'arctri.spaceUi';
const LAST_KEY = 'arctri.lastSpace';

/** Browser storage can be missing or refuse (private windows, tests): the page works without it. */
function read<T>(key: string, fallback: T): T {
  try {
    const raw = typeof localStorage === 'undefined' ? null : localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}
function write(key: string, value: unknown): void {
  try {
    if (typeof localStorage !== 'undefined') localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* a remembered choice is a convenience */
  }
}

export const lastSpaceId = (): string | undefined => read<string | undefined>(LAST_KEY, undefined);

interface SpacesState {
  spaces: Space[];
  /** The Space whose tabs the grid shows. */
  activeSpaceId: string | undefined;
  /** Where each tab lives, decided when the tab appears and never changed by `cd`. */
  sessionSpace: Record<string, string>;
  /** The grids of the Spaces that are not on screen. */
  layouts: Record<string, LayoutState>;
  /** The right-hand panel of each Space. */
  ui: Record<string, SpaceUi>;
  setSpaceUi(id: string, patch: SpaceUi): void;
  /** Where the tab in front of each workspace is now (its folder and branch), for the rail, the title bar and the window title. */
  where: Record<string, Where>;
  setWhere(id: string, w: Where): void;
  /** The dialog open over the window, with the workspace it is about. */
  dialog: { kind: 'newWorktree' | 'openWorktree'; spaceId: string } | null;
  setDialog(d: SpacesState['dialog']): void;
  /** The workspace whose name is being edited in the rail. */
  renaming: string | undefined;
  setRenaming(id: string | undefined): void;
  /** Set by `space-layouts.ts`; lets the sessions-to-layout sync ask for a switch without importing the layout store. */
  requestSwitch: ((spaceId: string, sessionId?: string) => void) | undefined;
  set(spaces: Space[]): void;
  setActive(id: string | undefined): void;
  assign(sessionId: string, spaceId: string): void;
  setLayout(spaceId: string, l: LayoutState): void;
  dropLayout(spaceId: string): void;
}

export const useSpaces = create<SpacesState>()((set) => ({
  spaces: [],
  activeSpaceId: undefined,
  sessionSpace: {},
  layouts: {},
  ui: read<Record<string, SpaceUi>>(UI_KEY, {}),
  setSpaceUi: (id, patch) =>
    set((s) => {
      const ui = { ...s.ui, [id]: { ...s.ui[id], ...patch } };
      write(UI_KEY, ui);
      return { ui };
    }),
  dialog: null,
  setDialog: (dialog) => set({ dialog }),
  renaming: undefined,
  setRenaming: (renaming) => set({ renaming }),
  where: {},
  setWhere: (id, w) =>
    set((s) => {
      const cur = s.where[id];
      return cur && cur.cwd.path === w.cwd.path && cur.cwd.env === w.cwd.env && cur.branch === w.branch ? s : { where: { ...s.where, [id]: w } };
    }),
  requestSwitch: undefined,
  set: (spaces) =>
    set((s) => ({
      spaces,
      activeSpaceId: s.activeSpaceId && spaces.some((x) => x.id === s.activeSpaceId) ? s.activeSpaceId : undefined
    })),
  setActive: (activeSpaceId) => {
    if (activeSpaceId) write(LAST_KEY, activeSpaceId);
    set({ activeSpaceId });
  },
  assign: (sessionId, spaceId) => set((s) => (s.sessionSpace[sessionId] === spaceId ? s : { sessionSpace: { ...s.sessionSpace, [sessionId]: spaceId } })),
  setLayout: (spaceId, l) => set((s) => ({ layouts: { ...s.layouts, [spaceId]: l } })),
  dropLayout: (spaceId) =>
    set((s) => {
      const { [spaceId]: _gone, ...layouts } = s.layouts;
      return { layouts };
    })
}));

const sep = (p: string): string => (p.includes('\\') && !p.includes('/') ? '\\' : '/');
const trimEnd = (p: string): string => p.replace(/[\\/]+$/, '');

/** The Space whose folder contains `cwd` (the deepest one; worktrees sit beside their project, never inside it). */
export function spaceForCwd(spaces: Space[], cwd: EnvPath | undefined): Space | undefined {
  if (!cwd) return undefined;
  let best: Space | undefined;
  let bestLen = -1;
  for (const s of spaces) {
    if (s.path.env !== cwd.env || (s.path.env === 'wsl' && cwd.env === 'wsl' && s.path.distro !== cwd.distro)) continue;
    const root = trimEnd(s.path.path);
    if ((cwd.path === root || cwd.path.startsWith(root + sep(root))) && root.length > bestLen) {
      best = s;
      bestLen = root.length;
    }
  }
  return best;
}

/** Which Space a tab that has just appeared belongs to. */
export function placeSession(info: SessionInfo): string | undefined {
  const s = useSpaces.getState();
  const known = s.sessionSpace[info.id];
  if (known && s.spaces.some((x) => x.id === known)) return known;
  if (info.spaceId && s.spaces.some((x) => x.id === info.spaceId)) return info.spaceId;
  const listed = s.spaces.find((x) => x.sessionIds.includes(info.id));
  if (listed) return listed.id;
  return spaceForCwd(s.spaces, info.cwd)?.id ?? s.activeSpaceId;
}

export const spaceById = (id: string | undefined): Space | undefined => (id ? useSpaces.getState().spaces.find((s) => s.id === id) : undefined);

const lastFolder = (p: string): string => p.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || p;

/**
 * What a workspace shows: the folder its tab is in now (name, path and branch), like a pane's folder in a terminal multiplexer. A name the
 * person typed stays, and so does the name of a worktree (its folder was chosen for it); the path and the branch still follow.
 */
export function spaceLabel(space: Space, where?: Where): { name: string; path: string; branch: string } {
  const follows = !space.customName && space.kind === 'project' && !!where;
  return {
    name: follows ? lastFolder(where!.cwd.path) : space.name,
    path: where?.cwd.path ?? space.path.path,
    branch: where?.branch ?? space.branch
  };
}

/**
 * The names the rail shows, one per workspace. Two that would read the same ("proj" twice: a folder opened twice) get a number after the
 * first, oldest first. Only what is shown changes; the stored names are left alone.
 */
export function uniqueNames(spaces: Space[], where: Record<string, Where | undefined>): Map<string, string> {
  const out = new Map<string, string>();
  const used = new Set<string>();
  for (const s of [...spaces].sort((a, b) => a.createdAt - b.createdAt)) {
    const name = spaceLabel(s, where[s.id]).name;
    let shown = name;
    for (let n = 2; used.has(shown.toLowerCase()); n++) shown = `${name} ${n}`;
    used.add(shown.toLowerCase());
    out.set(s.id, shown);
  }
  return out;
}

/** How many colours the rail has (`--ad-space-1` … `--ad-space-8` in the stylesheet). */
export const SPACE_COLORS = 8;

const hash = (s: string): number => {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 16777619);
  return h >>> 0;
};

/**
 * A colour (1-based) for each workspace. It comes from the folder, so it is the same after a restart; when an older workspace already
 * has it, the next free one is taken, so no two look alike until the colours run out.
 */
export function spaceColors(spaces: Space[]): Map<string, number> {
  const out = new Map<string, number>();
  const taken = new Set<number>();
  for (const s of [...spaces].sort((a, b) => a.createdAt - b.createdAt)) {
    if (taken.size === SPACE_COLORS) taken.clear();
    let c = hash(s.path.path) % SPACE_COLORS;
    while (taken.has(c)) c = (c + 1) % SPACE_COLORS;
    taken.add(c);
    out.set(s.id, c + 1);
  }
  return out;
}

/** React side of `uniqueNames`. */
export function useSpaceNames(): Map<string, string> {
  const spaces = useSpaces((s) => s.spaces);
  const where = useSpaces((s) => s.where);
  return useMemo(() => uniqueNames(spaces, where), [spaces, where]);
}
