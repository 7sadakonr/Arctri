import { useEffect } from 'react';
import { useGitSyncStore } from '@/stores/git-sync';
import { lastSpaceId, uniqueNames, useSpaces } from '@/stores/spaces';
import { adoptSession, claimSession, spaceForOpening } from '@/stores/space-layouts';
import { SpacesRail } from './features/spaces/SpacesRail';
import { restoreWorkspaces } from './features/spaces/restore';
import { startWorkspaceSaving } from '@/stores/workspace-persist';
import { EmptySpace } from './features/spaces/EmptySpace';
import { RailHandle } from './features/spaces/RailHandle';
import { NewWorktreeDialog } from './features/spaces/NewWorktreeDialog';
import { OpenWorktreeDialog } from './features/spaces/OpenWorktreeDialog';
import { refreshChanges } from '@/features/agents/useChanges';
import { TooltipProvider } from '@/components/ui/tooltip';
import { api } from '@/lib/api';
import { useSessions } from '@/stores/sessions';
import { useStili } from '@/stores/stili';
import { useUi } from '@/stores/ui';
import { tNow } from '@/lib/i18n';
import { warnAgentStarted } from '@/features/launcher/preWork';
import { QuitConfirmDialog } from '@/features/quit/QuitConfirmDialog';
import { PreWorkCheckDialog } from '@/features/launcher/PreWorkCheckDialog';
import { useAgentStatus } from '@/stores/agent-status';
import { useAgentTeams } from '@/stores/agent-teams';
import { forgetNotified, notifyFromAgent, notifyStatus } from '@/features/attention/notify';
import { defaultProfile, openShell, rememberProject, wasClosedHere } from '@/features/launcher/actions';
import { refreshAgents } from '@/features/launcher/NewTabMenu';
import { SettingsDialog } from '@/features/settings/SettingsDialog';
import { TitleBar } from '@/features/titlebar/TitleBar';
import { HelpDialogs } from '@/features/titlebar/HelpDialogs';
import { CloneDialog } from '@/features/launcher/CloneDialog';
import { SessionSkeleton } from '@/features/terminal/SessionSkeleton';
import { Workspace } from '@/features/layout/Workspace';
import { SidebarDock } from '@/features/sidebar/SidebarDock';
import { useReportUnsaved } from '@/features/layout/useReportUnsaved';
import { useLayout } from '@/stores/layout';
import { allHosts, peekHost, screenText } from '@/features/terminal/xterm-host';
import { TERMINAL_FONT } from '@/features/terminal/theme';
import { WelcomeScreen } from '@/features/welcome/WelcomeScreen';
import { isHomeFolder, pushRecent, toRecent } from '@/features/welcome/recent';
import { Toasts } from '@/features/toasts/Toasts';
import { UpdateDialog } from '@/features/update/UpdateDialog';
import { useUpdate } from '@/stores/update';
import { commandForKey, runCommand } from '@/commands/registry';
import { CommandPalette } from '@/features/palette/CommandPalette';

