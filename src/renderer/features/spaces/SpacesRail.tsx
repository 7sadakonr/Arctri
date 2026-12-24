import { Bot, ChevronRight, Clock, Copy, Folder, FolderOpen, GitBranch, GitBranchPlus, GitMerge, PanelLeftClose, Pencil, Plus, Settings, SquareKanban, Trash2, X } from 'lucide-react';
import { Fragment, useEffect, useMemo, useRef, useState } from 'react';
import { isStiliWorktree } from '@shared/stili';
import type { Space } from '@shared/types/space';
import { api } from '@/lib/api';
import { cn } from '@/lib/cn';
import { useT } from '@/lib/i18n';
import { kbd } from '@/lib/platform';
import { useAgentStatus } from '@/stores/agent-status';
import { useAgentTeams } from '@/stores/agent-teams';
import { useLayout } from '@/stores/layout';
import { useSessions } from '@/stores/sessions';
import { spaceColors, spaceLabel, useSpaceNames, useSpaces } from '@/stores/spaces';
import { useStili } from '@/stores/stili';
import { useUi } from '@/stores/ui';
import { openBoard, openCard, startWorker } from '../stili/actions';
import { CardMenu } from '../stili/CardMenu';
import { cardDetails, cardsFor, withCards } from '../stili/model';
import { Dot } from './Dot';
import { NewWorkspaceMenu } from './NewWorkspaceMenu';
import { useRecentFolders } from './useRecentFolders';
import { AgentLogo } from '../agents/AgentLogo';
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuShortcut, ContextMenuTrigger } from '@/components/ui/context-menu';
import { closeSpaceOnly, discardSpace, duplicateSpace, mergeSpace, newSpace, openRecent, toggleRail, newWorktreeFrom, openWorktreeOf, railTree, selectSpace } from './actions';
import { agentRows, bySpaceTree, spaceFoldKey, fiveState, formatElapsed, spaceFive, type FiveState } from './priority';

const GROUPS: FiveState[] = ['blocked', 'done', 'working', 'idle', 'unknown'];

/**
 * A small square with the first letter of the name, in the workspace's own colour: solid for the one in front, a faint wash for
 * the others. The colours keep clear of the green, amber and red of the status dots.
 */
function Avatar({ name, active, color }: { name: string; active: boolean; color: string }) {
  return (
    <span
      aria-hidden
      data-testid="space-avatar"
      className="flex h-[22px] w-[22px] shrink-0 items-center justify-center rounded-md text-[12px] font-semibold"
      style={active ? { background: color, color: 'var(--ad-bg)' } : { background: `color-mix(in srgb, ${color} 16%, transparent)`, color }}
    >
      {[...name][0]?.toUpperCase() ?? '?'}
    </span>
  );
}

