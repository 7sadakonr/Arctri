import { spawn } from 'node:child_process';
import { app, BrowserWindow, shell } from 'electron';
import { writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import Store from 'electron-store';
import { envKeyOf, sameEnv } from '@shared/types/env';
import type { RepoSpaceSettings } from '@shared/types/space';
import { appOrigins, approveQuit, confirmEndRunning, createMainWindow } from './window';
import { PortHub, registerIpc, sendInfo } from './ipc/register';
import { FileWatcher } from './files/watcher';
import { GitSyncService } from './git/sync-service';
import { openDb } from './persistence/db';
import { HistoryRepo } from './persistence/history-repo';
import { PrefsStore } from './persistence/prefs';
import { migrateLegacyUserData } from './persistence/migrate-legacy';
import { SessionRepo } from './persistence/session-repo';
import { openUiDb, WorkspaceRepo } from './persistence/workspace-repo';
import { WorkerPtyBackend } from './pty/pty-worker-backend';
import { connectToDaemon } from './daemon/supervisor';
import { DAEMON_FLAG, runDaemon } from './daemon/daemon-main';
import { shouldLaunchUi } from './daemon/reopen';
import type { DaemonServer } from './daemon/daemon-server';

import type { DaemonClient } from './daemon/daemon-client';
import type { SessionInfo } from '@shared/types/session';
import { SessionManager } from './pty/session-manager';
import type { WslDistro } from '@shared/types/wsl';
import { ProfileRegistry } from './shell/registry';
import { WslManager } from './wsl/wsl-manager';
import { AgentManager } from './agents/agent-manager';
import { AgentStatusService } from './agents/status-service';
import { TeamWatcher } from './agents/teams';
import { gateFolder } from '@shared/agents/task-gate';
import { buildShellStatusEnv } from './agents/status/shell-env';
import { antigravityHooksStatus } from './agents/antigravity-hooks';
import type { EnvironmentRef } from '@shared/types/env';
import { CompletionEngine } from './completion/engine';
import { EnvironmentQueryService } from './env-query/service';
import { installAppMenu } from './app-menu';
import { hookScript, pluginDir, pluginMarketplaceDir, setResourcesDir } from './paths';
import { AgentSkillsService } from './agents/agent-skills-service';
import { logger } from './logger';
import { createUpdateService } from './update/create';
import { runUpdateSmoke } from './update/smoke';
import { mark, timing } from './timing';
import { SpaceRepo } from './spaces/space-repo';
import { SpaceService, repoKey } from './spaces/space-service';
import { SpaceMcpServer } from './spaces/mcp/server';
import { runGh } from './spaces/gh';
import { ScreenReader } from './spaces/screen-reader';
import { StiliService } from './stili/stili-service';

// Tests run with an isolated profile so they never touch (or lock) the real one. So does a development run (`npm run dev`):
// the single-instance lock, the database and the preferences all live in the profile folder, and sharing it with an installed
// Arctri would make whichever starts second quit at once.
const customProfile = !!process.env['ARCTRI_USER_DATA'] || !app.isPackaged;
if (process.env['ARCTRI_USER_DATA']) app.setPath('userData', process.env['ARCTRI_USER_DATA']);
else if (!app.isPackaged) {
  // `npm run dev` typed in a Space's terminal: a profile of its own, so it neither fights the one already running for the single-instance lock nor shares its tabs and database
  const space = (process.env['ARCTRI_SPACE'] ?? '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40);
  app.setPath('userData', `${app.getPath('userData')}-dev${space ? `-${space}` : ''}`);
}

const INSTALL_SKILLS_FLAG = '--install-agent-skills';

if (process.argv.includes(DAEMON_FLAG)) {
  // The background copy of the app: no window, no Dock icon, no single-instance lock (the app itself holds it). Its own Chromium
  // profile keeps it from touching the app's.
  app.setPath('userData', join(app.getPath('userData'), 'daemon-profile'));
  app.dock?.hide();
  app.on('window-all-closed', () => undefined);
  // macOS counts this copy as "Arctri is running", so a click on the app's icon (or Spotlight, or Launchpad) comes here once the window
  // is gone: it brings the window forward when there is one, and starts one when there is not.
  const startedAt = Date.now();
  let held: DaemonServer | undefined;
  let lastLaunch: number | undefined;
  const wake = (): void => {
    if (!held) return;
    if (held.hasClient) return held.focusClient();
    if (!shouldLaunchUi({ hasClient: false, msSinceStart: Date.now() - startedAt, msSinceLastLaunch: lastLaunch === undefined ? undefined : Date.now() - lastLaunch })) return;
    lastLaunch = Date.now();
    // started directly (not through LaunchServices, which would hand the click back to this process)
    spawn(process.execPath, app.isPackaged ? [] : [app.getAppPath()], { detached: true, stdio: 'ignore', env: { ...process.env, ARCTRI_OPENED_BY_DAEMON: '1' } }).unref();
  };
  app.on('activate', wake);
  app.on('did-become-active', wake);
  void app.whenReady().then(async () => {
    held = await runDaemon((code) => app.exit(code));
  });
} else if (process.argv.includes(INSTALL_SKILLS_FLAG)) {
  // Run by the installer right after it copies the app: puts Arctri's commands in the agents found on this computer, prints how each
  // one ended as JSON, and leaves. No window, no single-instance lock; the profile is the app's own, so Settings shows the same state.
  app.dock?.hide();
  app.on('window-all-closed', () => undefined);
  void app.whenReady().then(async () => {
    const timer = setTimeout(() => app.exit(1), 150_000);
    try {
      if (app.isPackaged) setResourcesDir(process.resourcesPath);
      const store = new Store<{ prefs: unknown }>({ name: 'preferences' });
      const prefs = new PrefsStore({ get: () => store.get('prefs'), set: (v) => store.set('prefs', v) });
      const service = new AgentSkillsService({
        marketplaceDir: pluginMarketplaceDir,
        override: (who) => prefs.get().agentPaths[AgentManager.overrideKey(who === 'claude' ? 'claude-code' : who, { kind: 'local' })],
        prefs, log: (m, extra) => logger.info(m, extra)
      });
      process.stdout.write(`${JSON.stringify(await service.installForInstaller())}\n`);
      clearTimeout(timer);
      app.exit(0);
    } catch (e) {
      logger.warn('installer skills step failed', e);
      app.exit(1);
    }
  });
} else if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  void start();
}

async function runSmoke(sessions: SessionManager, registry: ProfileRegistry, outFile: string): Promise<void> {
  const deadline = Date.now() + 90_000;
  let result: Record<string, unknown> = { ok: false, reason: 'timeout' };
  let started = false;
  while (Date.now() < deadline) {
    // A fresh profile has no tabs to restore and the window shows the welcome page, so there is no shell to wait for: open one.
    if (!started && Date.now() > deadline - 85_000 && sessions.list().length === 0) {
      started = true;
      const all = (await registry.refresh(false)).profiles;
      const profile = all.find((p) => p.id === 'pwsh') ?? all.find((p) => p.id === 'local:zsh') ?? all.find((p) => !p.id.startsWith('wsl:'));
      if (profile) {
        await sessions.create({ profileId: profile.id, kind: 'shell', cols: 100, rows: 30, presentation: 'blocks' }).catch((e) => logger.error('smoke shell failed', e));
      }
    }
    const s = sessions.list().find((x) => x.integration === 'active' && x.phase === 'editing');
    if (s) {
      const native: Record<string, unknown> = {};
      try {
        const Database = (await import('better-sqlite3')).default;
        const db = new Database(':memory:');
        native['sqlite'] = (db.prepare('select sqlite_version() v').get() as { v: string }).v;
        db.close();
      } catch (e) {
        native['sqliteError'] = String(e);
      }
      result = {
        ok: !native['sqliteError'],
        timingMs: { ...timing, prompt: Math.round(process.uptime() * 1000) },
        version: app.getVersion(), electron: process.versions.electron, packaged: app.isPackaged,
        profiles: registry.snapshot().profiles.map((p) => p.id),
        session: { shell: s.shell, integration: s.integration, phase: s.phase, cwd: s.cwd?.path, pid: s.pid },
        native
      };
      break;
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  if (!result['ok']) {
    // say what the app did see, so a timeout on a bare CI machine is not a blank
    result = {
      ...result,
      sessions: sessions.list().map((x) => ({ shell: x.shell, state: x.state, phase: x.phase, integration: x.integration, kind: x.kind, ...(x.exit ? { exit: x.exit } : {}) })),
      profiles: registry.snapshot().profiles.map((p) => p.id)
    };
  }
  writeFileSync(outFile, JSON.stringify(result));
  if (!result['ok']) process.exitCode = 1;
  app.quit();
}

// A bug in one corner must not take the sessions down with it; the log keeps what happened.
process.on('uncaughtException', (err) => logger.error('uncaught exception', err));
process.on('unhandledRejection', (reason) => logger.error('unhandled rejection', reason instanceof Error ? reason : { reason: String(reason) }));

async function start(): Promise<void> {
  if (app.isPackaged) setResourcesDir(process.resourcesPath);
  app.setAppUserModelId('dev.arctri.app');
  installAppMenu();
  await app.whenReady();
  mark('appReady');

  if (!customProfile) migrateLegacyUserData(app.getPath('userData'), app.getPath('appData'));
  const store = new Store<{ prefs: unknown; wslZsh: Record<string, boolean>; wslDistros: WslDistro[]; spaceSettings: Record<string, RepoSpaceSettings> }>({ name: 'preferences' });
  const prefs = new PrefsStore({ get: () => store.get('prefs'), set: (v) => store.set('prefs', v) });
  const { db, recovered } = openDb(join(app.getPath('userData'), 'arctri.db'));
  if (recovered) logger.warn('database was corrupt and has been recreated');
  const history = new HistoryRepo(db, prefs.get().historyLimit);
  const sessionRepo = new SessionRepo(db);
  const { db: uiDb, recovered: uiRecovered } = openUiDb(join(app.getPath('userData'), 'ui.db'));
  if (uiRecovered) logger.warn('ui database was corrupt and has been recreated');
  const workspaces = new WorkspaceRepo(uiDb);
  let workspacesFrozen = false;
  // The background process that holds the terminals. It is experimental and off unless Settings turns it on (ARCTRI_DAEMON=1 on Windows). A test run starts without one (ARCTRI_E2E_DAEMON=1 asks for it), and ARCTRI_NO_DAEMON=1 turns it off anywhere.
  const daemonWanted =
    (prefs.get().backgroundDaemon || process.env['ARCTRI_E2E_DAEMON'] === '1') && process.env['ARCTRI_NO_DAEMON'] !== '1' &&
    (process.platform !== 'win32' || process.env['ARCTRI_DAEMON'] === '1') &&
    (!process.env['ARCTRI_E2E'] || process.env['ARCTRI_E2E_DAEMON'] === '1') && !process.env['ARCTRI_SMOKE_OUT'];
  const daemon: DaemonClient | undefined = daemonWanted
    ? await connectToDaemon({
        userData: app.getPath('userData'), appVersion: app.getVersion(), args: app.isPackaged ? [DAEMON_FLAG] : [app.getAppPath(), DAEMON_FLAG],
        conptyBundled: prefs.get().conptyMode === 'bundled', log: (level, msg, detail) => logger[level](msg, detail),
        ...(process.env['ARCTRI_DAEMON_IDLE_MS'] ? { idleExitMs: Number(process.env['ARCTRI_DAEMON_IDLE_MS']) } : {})
      }).catch((e) => {
        logger.warn('connecting to the background process failed', { message: String(e) });
        return undefined;
      })
    : undefined;
  if (daemonWanted && !daemon) logger.warn('terminals will run inside the app this time');
  // a click on the app while its window is hidden or behind others
  daemon?.onFocus(() => {
    if (!win || win.isDestroyed()) return;
    if (win.isMinimized()) win.restore();
    win.show();
    win.focus();
  });
  const wsl = new WslManager();
  const registry = new ProfileRegistry(wsl, {
    zsh: {
      get: () => (store.get('wslZsh') as Record<string, boolean> | undefined) ?? {},
      set: (v) => store.set('wslZsh', v)
    },
    distros: {
      get: () => (store.get('wslDistros') as WslDistro[] | undefined) ?? [],
      set: (v) => store.set('wslDistros', v)
    }
  });
  mark('storesOpen');
  // Windows shells are known at once; WSL is probed in the background so it never delays the window.
  registry.startBackgroundRefresh();

  let win: BrowserWindow | undefined;
  const hub = new PortHub(() => win);

  const startupSaved = sessionRepo.load().filter((x) => x.kind === 'shell');
  const envQuery = new EnvironmentQueryService();
  const antigravityHooksInstalled = async (env: EnvironmentRef): Promise<boolean> => {
    if (env.kind === 'windows') return false;
    const script = env.kind === 'wsl' ? await wsl.toPosix(env.distro, hookScript()) : hookScript();
    if (!script) return false;
    const text = await envQuery.readAntigravityHooks(env);
    return text !== undefined && antigravityHooksStatus(text, script).enabled;
  };
  const agents = new AgentManager(wsl, registry, () => prefs.get().agentPaths, () => prefs.get().agentNormalBuffer, antigravityHooksInstalled, () => !agentSkills.loadWithTab());
  const fileWatcher = new FileWatcher((id, dirs) => {
    if (win && !win.isDestroyed()) win.webContents.send('fs:changed', { id, dirs });
  });

  const gitSyncRef: { current?: GitSyncService } = {};
  const spacesRef: { service?: SpaceService; mcp?: SpaceMcpServer } = {};
  /** Where a transcript an agent named can be read from here (a path as the agent sees it); null when it cannot be reached. */
  const transcriptFileOf = (id: string, p: string): string | null => {
    const env = sessions.get(id)?.env;
    if (!env) return null;
    return env.kind === 'wsl' ? `\\\\wsl.localhost\\${env.distro}${p.replace(/\//g, '\\')}` : env.kind === 'local' ? p : null;
  };
  const teamRef: { watcher?: TeamWatcher } = {};
  const agentStatus = new AgentStatusService({
    onSubagent: (id, sub) => teamRef.watcher?.noteSubagent(id, sub),
    onTask: (id, task) => teamRef.watcher?.noteTask(id, task),
    onRunning: (id, ids) => teamRef.watcher?.noteRunning(id, ids),
    onInterrupt: (id) => teamRef.watcher?.interrupt(id),
    root: join(app.getPath('userData'), 'agent-events'),
    log: (message, extra) => logger.info(message, extra),
    acceptsEvents: (id) => {
      const i = sessions.get(id);
      return !!i && (i.kind === 'agent' || !!i.runningAgent);
    },
    windowFocused: () => !!win && !win.isDestroyed() && win.isFocused(),
    onActivity: (id, activity) => sessions.setActivity(id, activity),
    onTopic: (id, topic) => sessions.setTopic(id, topic),
    transcriptFile: (id, p) => transcriptFileOf(id, p),
    onChanged: (status, id) => {
      if (win && !win.isDestroyed()) win.webContents.send('agentStatus:changed', { id, status });
      spacesRef.service?.onStatus(id);
      gitSyncRef.current?.agentChanged(id);
    }
  });

  const agentSkills = new AgentSkillsService({
    marketplaceDir: pluginMarketplaceDir,
    override: (who) => prefs.get().agentPaths[AgentManager.overrideKey(who === 'claude' ? 'claude-code' : who, { kind: 'local' })],
    prefs, log: (m, extra) => logger.info(m, extra)
  });

  const warmed = new Set<string>();
  const attachedAt = new Map<string, string>();
  const sessions = new SessionManager({
    log: (level, msg, detail) => logger[level](msg, detail),
    agentLaunch: async (spec, ctx) => {
      const eventsDir = agentStatus.watch(ctx.id, ctx.nonce);
      try {
        const mcp = spacesRef.mcp?.port ? { url: spacesRef.mcp.url, token: spacesRef.mcp.issue(ctx.id) } : undefined;
        const launch = await agents.launch(spec, { ...ctx, eventsDir, settingsPath: agentStatus.settingsPath(ctx.id), ...(mcp ? { mcp } : {}) });
        agentStatus.begin(ctx.id, launch.agentId, launch.statusHooks ? undefined : (launch.noHooksReason ?? 'no-hooks-cli'));
        return launch;
      } catch (e) {
        agentStatus.forget(ctx.id);
        throw e;
      }
    },
    shellStatusEnv: async (c) => {
      const eventsDir = agentStatus.watch(c.id, c.nonce);
      const env = await buildShellStatusEnv({
        env: c.env, shell: c.shell, nonce: c.nonce, eventsDir, settingsPath: agentStatus.settingsPath(c.id),
        agySettingsPath: agentStatus.agySettingsPath(c.id), keepMainScreen: prefs.get().agentNormalBuffer,
        script: hookScript(), ...(agentSkills.loadWithTab() ? { pluginDir: pluginDir() } : {}), toPosix: (d, p) => wsl.toPosix(d, p),
        ...(spacesRef.mcp?.port ? { mcp: { url: spacesRef.mcp.url, token: spacesRef.mcp.issue(c.id), file: join(dirname(agentStatus.settingsPath(c.id)), `mcp-${c.id}.json`) } } : {})
      });
      if (env) agentStatus.expectHooks(c.id);
      else {
        agentStatus.forget(c.id);
        agentStatus.noHooks(c.id, c.env.kind === 'windows' ? 'no-hooks-windows' : 'no-hooks-shell');
      }
      return env;
    },
    spaceEnv: (id) => spacesRef.service?.envFor(id) ?? {},
    extraShellEnv: (): Record<string, string> => (prefs.get().agentNormalBuffer ? { CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN: '1', ARCTRI_NO_ALT_SCREEN: '1' } : {}),
    wslBranch: (cwd) => envQuery.gitBranch({ kind: 'wsl', distro: cwd.distro }, cwd.path),
    backend: daemon ?? new WorkerPtyBackend(join(import.meta.dirname, 'pty-worker.js'), prefs.get().conptyMode === 'bundled'),
    getProfile: (id) => registry.get(id),
    toPosix: (d, p) => wsl.toPosix(d, p),
    onData: (id, chunk) => hub.send(id, chunk),
    onInfo: (info) => {
      daemon?.setMeta(info.id, info); // what the app needs to take the terminal over again
      if (info.state === 'running') mark('shellSpawned');
      if (info.integration === 'active') {
        mark('shellHello');
        // the first completion should not have to scan PATH: do it now, once per environment
        const key = info.env.kind === 'wsl' ? info.env.distro : info.env.kind;
        if (!warmed.has(key)) {
          warmed.add(key);
          void envQuery.listExecutables(info.env).catch(() => undefined);
        }
      }
      if (info.phase === 'editing') mark('shellPrompt');
      if (info.kind === 'agent' && info.agentId && (info.state === 'exited' || info.state === 'failed')) agentStatus.exited(info.id, info.agentId, info.state === 'failed' ? -1 : info.exit?.code);
      else if (info.kind === 'shell') {
        if (!info.runningAgent) agentStatus.clearSoon(info.id); // the agent typed into this tab has ended
        else {
          agentStatus.cancelClear(info.id);
          if (!agentStatus.has(info.id)) agentStatus.begin(info.id, info.runningAgent.agentId, agentStatus.noHooksReason(info.id));
        }
      }
      const here = info.cwd ? `${info.cwd.env}:${info.cwd.path}` : '';
      if (here && attachedAt.get(info.id) !== here) {
        attachedAt.set(info.id, here);
        void gitSyncRef.current?.attach(info.id);
      }
      sendInfo(win, info);
    },
    onClosed: (id) => {
      daemon?.forget(id);
      // a tab closed by hand takes its history with it; the ones ended by quitting keep theirs for next time
      if (!workspacesFrozen) workspaces.dropBlocks(id);
      hub.detach(id);
      agentStatus.forget(id);
      spacesRef.mcp?.revoke(id);
      spacesRef.service?.sessionClosed(id);
      lastAgentNotify.delete(id);
      fileWatcher.clear(id);
      attachedAt.delete(id);
      gitSyncRef.current?.detach(id);
      if (win && !win.isDestroyed()) win.webContents.send('session:closed', id);
    },
    onAgentReport: (id, agentId, report) => agentStatus.report(id, agentId, report, 'osc-7501'),
    onCommand: (c) => {
      const p = registry.get(c.profileId);
      if (!p) return;
      history.record({
        envKey: envKeyOf(p.env, p.shell), command: c.command, at: c.endedAt,
        ...(c.cwd ? { cwd: c.cwd.path } : {}), ...(c.exitCode !== undefined ? { exitCode: c.exitCode } : {})
      });
    }
  });

  const send = (channel: string, payload: unknown) => {
    if (win && !win.isDestroyed()) win.webContents.send(channel, payload);
  };
  const gitSync = new GitSyncService({
    session: (id) => {
      const i = sessions.get(id);
      return i?.cwd ? { env: i.env, cwd: i.cwd.path } : undefined;
    },
    agentActivity: (id) => {
      const i = sessions.get(id);
      if (!i || i.state === 'exited' || i.state === 'failed' || (i.kind !== 'agent' && !i.runningAgent)) return 'idle';
      const st = agentStatus.list().find((a) => a.sessionId === id)?.state;
      if (!st || st === 'unknown') return 'unknown';
      return st === 'working' || st === 'needs-approval' || st === 'starting' ? 'active' : 'idle';
    },
    emit: send,
    refreshBranch: (id) => sessions.refreshBranch(id),
    autoFetch: () => prefs.get().gitAutoFetch,
    signature: (env, cwd) => envQuery.gitSignature(env, cwd)
  });

  gitSyncRef.current = gitSync;

  // The stili task board on this machine, when there is one. An end-to-end run reads only a board it was given, never the person's own.
  const stiliOff = process.platform === 'win32' || (!!process.env['ARCTRI_E2E'] && !process.env['STILI_HOME']);
  const stili = new StiliService({
    home: stiliOff ? undefined : (process.env['STILI_HOME'] ?? join(homedir(), '.stili')),
    focused: () => !!win && !win.isDestroyed() && win.isFocused(),
    emit: (snapshot) => send('stili:changed', snapshot),
    openUrl: (url) => shell.openExternal(url),
    log: (message) => logger.info(message)
  });

  // Spaces: a git worktree + branch + agent per task, and the MCP server that lets an agent hand work to another Space.
  const spaceStore = {
    get: (repo: import('@shared/types/env').EnvPath): RepoSpaceSettings => (store.get('spaceSettings') ?? {})[repoKey(repo)] ?? {},
    set: (repo: import('@shared/types/env').EnvPath, v: RepoSpaceSettings) => store.set('spaceSettings', { ...(store.get('spaceSettings') ?? {}), [repoKey(repo)]: v })
  };
  const screens = new ScreenReader(send);
  const spaces = new SpaceService({
    store: new SpaceRepo(db),
    settings: spaceStore.get,
    sessions: {
      create: (spec) => sessions.create(spec),
      get: (id) => sessions.get(id),
      write: (id, data) => sessions.write(id, data),
      close: (id) => sessions.close(id)
    },
    statusOf: (id) => agentStatus.list().find((a) => a.sessionId === id)?.state,
    profileFor: (env, kind) => {
      const all = registry.snapshot().profiles.filter((p) => sameEnv(p.env, env));
      return (kind === 'shell' ? (all.find((p) => p.integration === 'blocks') ?? all[0]) : all[0])?.id;
    },
    lastAgent: () => [...sessions.list()].reverse().find((i) => i.kind === 'agent' && i.agentId)?.agentId ?? 'claude-code',
    onSession: (info) => hub.attach(info.id),
    emit: (list) => send('spaces:changed', list),
    notify: (message) => logger.info(message),
    alert: (id, title, body) => send('agent:notify', { sessionId: id, title, body }),
    autoMerge: () => prefs.get().autoMergeWorktrees,
    runGh,
    screenOf: async (id, lines) => (await screens.request(id, lines)) ?? sessions.recentText(id, lines)
  });
  // the teammates of Claude Code agent teams, shown under their lead
  const teamWatcher = new TeamWatcher({
    tabs: () => agentStatus.list().flatMap((a) => {
      if (!a.agentSessionId || a.agentId !== 'claude-code' || a.state === 'exited') return [];
      const agentPath = agentStatus.transcriptPathOf(a.sessionId);
      const transcript = agentPath ? transcriptFileOf(a.sessionId, agentPath) : null;
      return [{ id: a.sessionId, agentSessionId: a.agentSessionId, ...(transcript ? { transcript } : {}) }];
    }),
    onChanged: (sessionId, members) => {
      agentStatus.setTeam(sessionId, members);
      send('agent:team', { sessionId, members });
    },
    onTasks: (sessionId, tasks) => send('agent:tasks', { sessionId, tasks })
  });
  teamRef.watcher = teamWatcher;
  teamWatcher.start();
  const lastAgentNotify = new Map<string, number>();
  const spacesMcp = new SpaceMcpServer({
    service: spaces,
    taskGate: (_id, dir) => {
      const gates = prefs.get().taskGates;
      const folder = gateFolder(gates, dir);
      return folder ? gates[folder]! : '';
    },
    cwdOf: (id) => sessions.get(id)?.cwd,
    statusOf: (id) => agentStatus.list().find((a) => a.sessionId === id)?.state,
    report: (id, report) => {
      const info = sessions.get(id);
      const agentId = info?.kind === 'agent' ? info.agentId : info?.runningAgent?.agentId;
      if (!agentId) return false;
      agentStatus.report(id, agentId, report, 'mcp-report');
      return true;
    },
    notify: (id, title, body) => {
      const now = Date.now();
      if (now - (lastAgentNotify.get(id) ?? 0) < 5000) return false;
      lastAgentNotify.set(id, now);
      send('agent:notify', { sessionId: id, title, body });
      return true;
    }
  });
  spacesRef.service = spaces;
  spacesRef.mcp = spacesMcp;
  void spacesMcp.start().catch((e) => logger.error('spaces MCP server failed to start', e));
  // Running work: agent tabs, and shells with a command executing. Closing the window and installing an update both ask first.
  const busyCount = () => sessions.busyCount();
  // Saving the tabs and ending every session: once, whichever comes first (quitting, or an update about to install).
  let ended: Promise<void> | undefined;
  /** "Quit and stop everything": the background process ends its terminals too (also what an update on Windows needs). */
  let stopDaemonUntil = 0;
  const stopDaemon = (): boolean => Date.now() < stopDaemonUntil;
  const endSessions = (): Promise<void> =>
    (ended ??= (async () => {
      workspacesFrozen = true;
      try {
        sessionRepo.saveAll(sessions.list());
      } catch (err) {
        logger.error('saving sessions failed', err);
      }
      if (daemon && !stopDaemon()) {
        // the terminals stay where they are; this app only lets go of them
        await new Promise((r) => setTimeout(r, 150)); // the last info updates reach the background process first
        sessions.detachAll();
        daemon.detach();
        return;
      }
      await sessions.closeAll(5000);
      if (daemon) await daemon.shutdown().catch(() => undefined);
    })());
  const quitAll = (): void => {
    // the person may take a while over the question, so "stop everything" stays asked for a minute
    stopDaemonUntil = Date.now() + 60_000;
    if (!confirmEndRunning(win, sessions.busyIds())) return;
    app.quit();
  };
  // An update the user confirmed ends the sessions before the installer starts, so the installer never finds the app still closing them.
  const update = createUpdateService({
    busyCount,
    emit: send,
    onInstall: () => {
      // the installer replaces files the background process has open (Windows)
      if (process.platform === 'win32') stopDaemonUntil = Infinity;
      approveQuit();
      return endSessions();
    }
  });
  update.configure(prefs.get().updates);
  const completion = new CompletionEngine({ sessions, history, env: envQuery });

  registerIpc(
    {
      sessions, registry, prefs, history, completion, envQuery, fileWatcher, gitSync, wsl, agentStatus, agentSkills, update, spaces, screens, spaceSettings: spaceStore,
      stili,
      agents: { detect: (refresh) => agents.detect(refresh) },
      savedSessions: () => startupSaved,
      workspaces,
      workspacesFrozen: () => workspacesFrozen,
      quitAll,
      onPrefsChanged: (p) => {
        update.configure(p.updates);
        const dark = p.theme === 'dark';
        if (process.platform !== 'darwin') win?.setTitleBarOverlay({ color: dark ? '#121212' : '#ffffff', symbolColor: dark ? '#8e8e8e' : '#111111' });
      },
      diagnostics: () => ({
        app: app.getVersion(), electron: process.versions.electron, node: process.versions.node,
        e2e: !!process.env['ARCTRI_E2E'],
        welcome: !!process.env['ARCTRI_E2E_WELCOME'],
        os: process.getSystemVersion(), arch: process.arch, conptyMode: prefs.get().conptyMode,
        profiles: registry.snapshot().profiles.map((p) => p.id), wsl: registry.snapshot().wsl,
        agentStatus: { droppedEvents: agentStatus.dropped() }
      }),
      getWindow: () => win,
      origins: appOrigins
    },
    hub
  );

  // Terminals the background process kept while the app was closed: taken over before the window asks for its sessions.
  if (daemon) {
    for (const row of await daemon.list()) {
      const stored = row.meta as SessionInfo | null | undefined;
      if (!stored || typeof stored !== 'object' || stored.id !== row.sid) {
        daemon.forget(row.sid); // nothing is known about it
        continue;
      }
      const held = await daemon.adopt(row.sid, row);
      if (!held) continue;
      hub.send(row.sid, held.screen); // what was on the screen, before anything new
      const info = sessions.adopt(stored, held.pty);
      if (info.kind === 'agent' || info.runningAgent) agentStatus.watch(info.id, info.nonce);
      logger.info('took over a terminal from the background process', { session: info.id, pid: info.pid });
    }
  }

  const create = () => {
    win = createMainWindow(prefs, {
      // with a background process the terminals outlive the window: closing it is not what ends the work, so it does not ask
      busyIds: () => (daemon ? [] : sessions.busyIds())
    });
    win.on('closed', () => (win = undefined));
    // the plugin of the /arctri:... commands goes into Claude Code (once per version, never in the way of the window)
    win.webContents.once('did-finish-load', () => setTimeout(() => void agentSkills.auto().catch((e) => logger.warn('agent skills auto failed', e)), 5000));
    // a reloaded window starts with no rows: say the teams again
    win.webContents.on('did-finish-load', () => teamRef.watcher?.resend());
    win.on('focus', () => gitSync.setFocused(true));
    win.on('blur', () => gitSync.setFocused(false));
    win.once('ready-to-show', () => mark('windowShown'));
    // opened because the app was clicked: the window comes to the front, not up behind another app
    if (process.env['ARCTRI_OPENED_BY_DAEMON']) win.once('ready-to-show', () => app.focus({ steal: true }));
  };
  create();
  stili.start();
  void registry.refresh(false).then(() => spaces.restore(new Set(sessions.list().map((i) => i.id)))).catch((e) => logger.error('restoring spaces failed', e));

  // Used by scripts/smoke-installed.mjs to check a built or installed app without a debugger.
  if (process.env['ARCTRI_SMOKE_OUT']) void runSmoke(sessions, registry, process.env['ARCTRI_SMOKE_OUT']);
  // Used by scripts/smoke-update.mjs: the update path of an installed build, against a loopback feed.
  const updateSmokeOut = process.env['ARCTRI_SMOKE_UPDATE_OUT'];
  if (updateSmokeOut && app.isPackaged) void runUpdateSmoke(update, updateSmokeOut, process.env['ARCTRI_SMOKE_UPDATE_INSTALL'] === '1');

  app.on('second-instance', () => {
    if (win) {
      if (win.isMinimized()) win.restore();
      win.focus();
    }
  });
  app.on('window-all-closed', () => app.quit());

  let quitting = false;
  app.on('before-quit', (e) => {
    if (quitting) return;
    // Ask first: by the time the window's own close prompt would run, the sessions would already be closed.
    if (!daemon && !confirmEndRunning(win, sessions.busyIds())) {
      e.preventDefault();
      return;
    }
    e.preventDefault();
    quitting = true;
    void endSessions().finally(() => {
      update.dispose();
      spacesMcp.stop();
      teamWatcher.stop();
      stili.stop();
      fileWatcher.dispose();
      gitSync.dispose();
      envQuery.dispose();
      db.close();
      uiDb.close();
      app.quit();
    });
  });
}