async function bootstrap(): Promise<void> {
  const ui = useUi.getState();
  const [prefs, profiles0, diag] = await Promise.all([api.prefs.get(), api.profiles.list(false), api.app.diagnostics()]);
  const profiles = profiles0;
  ui.setPrefs(prefs);
  ui.setProfiles(profiles.profiles, profiles.wsl, profiles.defaultProfileId);
  const build = Number(String(diag['os'] ?? '').split('.')[2]);
  if (Number.isFinite(build) && build > 0) ui.setWindowsBuild(build);
  if (diag['e2e']) {
    (window as unknown as Record<string, unknown>)['__arctriTest'] = {
      screen: (id?: string) => screenText(id ?? useSessions.getState().activeId ?? ''),
      activeId: () => useSessions.getState().activeId,
      sessions: () => Object.values(useSessions.getState().infos),
      setPrefs: (p: import('@shared/prefs').Prefs) => useUi.getState().setPrefs(p),
      spaces: () => JSON.parse(JSON.stringify({ active: useSpaces.getState().activeSpaceId, sessionSpace: useSpaces.getState().sessionSpace, shelved: Object.fromEntries(Object.entries(useSpaces.getState().layouts).map(([k, l]) => [k, Object.keys(l.tabs)])), spaces: useSpaces.getState().spaces.map((x) => ({ id: x.id, name: x.name, kind: x.kind, path: x.path.path, sessionIds: x.sessionIds })) })),
      layout: () => JSON.parse(JSON.stringify({ root: useLayout.getState().root, groups: useLayout.getState().groups, tabs: useLayout.getState().tabs, focused: useLayout.getState().focused, zoomed: useLayout.getState().zoomed }))
    };
  }

  // Spaces come first: a tab is placed by the folder it is in
  try {
    useSpaces.getState().set(await api.spaces.list());
  } catch {
    /* the rail starts empty */
  }
  // the workspaces that exist are on the recent list too (they were opened before that list followed every way of opening one)
  for (const sp of useSpaces.getState().spaces) if (sp.kind === 'project' && !prefs.recentProjects.some((r) => r.path === sp.path.path && r.env === sp.path.env)) void rememberProject(sp.path);
  // Sessions that outlived a page reload (development) come back first.
  const live = await api.sessions.list();
  for (const info of live) {
    // a terminal the background process kept knows its workspace; otherwise the folder it is in decides
    const known = info.spaceId ? useSpaces.getState().spaces.find((s) => s.id === info.spaceId) : undefined;
    const space = known ?? (await spaceForOpening(info.cwd));
    claimSession(info.id, space);
    useSessions.getState().upsert(info);
  }
  if (live.length > 0) {
    // the saved arrangement goes over the terminals that are still running (the same ids, so nothing is opened again)
    try {
      await restoreWorkspaces(new Set(live.map((i) => i.id)));
    } catch (err) {
      console.error('restoring workspaces failed', err);
    }
    return void startWorkspaceSaving();
  }

  // The tabs of each workspace come back (in their folders); saving starts only after, so an empty window never overwrites them.
  try {
    await restoreWorkspaces();
  } catch (err) {
    console.error('restoring workspaces failed', err);
  }
  startWorkspaceSaving();

  // The folders of the last run's tabs also go to the recent list on the welcome page.
  const savedTabs = await api.sessions.saved();
  let recent = prefs.recentProjects;
  for (const saved of [...savedTabs].reverse()) {
    if (saved.cwd && !isHomeFolder(saved.cwd.path)) recent = pushRecent(recent, toRecent(saved.cwd));
  }
  if (recent !== prefs.recentProjects) {
    try {
      useUi.getState().setPrefs(await api.prefs.set({ recentProjects: recent }));
    } catch {
      /* the list is a convenience */
    }
  }
  // The welcome page is shown instead of a terminal nobody asked for.
  // The e2e suite still starts with one tab (ARCTRI_E2E_WELCOME keeps the welcome page for its own test).
  if (diag['e2e'] && !diag['welcome'] && useSessions.getState().order.length === 0) {
    // The suite is written for PowerShell; it must not depend on which shell the machine's Windows Terminal starts.
    const ps = useUi.getState().profiles;
    await openShell(ps.find((p) => p.id === 'pwsh') ?? ps.find((p) => p.id === 'powershell') ?? defaultProfile());
  }
  void api.profiles.list(false, true).then((r) => useUi.getState().setProfiles(r.profiles, r.wsl, r.defaultProfileId));
  void refreshAgents(false);
}