/** The column at the left: the workspaces, one per folder, and below them the agents that are running. */
export function SpacesRail() {
  const t = useT();
  const spaces = useSpaces((s) => s.spaces);
  const activeSpaceId = useSpaces((s) => s.activeSpaceId);
  const sessionSpace = useSpaces((s) => s.sessionSpace);
  const order = useSessions((s) => s.order);
  const infos = useSessions((s) => s.infos);
  const activeId = useSessions((s) => s.activeId);
  const status = useAgentStatus((s) => s.byId);
  const teams = useAgentTeams((s) => s.byId);
  const width = useUi((s) => s.prefs.spacesRailWidth);
  const [dragWidth, setDragWidth] = useState<number | null>(null);
  const renaming = useSpaces((s) => s.renaming);
  const setRenaming = useSpaces((s) => s.setRenaming);
  const [recent, setRecent] = useState(false);
  // the line between the workspaces and the agents is dragged to share the height; the heading folds the agents away
  const agentsPref = useUi((s) => s.prefs.spacesRailAgents);
  const [dragAgents, setDragAgents] = useState<number | null>(null);
  const [agentsOpen, setAgentsOpen] = useState(true);
  const agentsRef = useRef<HTMLDivElement>(null);
  // folded state: groups ('idle') and folders ('space:<spaceId>', the same in every group); kept in the component only, so it resets on restart
  const [folded, setFolded] = useState<Set<string>>(() => new Set());
  const toggleFold = (key: string) => setFolded((prev) => { const next = new Set(prev); if (next.has(key)) next.delete(key); else next.add(key); return next; });
  const [now, setNow] = useState(() => Date.now());

  const snapshot = useStili((s) => s.snapshot);
  const rows = useMemo(
    () => withCards(agentRows({ order, infos, status, spaceOf: (id) => sessionSpace[id] }), cardsFor(snapshot, spaces), status, infos),
    [order, infos, status, sessionSpace, snapshot, spaces]
  );
  // the clock of a working agent ticks every second, and only while one works
  const anyWorking = rows.some((r) => fiveState(r.state, r.unread) === 'working');
  useEffect(() => {
    if (!anyWorking) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [anyWorking]);
  const names = useSpaceNames();
  const colors = useMemo(() => spaceColors(spaces), [spaces]);
  const recentList = useRecentFolders(5);
  const listRef = useRef<HTMLDivElement>(null);
  const list = useMemo(() => railTree(spaces), [spaces]);
  const treeIds = useMemo(() => list.map((x) => ({ id: x.space.id, depth: x.depth })), [list]);

  const save = (patch: { spacesRailWidth?: number; spacesRailAgents?: number }) => void api.prefs.set(patch).then((p) => useUi.getState().setPrefs(p), () => undefined);
  const w = dragWidth ?? width;
  const share = dragAgents ?? agentsPref;
  const clampShare = (n: number) => Math.round(Math.min(75, Math.max(15, n)));
  // grouped by state, as the person scans them: blocked, done, working, idle; the clock button lists them by recency instead
  const byFive = (f: FiveState) => rows.filter((r) => fiveState(r.state, r.unread) === f);
  const groups = recent
    ? [{ five: undefined as FiveState | undefined, rows: [...rows].sort((a, b) => b.since - a.since) }]
    : GROUPS.map((f) => ({ five: f as FiveState | undefined, rows: byFive(f) })).filter((g) => g.rows.length > 0);

  return (
    <aside data-testid="spaces-rail" style={{ width: w }} className="relative flex shrink-0 flex-col border-r border-border bg-bg text-[13px]">
      <div
        role="separator"
        aria-orientation="vertical"
        className="absolute inset-y-0 -right-1 z-10 w-2 cursor-col-resize hover:bg-accent/30"
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          setDragWidth(w);
        }}
        onPointerMove={(e) => {
          if (dragWidth === null) return;
          const left = e.currentTarget.parentElement!.getBoundingClientRect().left;
          setDragWidth(Math.round(Math.min(400, Math.max(180, e.clientX - left))));
        }}
        onPointerUp={() => {
          if (dragWidth !== null && dragWidth !== width) save({ spacesRailWidth: dragWidth });
          setDragWidth(null);
        }}
        onDoubleClick={() => save({ spacesRailWidth: 220 })}
      />
      <div className="flex shrink-0 items-center justify-between px-4 pb-2 pt-4 text-fg-muted">
        <span className="text-[14px]">{t('spaces.title')}</span>
        <NewWorkspaceMenu />
      </div>
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <div
            ref={listRef}
            className="min-h-[96px] flex-1 overflow-y-auto px-2"
            role="list"
            data-testid="space-list"
            onKeyDown={(e) => {
              // arrows move between the rows; the row itself handles Enter, F2 and Delete
              if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
              const rowsEl = [...(listRef.current?.querySelectorAll<HTMLElement>('[data-testid="space-row"]') ?? [])];
              const at = rowsEl.indexOf(document.activeElement as HTMLElement);
              if (at < 0) return;
              e.preventDefault();
              rowsEl[Math.max(0, Math.min(rowsEl.length - 1, at + (e.key === 'ArrowDown' ? 1 : -1)))]?.focus();
            }}
          >
            {list.map(({ space, depth }) => (
              <SpaceRow
                key={space.id}
                space={space}
                depth={depth}
                color={`var(--ad-space-${colors.get(space.id) ?? 1})`}
                five={spaceFive(rows, space.id)}
                active={space.id === activeSpaceId}
                tabStop={space.id === (activeSpaceId ?? list[0]?.space.id)}
                renaming={renaming === space.id}
                onRename={(on) => setRenaming(on ? space.id : undefined)}
              />
            ))}
            {list.length === 0 && (
              <div className="flex flex-col items-start gap-3 px-2 py-3" data-testid="space-list-empty">
                <p className="text-[12px] leading-snug text-fg-muted">{t('spaces.listEmpty')}</p>
                <button type="button" className="flex items-center gap-1.5 rounded-md border border-border px-2.5 py-1.5 text-fg outline-none hover:bg-hover focus-visible:ring-1 focus-visible:ring-accent" onClick={() => void newSpace()}>
                  <FolderOpen size={14} /> {t('spaces.openFolder')}
                </button>
              </div>
            )}
          </div>
        </ContextMenuTrigger>
        <ContextMenuContent onCloseAutoFocus={(e) => e.preventDefault()}>
          <ContextMenuItem onSelect={() => void newSpace()}><Plus size={14} className="text-fg-muted" /> {t('spaces.menu.new')}</ContextMenuItem>
          {recentList.length > 0 && (
            <>
              <ContextMenuSeparator />
              <div className="px-2 py-1 text-[11px] text-fg-muted">{t('spaces.recent')}</div>
              {recentList.map((r) => (
                <ContextMenuItem key={`${r.project.env}:${r.project.distro ?? ''}:${r.project.path}`} onSelect={() => void openRecent(r.project)} title={r.project.path}>
                  <span className="min-w-0 flex-1">
                    <span className="block truncate font-medium">{r.name}</span>
                    <span className="block truncate text-[11px] text-fg-muted">{r.path}</span>
                  </span>
                  {r.open && <span className="shrink-0 text-[11px] text-fg-muted">{t('spaces.opened')}</span>}
                </ContextMenuItem>
              ))}
            </>
          )}
          <ContextMenuSeparator />
          <ContextMenuItem onSelect={() => toggleRail()}><PanelLeftClose size={14} className="text-fg-muted" /> {t('spaces.menu.hide')}</ContextMenuItem>
          <ContextMenuItem onSelect={() => setTimeout(() => useUi.getState().openSettings(true), 0)}><Settings size={14} className="text-fg-muted" /> {t('spaces.menu.settings')}</ContextMenuItem>
        </ContextMenuContent>
      </ContextMenu>
      <div
        role="separator"
        aria-orientation="horizontal"
        aria-label={t('spaces.resizeAgents')}
        aria-valuenow={share}
        aria-valuemin={15}
        aria-valuemax={75}
        tabIndex={0}
        data-testid="agents-resize"
        className="relative z-10 h-px shrink-0 bg-border outline-none after:absolute after:inset-x-0 after:-inset-y-1 after:cursor-row-resize hover:bg-accent focus-visible:bg-accent"
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          setDragAgents(share);
        }}
        onPointerMove={(e) => {
          const list = agentsRef.current;
          if (dragAgents === null || !list) return;
          // the list ends where the settings row begins; what lies between the line and the list is the heading
          const at = list.getBoundingClientRect();
          const head = at.top - e.currentTarget.getBoundingClientRect().top;
          setDragAgents(clampShare(((at.bottom - e.clientY - head) / e.currentTarget.parentElement!.clientHeight) * 100));
        }}
        onPointerUp={() => {
          if (dragAgents !== null && dragAgents !== agentsPref) save({ spacesRailAgents: dragAgents });
          setDragAgents(null);
        }}
        onDoubleClick={() => save({ spacesRailAgents: 40 })}
        onKeyDown={(e) => {
          if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
          e.preventDefault();
          save({ spacesRailAgents: clampShare(share + (e.key === 'ArrowUp' ? 5 : -5)) });
        }}
      />
      <div className="flex shrink-0 items-center justify-between px-4 pb-1 pt-4 text-fg-muted">
        <button type="button" data-testid="agents-fold" aria-expanded={agentsOpen} className="flex items-center gap-1.5 rounded outline-none hover:text-fg focus-visible:ring-1 focus-visible:ring-accent" onClick={() => setAgentsOpen((v) => !v)}>
          <ChevronRight size={12} className={cn('shrink-0 transition-transform', agentsOpen && 'rotate-90')} />
          <span className="text-[14px]">{t('spaces.agents')}</span>
          {!agentsOpen && rows.length > 0 && <span className="text-[12px] tabular-nums">{rows.length}</span>}
          {!agentsOpen && rows.some((r) => fiveState(r.state, r.unread) === 'blocked') && <Dot five="blocked" />}
        </button>
        <button
          type="button"
          aria-pressed={recent}
          aria-label={t('spaces.sortRecent')}
          title={t('spaces.sortRecent')}
          className={cn('rounded p-1 outline-none hover:bg-hover hover:text-fg focus-visible:ring-1 focus-visible:ring-accent', recent && 'text-fg')}
          onClick={() => setRecent((v) => !v)}
        >
          <Clock size={16} />
        </button>
      </div>
      <div ref={agentsRef} data-testid="agents-list" style={{ maxHeight: `${share}%` }} className={cn('min-h-[48px] shrink-0 overflow-y-auto px-2 pb-2', !agentsOpen && 'hidden')} role="list">
        {rows.length === 0 && <p className="px-2 py-1 text-[12px] text-fg-muted">{t('spaces.noAgents')}</p>}
        {groups.map((g) => (
          <div key={g.five ?? 'recent'} className="mb-1">
            {g.five && (
              <button
                type="button"
                data-testid="agent-group"
                aria-expanded={!folded.has(g.five)}
                aria-label={t(folded.has(g.five) ? 'spaces.folder.expand' : 'spaces.folder.collapse')}
                onClick={() => toggleFold(g.five!)}
                className="flex w-full items-center gap-1 rounded-md px-2 pb-1 pt-2 text-left text-[13px] text-fg-muted outline-none hover:text-fg focus-visible:ring-1 focus-visible:ring-accent"
              >
                <ChevronRight size={12} className={cn('shrink-0 transition-transform', !folded.has(g.five) && 'rotate-90')} />
                {t(`spaces.five.${g.five}` as 'spaces.five.idle')} <span className="ml-1">{g.rows.length}</span>
              </button>
            )}
            {!(g.five && folded.has(g.five)) && <div className={cn(g.five && 'ml-[14px] border-l border-border pl-3')}>
            {(g.five ? bySpaceTree(g.rows, treeIds) : [{ spaceId: undefined, depth: 0, ancestors: [] as string[], rows: g.rows, allRows: g.rows }]).filter((c) => !(g.five && c.ancestors.some((a) => folded.has(spaceFoldKey(a))))).map((c) => (
              <div key={c.spaceId ?? 'all'} data-depth={c.depth} className={cn(c.depth > 0 && 'ml-3 border-l border-border')}>
                {g.five && c.spaceId && (
                  <button
                    type="button"
                    data-testid="agent-space"
                    aria-expanded={!folded.has(spaceFoldKey(c.spaceId))}
                    aria-label={t(folded.has(spaceFoldKey(c.spaceId)) ? 'spaces.folder.expand' : 'spaces.folder.collapse')}
                    onClick={() => toggleFold(spaceFoldKey(c.spaceId!))}
                    className="flex w-full items-center gap-1.5 rounded-md px-1.5 py-1 text-left text-[12px] text-fg-muted outline-none hover:bg-hover hover:text-fg focus-visible:ring-1 focus-visible:ring-accent"
                  >
                    <ChevronRight size={12} className={cn('shrink-0 transition-transform', !folded.has(spaceFoldKey(c.spaceId)) && 'rotate-90')} />
                    {c.depth > 0 ? <GitBranch size={13} className="shrink-0" style={{ color: `var(--ad-space-${colors.get(c.spaceId) ?? 1})` }} /> : <Folder size={13} className="shrink-0" />}
                    <span className="min-w-0 flex-1 truncate">{names.get(c.spaceId) ?? '—'}</span>
                    {folded.has(spaceFoldKey(c.spaceId)) && (
                      <>
                        {c.allRows.some((r) => r.sessionId === activeId || fiveState(r.state, r.unread) === 'blocked') && <Dot five={c.allRows.some((r) => fiveState(r.state, r.unread) === 'blocked') ? 'blocked' : g.five} />}
                        <span className="shrink-0 tabular-nums">{c.allRows.length}</span>
                      </>
                    )}
                  </button>
                )}
                {!(g.five && c.spaceId && folded.has(spaceFoldKey(c.spaceId))) && c.rows.map((r) => {
              const five = fiveState(r.state, r.unread);
              const card = r.card;
              const ownRow = r.sessionId.startsWith('stili:');
              const row = (
                <button
                  type="button"
                  role="listitem"
                  data-testid="space-agent"
                  title={card ? cardDetails(card, t(`stili.status.${card.status}` as 'stili.status.running')) : `${r.title} · ${r.agent} · ${t(`spaces.five.${five}` as 'spaces.five.idle')}${r.message ? ` · ${r.message}` : ''}`}
                  data-card={card?.key}
                  onClick={() => (ownRow ? void openCard(card!, r.spaceId!) : useSessions.getState().setActive(r.sessionId))}
                  className={cn('flex w-full items-center gap-2 rounded-md py-1.5 pr-2 text-left hover:bg-hover', g.five ? 'pl-[26px]' : 'pl-2.5', r.sessionId === activeId && 'bg-hover')}
                >
                  <AgentLogo agent={r.agentId} size={14} />
                  <span className="min-w-0 flex-1">
                    <span data-testid="agent-title" className="block truncate text-[13px] font-medium text-fg">{r.title}</span>
                    {!g.five && r.spaceId && <span className="block truncate text-[11px] text-fg-muted">{names.get(r.spaceId) ?? '—'}</span>}
                    {r.message && <span data-testid="agent-message" className="block truncate text-[11px] text-fg-muted">{r.message}</span>}
                  </span>
                  {(card || infos[r.sessionId]?.runningAgent?.stili) && (
                    <span className="shrink-0 rounded border border-border px-1 text-[11px] text-fg-muted">{card?.key ?? 'stili'}</span>
                  )}
                  {five === 'working' && r.turnSince > 0 && <span data-testid="agent-elapsed" className="shrink-0 text-[12px] tabular-nums text-fg-muted">{formatElapsed(now - r.turnSince)}</span>}
                  <Dot five={five} />
                </button>
              );
              return (
                <Fragment key={r.sessionId}>
                {card ? <CardMenu card={card} spaceId={r.spaceId!}>{row}</CardMenu> : row}
                {(card ? [] : (teams[r.sessionId] ?? [])).map((m) => (
                  <button
                    key={`${r.sessionId}:${m.id ?? m.name}`}
                    type="button"
                    role="listitem"
                    data-testid="agent-teammate"
                    title={m.kind ? `${m.name} · ${m.kind}` : m.name}
                    onClick={() => {
                      useSessions.getState().setActive(r.sessionId); // brings its Space (and the lead's tab) to the front first
                      if (m.id) useLayout.getState().openTranscript({ sessionId: r.sessionId, agentId: m.id, title: m.name });
                    }}
                    className={cn('flex w-full items-center gap-2 rounded-lg py-1 pr-2.5 text-left text-[12px] text-fg-muted hover:bg-hover', g.five ? 'pl-12' : 'pl-7')}
                  >
                    <span className="min-w-0 flex-1 truncate">{m.name}</span>
                    {m.kind && <span className="shrink-0">{m.kind}</span>}
                  </button>
                ))}
                </Fragment>
              );
            })}
              </div>
            ))}
            </div>}
          </div>
        ))}
      </div>
      <button
        type="button"
        data-testid="space-settings"
        className="flex shrink-0 items-center gap-2.5 border-t border-border px-4 py-3 text-fg-muted hover:bg-hover hover:text-fg"
        onClick={() => useUi.getState().openSettings(true)}
      >
        <Settings size={16} /> {t('spaces.settingsLabel')}
      </button>
    </aside>
  );
}

