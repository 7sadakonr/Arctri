import type { MessageKey } from '@shared/i18n';
import type { SessionInfo } from '@shared/types/session';
import { api } from '@/lib/api';
import { BRANCH_QUICK_SWITCH_EVENT } from '@/lib/branch-events';
import { isMac, kbd } from '@/lib/platform';
import { stepZoom } from '@/lib/zoom';
import { useBlocks } from '@/stores/blocks';
import { useLayout } from '@/stores/layout';
import { useSessions } from '@/stores/sessions';
import { setSidebar } from '@/stores/sidebar-state';
import { spaceById, useSpaces } from '@/stores/spaces';
import { useStili } from '@/stores/stili';
import { useUpdate } from '@/stores/update';
import { useUi } from '@/stores/ui';
import { TOGGLE_RICH_EVENT } from '../features/agents/AgentBar';
import { closeActiveTab, splitActive } from '../features/layout/actions';
import { openSimilarTab, pickAndOpenProject, restartSession } from '../features/launcher/actions';
import { toggleSidebar } from '../features/sidebar/toggle';
import { isStiliWorktree } from '@shared/stili';
import { newSpace, stepSpace, tabsOf, toggleRail } from '../features/spaces/actions';
import { reopenClosedWorkspace } from '../features/spaces/restore';
import { openBoard, startWorker } from '../features/stili/actions';
import { matchKey, type PlatformKeys } from './keys';

export interface CommandCtx {
  activeId: string | undefined;
  info: SessionInfo | undefined;
  hasTab: boolean;
  hasFolder: boolean;
  /** The tab shows command blocks (clearing them makes sense). */
  blockMode: boolean;
  /** The tab runs an agent. */
  agentTab: boolean;
}

export function commandCtx(): CommandCtx {
  const s = useSessions.getState();
  const info = s.activeId ? s.infos[s.activeId] : undefined;
  return {
    activeId: s.activeId,
    info,
    hasTab: !!info,
    hasFolder: !!info?.cwd,
    blockMode: !!info && info.kind === 'shell' && info.presentation === 'blocks' && info.integration === 'active',
    agentTab: !!info && (info.kind === 'agent' || !!info.runningAgent)
  };
}

/**
 * One command, three ways in: the menu bar, the keyboard and the command palette. They all read this list,
 * so a title, a shortcut or an enabled-state is written once.
 */
export interface Command {
  id: string;
  title: MessageKey | (() => MessageKey);
  /** Extra words the palette also searches. */
  keywords?: string;
  /** The shortcut as it is shown (Windows spelling; `kbd` adapts it to the platform). */
  shortcut?: string;
  /** What the keyboard handler listens for. */
  keys?: PlatformKeys | PlatformKeys[];
  when?: (c: CommandCtx) => boolean;
  run: (c: CommandCtx) => void;
  /** Left out of the palette (the go-to-tab-N family, which the "Switch Tab" list replaces). */
  hidden?: boolean;
}

const NEEDS_TAB = (c: CommandCtx) => c.hasTab;

/** The next tab in the focused group (Ctrl+Tab), files and sidebars included. */
function step(dir: 1 | -1): void {
  useLayout.getState().stepTab(dir);
}

function showSidebar(view: 'changes' | 'branches'): void {
  setSidebar({ view, open: true });
}

export const OPEN_PALETTE_EVENT = 'arctri:open-palette';

/** The tabs of the workspace in front, in the order they were opened (all of them while there is no workspace). */
function frontTabs(): string[] {
  const space = useSpaces.getState().activeSpaceId;
  return space ? tabsOf(space) : useSessions.getState().order;
}

/** The workspace in front, when stili can be used with it. */
function stiliSpace() {
  if (useStili.getState().snapshot.state === 'absent') return undefined;
  const space = spaceById(useSpaces.getState().activeSpaceId);
  return space?.path.env === 'local' ? space : undefined;
}

/** The same, when a worker can be started there: a repository that is not one of stili's own worktrees. */
function workerSpace() {
  const space = stiliSpace();
  if (!space || isStiliWorktree(space.path.path)) return undefined;
  const branch = useSpaces.getState().where[space.id]?.branch ?? space.branch;
  return space.kind === 'worktree' || branch ? space : undefined;
}

const gotoTab = (n: number): Command => ({
  id: `tab.goto${n}`,
  title: 'menu.gotoTab',
  hidden: true,
  keys: { key: String(n), mod: true },
  when: () => !!frontTabs()[n - 1],
  run: () => {
    const id = frontTabs()[n - 1];
    if (id) useSessions.getState().setActive(id);
  }
});