export function App() {
  const order = useSessions((s) => s.order);
  const railOpen = useUi((s) => s.prefs.spacesRailOpen);
  const hasSpaces = useSpaces((s) => s.spaces.length > 0);
  const liveTabs = useLayout((s) => Object.keys(s.tabs).length);
  const activeId = useSessions((s) => s.activeId);
  const booting = useSessions((s) => !s.booted || s.pendingOpen > 0);
  const prefs = useUi((s) => s.prefs);

  useEffect(() => {
    const offChanged = api.sessions.onChanged((info) => {
      if (wasClosedHere(info.id)) return;
      const startedAgent = !!info.runningAgent && !useSessions.getState().infos[info.id]?.runningAgent;
      useSessions.getState().upsert(info);
      void adoptSession(info);
      if (startedAgent) void warnAgentStarted(info.id);
      const h = peekHost(info.id);
      if (h) {
        h.update(info);
        if (info.state === 'exited') h.tracker.closed();
      }
    });
    const offClosed = api.sessions.onClosed((id) => {
      forgetNotified(id);
      useAgentTeams.getState().set(id, []);
      useAgentTeams.getState().setTasks(id, []);
      useSessions.getState().remove(id);
      useGitSyncStore.getState().forget(id);
    });
    const offFocus = api.sessions.onFocusRequested((id) => {
      if (useSessions.getState().infos[id]) useSessions.getState().setActive(id);
    });
    const offStatus = api.agentStatus.onChanged(({ id, status }) => {
      const prev = useAgentStatus.getState().byId[id];
      useAgentStatus.getState().set(id, status);
      if (status) notifyStatus(prev, status);
    });
    const offNotify = api.agentStatus.onNotifyRequest(notifyFromAgent);
    const offTeam = api.agentStatus.onTeam(({ sessionId, members }) => useAgentTeams.getState().set(sessionId, members));
    const offTasks = api.agentStatus.onTasks(({ sessionId, tasks }) => useAgentTeams.getState().setTasks(sessionId, tasks));
    // an agent reads another agent: the main process asks what that tab shows
    const offScreen = api.screen.onRequest(({ requestId, sessionId, lines }) => {
      if (!peekHost(sessionId)) return void api.screen.reply(requestId, null);
      const all = screenText(sessionId).split('\n').map((l) => l.replace(/\s+$/, ''));
      while (all.length && all[all.length - 1] === '') all.pop();
      void api.screen.reply(requestId, all.slice(-Math.max(1, lines)).join('\n'));
    });
    const offSpaces = api.spaces.onChanged((list) => useSpaces.getState().set(list));
    void api.spaces.list().then((l) => useSpaces.getState().set(l), () => undefined);
    const offStili = api.stili.onChanged((s) => useStili.getState().set(s));
    void api.stili.get().then((s) => useStili.getState().set(s), () => undefined);
    const offUpdate = api.update.onStatus((s) => useUpdate.getState().setStatus(s));
    void api.update.getStatus().then((s) => useUpdate.getState().setStatus(s), () => undefined);
    const offSync = api.gitSync.onChanged(({ sessionIds, snapshot }) => useGitSyncStore.getState().set(sessionIds, snapshot));
    const offRepo = api.gitSync.onRepoChanged(({ sessionIds, reason }) => {
      useGitSyncStore.getState().bump(sessionIds, reason === 'head' || reason === 'branch');
      for (const id of sessionIds) refreshChanges(id);
      if (reason === 'local' || reason === 'update' || reason === 'refs') return;
      // the branch or its commits moved outside Arctri: say so where it could matter, and touch nothing
      const snap = useGitSyncStore.getState().bySession[sessionIds[0] ?? ''];
      if (snap?.activeAgent || snap?.agentUnknown) useUi.getState().toast(tNow('sync.externalAgent'));
      else if (snap?.unsavedInArctri.length) useUi.getState().toast(tNow('sync.externalChange'));
    });
    void api.agentStatus.list().then((l) => useAgentStatus.getState().reset(l), () => undefined);
    // the main process marks the front tab's news as read, but only while this window is the one being looked at
    const reportActive = () => void api.agentStatus.active(useSessions.getState().activeId ?? null);
    window.addEventListener('focus', reportActive);
    void bootstrap().finally(() => useSessions.getState().setBooted());
    return () => {
      offStatus();
      offNotify();
      offTeam();
      offTasks();
      offSpaces();
      offStili();
      offScreen();
      offUpdate();
      offSync();
      offRepo();
      window.removeEventListener('focus', reportActive);
      offChanged();
      offClosed();
      offFocus();
    };
  }, []);

  useReportUnsaved();
  const spaceCount = useSpaces((s) => s.spaces.length);
  const activeSpace = useSpaces((s) => s.activeSpaceId);
  useEffect(() => {
    // workspaces come back with the app; the one used last is the one in front (else the first)
    if (activeSpace || spaceCount === 0) return;
    // tabs on screen that no workspace holds yet (the first terminal of a fresh window) are about to join one: leave them be
    if (Object.keys(useLayout.getState().tabs).length > 0) return;
    const { spaces } = useSpaces.getState();
    const last = lastSpaceId();
    const pick = spaces.find((x) => x.id === last) ?? spaces[0];
    if (pick) useSpaces.getState().requestSwitch?.(pick.id);
  }, [activeSpace, spaceCount]);
  const titleSpace = useSpaces((s) => {
    const sp = s.spaces.find((x) => x.id === s.activeSpaceId);
    return sp ? uniqueNames(s.spaces, s.where).get(sp.id) : undefined;
  });
  useEffect(() => {
    document.title = titleSpace ? `${titleSpace} — Arctri` : 'Arctri';
  }, [titleSpace]);

  useEffect(() => {
    void api.agentStatus.active(activeId ?? null);
  }, [activeId]);

  useEffect(() => {
    const root = document.documentElement;
    root.dataset['theme'] = prefs.theme;
    root.style.setProperty('--ad-term-size', `${prefs.fontSize}px`);
    root.style.setProperty('--ad-term-font', TERMINAL_FONT);
    root.style.setProperty('--ad-caret-shape', prefs.cursorStyle === 'bar' ? 'auto' : prefs.cursorStyle === 'underline' ? 'underscore' : 'block');
    root.lang = navigator.language.startsWith('th') && prefs.language === 'auto' ? 'th' : prefs.language === 'th' ? 'th' : 'en';
    for (const h of allHosts()) h.applyPrefs(prefs.fontSize, prefs.theme === 'dark', prefs.cursorStyle);
  }, [prefs.theme, prefs.fontSize, prefs.language, prefs.cursorStyle]);

  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      // every app shortcut is a command in the registry: the menus and the palette run the same ones
      const c = commandForKey(e);
      if (!c) return;
      e.preventDefault();
      runCommand(c);
    };
    window.addEventListener('keydown', h);
    return () => window.removeEventListener('keydown', h);
  }, []);

  return (
    <TooltipProvider>
      <div className="flex h-full flex-col bg-bg pt-9 text-fg">
        <TitleBar />
        <main className="relative min-h-0 flex-1">
          <div className="flex h-full min-h-0">
            {(hasSpaces || order.length > 0) && (railOpen ? <SpacesRail /> : <RailHandle />)}
            <div className="relative h-full min-h-0 min-w-0 flex-1">
              {order.length > 0 && liveTabs > 0 ? (
                <div className="flex h-full min-h-0">
                  <div className="min-w-0 flex-1">
                    <Workspace />
                  </div>
                  <SidebarDock />
                </div>
              ) : booting ? (
                <SessionSkeleton />
              ) : hasSpaces ? (
                // a workspace with no tab left (or none yet) stays: the welcome page is for a window with no workspace at all
                <EmptySpace />
              ) : (
                <WelcomeScreen />
              )}
            </div>
          </div>
        </main>
      </div>
      <SettingsDialog />
      <NewWorktreeDialog />
      <OpenWorktreeDialog />
      <PreWorkCheckDialog />
      <QuitConfirmDialog />
      <CloneDialog />
      <HelpDialogs />
      <UpdateDialog />
      <CommandPalette />
      <Toasts />
    </TooltipProvider>
  );
}