function SpaceRow({ space, depth, color, five, active, tabStop, renaming, onRename }: {
  space: Space; depth: number; color: string; five: FiveState | undefined; active: boolean; tabStop: boolean; renaming: boolean; onRename: (on: boolean) => void;
}) {
  const t = useT();
  const label = spaceLabel(space, useSpaces((s) => s.where[space.id]));
  const shown = useSpaceNames().get(space.id) ?? label.name;
  const git = space.kind === 'worktree' || !!label.branch;
  // stili owns its worktrees: it commits, merges and removes them itself
  const ofStili = isStiliWorktree(space.path.path);
  const stili = useStili((s) => s.snapshot.state !== 'absent') && git && space.path.env === 'local';
  const rowRef = useRef<HTMLDivElement>(null);
  const wasRenaming = useRef(false);
  useEffect(() => {
    // after a rename the focus goes back to the row, so the keyboard carries on from there
    if (wasRenaming.current && !renaming) rowRef.current?.focus();
    wasRenaming.current = renaming;
  }, [renaming]);
  // (a dialog opened in the same moment as the menu closes would leave the page unclickable: Radix restores pointer events for the menu last)
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div
          ref={rowRef}
          role="listitem"
          tabIndex={tabStop ? 0 : -1}
          data-testid="space-row"
          data-space={space.name}
          data-active={active}
          title={[label.path, label.branch].filter(Boolean).join(' · ')}
          style={{ marginLeft: depth * 16 }}
          className={cn('flex cursor-default items-center gap-2.5 rounded-lg px-2.5 py-2 outline-none hover:bg-hover focus-visible:ring-1 focus-visible:ring-accent', active && 'bg-hover')}
          onClick={() => !renaming && void selectSpace(space)}
          onDoubleClick={() => onRename(true)}
          onContextMenu={(e) => e.stopPropagation()}
          onKeyDown={(e) => {
            if (e.target !== e.currentTarget) return;
            if (e.key === 'Enter') void selectSpace(space);
            else if (e.key === 'F2') onRename(true);
            else if (e.key === 'Delete' || e.key === 'Backspace') void closeSpaceOnly(space);
            else return;
            // handled here: F2 would otherwise also rename the tab (the window's own shortcut for it)
            e.preventDefault();
            e.stopPropagation();
          }}
        >
          {depth > 0 ? <GitBranch size={16} className="shrink-0" style={{ color }} /> : <Avatar name={shown} active={active} color={color} />}
          <span className="min-w-0 flex-1">
            {renaming ? (
              <RenameInput space={space} current={label.name} onDone={() => onRename(false)} />
            ) : (
              <span className="block truncate font-medium text-fg">{shown}</span>
            )}
            {space.state === 'failed' && <span className="block truncate text-[12px] text-danger" title={space.error}>{t('spaces.failedShort')}</span>}
          </span>
          {five && <Dot five={five} />}
        </div>
      </ContextMenuTrigger>
      <ContextMenuContent onCloseAutoFocus={(e) => e.preventDefault()}>
        <ContextMenuItem onSelect={() => setTimeout(() => onRename(true), 0)}>
          <Pencil size={14} className="text-fg-muted" /> {t('spaces.menu.rename')} <ContextMenuShortcut>{kbd('Shift+F2')}</ContextMenuShortcut>
        </ContextMenuItem>
        {space.kind === 'project' && (
          <ContextMenuItem onSelect={() => void duplicateSpace(space)}><Copy size={14} className="text-fg-muted" /> {t('spaces.menu.duplicate')}</ContextMenuItem>
        )}
        {git && (
          <>
            <ContextMenuItem onSelect={() => setTimeout(() => newWorktreeFrom(space), 0)}><GitBranchPlus size={14} className="text-fg-muted" /> {t('spaces.menu.newWorktree')}</ContextMenuItem>
            <ContextMenuItem onSelect={() => setTimeout(() => openWorktreeOf(space), 0)}><GitBranch size={14} className="text-fg-muted" /> {t('spaces.menu.openWorktree')}</ContextMenuItem>
          </>
        )}
        {stili && (
          <>
            <ContextMenuSeparator />
            {!ofStili && (
              <ContextMenuItem onSelect={() => void startWorker(space)}><Bot size={14} className="text-fg-muted" /> {t('stili.menu.worker')}</ContextMenuItem>
            )}
            <ContextMenuItem onSelect={() => void openBoard(space)}><SquareKanban size={14} className="text-fg-muted" /> {t('stili.openBoard')}</ContextMenuItem>
          </>
        )}
        <ContextMenuSeparator />
        {!ofStili && space.kind === 'worktree' && space.state === 'ready' && space.baseBranch && (
          <ContextMenuItem onSelect={() => void mergeSpace(space)}><GitMerge size={14} className="text-fg-muted" /> {t('spaces.menu.merge', { branch: space.baseBranch })}</ContextMenuItem>
        )}
        <ContextMenuItem onSelect={() => void closeSpaceOnly(space)}><X size={14} className="text-fg-muted" /> {t('spaces.menu.close')}</ContextMenuItem>
        {!ofStili && space.kind === 'worktree' && (
          <ContextMenuItem className="text-danger" onSelect={() => void discardSpace(space)}><Trash2 size={14} /> {t('spaces.discard')}</ContextMenuItem>
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
}

function RenameInput({ space, current, onDone }: { space: Space; current: string; onDone: () => void }) {
  const ref = useRef<HTMLInputElement>(null);
  const [value, setValue] = useState(current);
  const shownAt = useRef(Date.now());
  useEffect(() => {
    ref.current?.select();
  }, []);
  const commit = () => {
    const name = value.trim();
    if (name && name !== current) void api.spaces.rename(space.id, name);
    onDone();
  };
  return (
    <input
      ref={ref}
      value={value}
      maxLength={60}
      aria-label="Name"
      className="w-full rounded border border-accent bg-bg px-1 font-medium text-fg outline-none"
      onChange={(e) => setValue(e.target.value)}
      onClick={(e) => e.stopPropagation()}
      onBlur={() => {
        // a terminal opening in the workspace that this click selected takes the focus a moment later: that is not the end of the edit
        if (Date.now() - shownAt.current < 800) setTimeout(() => ref.current?.focus(), 0);
        else commit();
      }}
      onKeyDown={(e) => {
        if (e.key === 'Enter') commit();
        if (e.key === 'Escape') onDone();
      }}
    />
  );
}