export const COMMANDS: Command[] = [
  { id: 'palette.open', title: 'cmd.palette', shortcut: 'Ctrl+Shift+P', keys: { key: 'p', mod: true, shift: true }, run: () => window.dispatchEvent(new Event(OPEN_PALETTE_EVENT)), hidden: true },
  {
    id: 'tab.new', title: 'menu.newTerminal', keywords: 'create shell tab', shortcut: 'Ctrl+Shift+T',
    keys: { mac: { key: 't', mod: true }, other: { key: 't', mod: true, shift: true } }, run: () => void openSimilarTab()
  },
  {
    id: 'tab.close', title: 'menu.closeTab', shortcut: 'Ctrl+Shift+W', when: NEEDS_TAB,
    keys: { mac: { key: 'w', mod: true }, other: { key: 'w', mod: true, shift: true } },
    run: () => closeActiveTab()
  },
  { id: 'tab.next', title: 'menu.nextTab', shortcut: 'Ctrl+Tab', keys: { key: 'tab', ctrl: true }, when: NEEDS_TAB, run: () => step(1) },
  { id: 'tab.prev', title: 'menu.prevTab', shortcut: 'Ctrl+Shift+Tab', keys: { key: 'tab', ctrl: true, shift: true }, when: NEEDS_TAB, run: () => step(-1) },
  {
    id: 'tab.rename', title: 'menu.renameTab', shortcut: 'F2', keys: { key: 'f2' }, when: NEEDS_TAB,
    run: () => window.dispatchEvent(new Event('arctri:rename-tab'))
  },
  {
    id: 'tab.pin', title: 'cmd.pinTab', keywords: 'unpin keep', when: NEEDS_TAB,
    run: (c) => c.activeId && useSessions.getState().togglePin(c.activeId)
  },
  { id: 'tab.find', title: 'cmd.findSession', keywords: 'switch tab search session agent', run: () => window.dispatchEvent(new CustomEvent(OPEN_PALETTE_EVENT, { detail: 'tabs' })) },
  { id: 'pane.splitRight', title: 'cmd.splitRight', keywords: 'pane group split side', when: NEEDS_TAB, run: () => void splitActive('right') },
  { id: 'pane.splitDown', title: 'cmd.splitDown', keywords: 'pane group split below', when: NEEDS_TAB, run: () => void splitActive('bottom') },
  { id: 'pane.focusNext', title: 'cmd.focusNextPane', keywords: 'pane group', when: () => Object.keys(useLayout.getState().groups).length > 1, run: () => useLayout.getState().stepFocus(1) },
  { id: 'pane.focusPrev', title: 'cmd.focusPrevPane', keywords: 'pane group', when: () => Object.keys(useLayout.getState().groups).length > 1, run: () => useLayout.getState().stepFocus(-1) },
  { id: 'pane.zoom', title: 'cmd.zoomPane', keywords: 'pane group maximize fullscreen', when: NEEDS_TAB, run: () => useLayout.getState().zoom() },
  { id: 'app.openFolder', title: 'menu.openFolder', shortcut: 'Ctrl+K Ctrl+O', keywords: 'project', run: () => void pickAndOpenProject() },
  { id: 'app.clone', title: 'menu.clone', keywords: 'git repository', run: () => useUi.getState().setCloneOpen(true) },
  { id: 'app.quitAll', title: 'cmd.app.quitAll', keywords: 'exit stop background terminals daemon', run: () => void api.app.quitAll() },
  { id: 'app.settings', title: 'menu.settings', keywords: 'preferences options', shortcut: 'Ctrl+,', keys: { key: ',', mod: true }, run: () => useUi.getState().openSettings(true) },
  { id: 'space.new', title: 'cmd.space.new', keywords: 'worktree branch agent parallel', shortcut: 'Ctrl+Shift+N', keys: { key: 'n', mod: true, shift: true }, run: () => void newSpace() },
  { id: 'space.reopenClosed', title: 'cmd.space.reopenClosed', keywords: 'restore undo close workspace', run: () => void reopenClosedWorkspace() },
  { id: 'space.toggleRail', title: 'cmd.space.toggleRail', keywords: 'spaces column agents', shortcut: 'Ctrl+Shift+B', keys: { key: 'b', mod: true, shift: true }, run: () => toggleRail() },
  {
    id: 'space.rename', title: 'cmd.space.rename', shortcut: 'Shift+F2', keys: { key: 'f2', shift: true }, when: () => !!useSpaces.getState().activeSpaceId,
    run: () => useSpaces.getState().setRenaming(useSpaces.getState().activeSpaceId)
  },
  { id: 'space.next', title: 'cmd.space.next', shortcut: 'Ctrl+Alt+Down', keys: { key: 'arrowdown', ctrl: true, alt: true }, run: () => stepSpace(1) },
  { id: 'space.prev', title: 'cmd.space.prev', shortcut: 'Ctrl+Alt+Up', keys: { key: 'arrowup', ctrl: true, alt: true }, run: () => stepSpace(-1) },
  {
    id: 'stili.worker', title: 'cmd.stili.worker', keywords: 'stili agent card board', when: () => !!workerSpace(),
    run: () => {
      const space = workerSpace();
      if (space) void startWorker(space);
    }
  },
  { id: 'stili.board', title: 'cmd.stili.board', keywords: 'stili kanban tasks cards', when: () => !!stiliSpace(), run: () => void openBoard(stiliSpace()) },
  { id: 'view.sidebar', title: 'menu.filesPanel', shortcut: 'Ctrl+Shift+E', keys: { key: 'e', mod: true, shift: true }, run: () => toggleSidebar() },
  { id: 'changes.open', title: 'cmd.openChanges', keywords: 'git diff modified', when: (c) => c.hasFolder, run: () => showSidebar('changes') },
  {
    id: 'branch.switch', title: 'cmd.switchBranch', keywords: 'git checkout', when: (c) => c.hasFolder,
    run: () => {
      showSidebar('branches');
      requestAnimationFrame(() => window.dispatchEvent(new Event(BRANCH_QUICK_SWITCH_EVENT)));
    }
  },
  {
    id: 'view.zoomIn', title: 'menu.zoomIn', shortcut: 'Ctrl+=',
    keys: [{ key: '=', mod: true, anyShift: true }, { key: '+', mod: true, anyShift: true }], run: () => void stepZoom(1)
  },
  { id: 'view.zoomOut', title: 'menu.zoomOut', shortcut: 'Ctrl+-', keys: { key: '-', mod: true, anyShift: true }, run: () => void stepZoom(-1) },
  { id: 'view.zoomReset', title: 'menu.zoomReset', shortcut: 'Ctrl+0', keys: { key: '0', mod: true, anyShift: true }, run: () => void stepZoom(0) },
  {
    id: 'terminal.clear', title: 'menu.clearTerminal', shortcut: 'Ctrl+L', when: (c) => c.blockMode,
    run: (c) => c.activeId && useBlocks.getState().drop(c.activeId)
  },
  { id: 'terminal.restart', title: 'menu.restart', when: NEEDS_TAB, run: (c) => c.info && void restartSession(c.info) },
  {
    id: 'terminal.showFolder', title: () => (isMac ? 'menu.showFolderMac' : 'menu.showFolder'), when: (c) => c.hasFolder,
    run: (c) => c.activeId && void api.app.openPath(c.activeId)
  },
  {
    id: 'agent.richInput', title: 'cmd.richInput', shortcut: 'Ctrl+G', keys: { key: 'g', ctrl: true }, when: (c) => c.agentTab,
    run: () => window.dispatchEvent(new Event(TOGGLE_RICH_EVENT))
  },
  { id: 'help.shortcuts', title: 'menu.shortcuts', run: () => useUi.getState().setHelpDialog('shortcuts') },
  {
    id: 'help.checkUpdates', title: 'menu.checkUpdates',
    run: () => {
      useUpdate.getState().openDialog(true);
      void api.update.check();
    }
  },
  { id: 'help.about', title: 'menu.about', run: () => useUi.getState().setHelpDialog('about') },
  ...[1, 2, 3, 4, 5, 6, 7, 8, 9].map(gotoTab)
];

export const commandById = (id: string): Command => COMMANDS.find((c) => c.id === id)!;
export const commandTitle = (c: Command): MessageKey => (typeof c.title === 'function' ? c.title() : c.title);
export const commandShortcut = (c: Command): string | undefined => (c.shortcut ? kbd(c.shortcut) : undefined);
export const isEnabled = (c: Command, ctx: CommandCtx): boolean => !c.when || c.when(ctx);

/** The command a key press stands for, if it is enabled right now. */
export function commandForKey(e: KeyboardEvent, ctx = commandCtx()): Command | undefined {
  return COMMANDS.find((c) => c.keys && matchKey(e, c.keys, isMac) && isEnabled(c, ctx));
}

export function runCommand(c: Command): void {
  const ctx = commandCtx();
  if (!isEnabled(c, ctx)) return;
  c.run(ctx);
}
