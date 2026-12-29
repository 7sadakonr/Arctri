import { contextBridge, ipcRenderer, webUtils, type IpcRendererEvent } from 'electron';
import type { TeamMember, TeamTask } from '@shared/types/team';
import type { Prefs } from '@shared/prefs';
import type { EnvironmentRef } from '@shared/types/env';
import type { SessionId, SessionInfo, SessionSpec } from '@shared/types/session';
import type { RepoSpaceSettings, Space, SpaceDiffSummary, SpaceMergeResult } from '@shared/types/space';
import type { StiliSnapshot } from '@shared/types/stili';
import type { CompletionResponse } from '@shared/types/completion';
import type { AgentEntry } from '@shared/types/agent';
import type { Attachment } from '@shared/types/attachment';
import type { TranscriptView } from '@shared/types/transcript';
import type { AgentStatus } from '@shared/types/agent-status';
import type { NativeMenuItem } from '@shared/ipc/contract';
import type { GitSyncResult, PreWorkCheck, RepoChanged, RepoSyncSnapshot } from '@shared/git/sync';
import type { ProfilesResult } from '../main/shell/registry';
import type { UpdateInstallResult, UpdateStatus } from '@shared/types/update';

type GitActionResult = { ok: true; out: string } | { ok: false; error: string };
type FsOpResult = { ok: true } | { ok: false; error: 'exists' | 'not-found' | 'denied' | 'failed' };
type TransferAnswer = { ok: boolean; results: Array<{ from: string; to?: string; error?: string }> };
type Unsub = () => void;
type DataHandler = (chunk: string) => void;

// PTY output arrives on one MessagePort per session; chunks that arrive before the
// renderer subscribes are held until it does.
const ports = new Map<SessionId, MessagePort>();
const handlers = new Map<SessionId, DataHandler>();
const backlog = new Map<SessionId, string[]>();

// A closed session's port and any output nobody read are dropped, so they cannot pile up for the life of the window.
ipcRenderer.on('session:closed', (_e: IpcRendererEvent, id: SessionId) => {
  ports.get(id)?.close();
  ports.delete(id);
  backlog.delete(id);
});

ipcRenderer.on('session:port', (event: IpcRendererEvent, msg: { id: SessionId }) => {
  const port = event.ports[0];
  if (!port) return;
  ports.get(msg.id)?.close();
  ports.set(msg.id, port);
  port.onmessage = (e) => {
    const h = handlers.get(msg.id);
    if (h) h(e.data as string);
    else {
      const held = backlog.get(msg.id) ?? [];
      held.push(e.data as string);
      backlog.set(msg.id, held);
    }
  };
});

function subscribe<T>(channel: string, cb: (v: T) => void): Unsub {
  const listener = (_e: IpcRendererEvent, v: T) => cb(v);
  ipcRenderer.on(channel, listener);
  return () => ipcRenderer.removeListener(channel, listener);
}

const api = {
  platform: process.platform,
  profiles: {
    list: (refreshWsl = false, waitWsl = false): Promise<ProfilesResult> =>
      ipcRenderer.invoke('profiles:list', { refreshWsl, waitWsl })
  },
  sessions: {
    create: (spec: SessionSpec): Promise<SessionInfo> => ipcRenderer.invoke('session:create', spec),
    close: (id: SessionId): Promise<void> => ipcRenderer.invoke('session:close', { id }),
    rename: (id: SessionId, title: string): Promise<void> => ipcRenderer.invoke('session:rename', { id, title }),
    resize: (id: SessionId, cols: number, rows: number): Promise<void> =>
      ipcRenderer.invoke('session:resize', { id, cols, rows }),
    submit: (id: SessionId, command: string): Promise<{ ok: true } | { ok: false; reason: string }> =>
      ipcRenderer.invoke('session:submit', { id, command }),
    list: (): Promise<SessionInfo[]> => ipcRenderer.invoke('session:list'),
    saved: (): Promise<
      Array<{ id: string; title: string; titleSource: 'user' | 'auto'; profileId: string; kind: 'shell' | 'agent'; cwd?: import('@shared/types/env').EnvPath }>
    > => ipcRenderer.invoke('session:saved'),
    write: (id: SessionId, data: string): void => ipcRenderer.send('session:write', { id, data }),
    ack: (id: SessionId, length: number): void => ipcRenderer.send('session:ack', { id, length }),
    onData: (id: SessionId, cb: DataHandler): Unsub => {
      handlers.set(id, cb);
      const pending = backlog.get(id);
      if (pending) {
        backlog.delete(id);
        for (const c of pending) cb(c);
      }
      return () => {
        if (handlers.get(id) === cb) handlers.delete(id);
      };
    },
    onChanged: (cb: (i: SessionInfo) => void): Unsub => subscribe('session:changed', cb),
    onClosed: (cb: (id: SessionId) => void): Unsub => subscribe('session:closed', cb),
    onFocusRequested: (cb: (id: SessionId) => void): Unsub => subscribe('app:focus-session', cb)
  },
  workspace: {
    /** Fire and forget: the page may be closing. */
    save: (snapshots: Record<string, string>): void => ipcRenderer.send('workspace:save', { snapshots }),
    load: (): Promise<Record<string, string>> => ipcRenderer.invoke('workspace:load'),
    saveBlocks: (blocks: Record<string, string>): void => ipcRenderer.send('workspace:saveBlocks', { blocks }),
    loadBlocks: (): Promise<Record<string, string>> => ipcRenderer.invoke('workspace:loadBlocks'),
    close: (spaceId: string, name: string, path: import('@shared/types/env').EnvPath): Promise<void> => ipcRenderer.invoke('workspace:close', { spaceId, name, path }),
    closed: (): Promise<Array<{ id: number; name: string; path: import('@shared/types/env').EnvPath; closedAt: number }>> => ipcRenderer.invoke('workspace:closed'),
    reopen: (id?: number): Promise<{ id: number; name: string; path: import('@shared/types/env').EnvPath; json: string } | null> => ipcRenderer.invoke('workspace:reopen', id === undefined ? {} : { id })
  },
  prefs: {
    get: (): Promise<Prefs> => ipcRenderer.invoke('prefs:get'),
    set: (patch: Partial<Prefs>): Promise<Prefs> => ipcRenderer.invoke('prefs:set', patch)
  },
  history: {
    search: (sessionId: SessionId, prefix: string, limit: number) =>
      ipcRenderer.invoke('history:search', { sessionId, prefix, limit }) as Promise<
        Array<{ command: string; lastAt: number; count: number }>
      >,
    clear: (): Promise<void> => ipcRenderer.invoke('history:clear')
  },
  completion: {
    query: (req: { requestId: number; sessionId: SessionId; line: string; cursor: number }): Promise<CompletionResponse> =>
      ipcRenderer.invoke('completion:query', req)
  },
  agents: {
    detect: (refresh = false): Promise<AgentEntry[]> => ipcRenderer.invoke('agents:detect', { refresh }),
    codexNotifications: (sessionId: SessionId, action: 'status' | 'enable'): Promise<{ enabled: boolean; available: boolean; changed?: boolean }> =>
      ipcRenderer.invoke('agents:codexNotifications', { sessionId, action }),
    /** Arctri's commands in Claude Code (plugin), Codex and Antigravity (skills): the state of each, and installing or removing them. */
    agentSkills: (
      action: 'status' | 'enable' | 'disable'
    ): Promise<{ claude: string; codex: string; antigravity: string; changed?: boolean }> => ipcRenderer.invoke('agents:agentSkills', { action }),
    antigravityHooks: (
      env: EnvironmentRef,
      action: 'status' | 'enable' | 'disable'
    ): Promise<{ enabled: boolean; outdated: boolean; available: boolean; changed?: boolean }> =>
      ipcRenderer.invoke('agents:antigravityHooks', { env, action })
  },
  files: {
    changes: (sessionId: SessionId): Promise<{
      files: Array<{ path: string; status: string; added: number; deleted: number }>; added: number; deleted: number
    } | null> => ipcRenderer.invoke('git:changes', { sessionId }),
    list: (sessionId: SessionId, rel: string): Promise<{ ok: true; entries: Array<{ name: string; isDir: boolean }> } | { ok: false }> =>
      ipcRenderer.invoke('fs:list', { sessionId, rel }),
    pick: (sessionId: SessionId): Promise<Attachment[]> => ipcRenderer.invoke('app:pickFiles', { sessionId }),
    clipboard: (sessionId: SessionId): Promise<Attachment[]> => ipcRenderer.invoke('app:clipboardAttachments', { sessionId }),
    /** The preview of `[Image #n]` from the file the agent saved when it was pasted. */
    pastedImage: (sessionId: SessionId, n: number, agentSessionId?: string): Promise<{ thumb: string; src: string } | null> =>
      ipcRenderer.invoke('agent:pastedImage', { sessionId, n, ...(agentSessionId ? { agentSessionId } : {}) }),
    /** A larger picture of an attachment (for the preview); null when it cannot be shown. */
    attachmentImage: (path: string): Promise<string | null> => ipcRenderer.invoke('app:attachmentImage', { path }),
    openAttachment: (path: string): Promise<boolean> => ipcRenderer.invoke('app:openAttachment', { path }),
    /** Files dropped from the OS: the dropped `File`s are turned into paths here, where that is allowed. */
    fromDrop: (sessionId: SessionId, files: File[]): Promise<Attachment[]> => {
      const paths = files.map((f) => webUtils.getPathForFile(f)).filter(Boolean);
      return paths.length ? ipcRenderer.invoke('app:attachPaths', { sessionId, paths }) : Promise.resolve([]);
    },
    headText: (sessionId: SessionId, rel: string): Promise<string | null> => ipcRenderer.invoke('git:headText', { sessionId, rel }),
    stage: (sessionId: SessionId, paths: string[] | 'all'): Promise<GitActionResult> => ipcRenderer.invoke('git:stage', { sessionId, paths }),
    unstage: (sessionId: SessionId, paths: string[] | 'all'): Promise<GitActionResult> => ipcRenderer.invoke('git:unstage', { sessionId, paths }),
    commit: (sessionId: SessionId, message: string): Promise<GitActionResult> => ipcRenderer.invoke('git:commit', { sessionId, message }),
    createBranch: (sessionId: SessionId, name: string): Promise<GitActionResult> => ipcRenderer.invoke('git:createBranch', { sessionId, name }),
    branchPreflight: (sessionId: SessionId): Promise<{ ok: boolean; dirty: boolean; error?: string }> =>
      ipcRenderer.invoke('git:branchPreflight', { sessionId }),
    push: (sessionId: SessionId): Promise<GitActionResult> => ipcRenderer.invoke('git:push', { sessionId }),
    fetch: (sessionId: SessionId): Promise<GitActionResult> => ipcRenderer.invoke('git:fetch', { sessionId }),
    pull: (sessionId: SessionId): Promise<GitActionResult> => ipcRenderer.invoke('git:pull', { sessionId }),
    switchBranch: (sessionId: SessionId, name: string, remote: boolean): Promise<GitActionResult> =>
      ipcRenderer.invoke('git:switch', { sessionId, name, remote }),
    refs: (sessionId: SessionId): Promise<{
      current?: string;
      local: Array<{ name: string; upstream?: string; ahead?: number; behind?: number }>;
      remote: Array<{ name: string; upstream?: string; ahead?: number; behind?: number }>;
    } | null> => ipcRenderer.invoke('git:refs', { sessionId }),
    log: (sessionId: SessionId, limit = 100): Promise<Array<{
      hash: string; short: string; author: string; time: number; refs: string[]; subject: string;
    }> | null> => ipcRenderer.invoke('git:log', { sessionId, limit }),
    commitFiles: (sessionId: SessionId, hash: string): Promise<Array<{
      path: string; status: string; added: number; deleted: number;
    }> | null> => ipcRenderer.invoke('git:commitFiles', { sessionId, hash }),
    revText: (sessionId: SessionId, rel: string, rev: string): Promise<string | null> =>
      ipcRenderer.invoke('git:revText', { sessionId, rel, rev }),
    status: (sessionId: SessionId): Promise<Array<{ path: string; status: string }> | null> =>
      ipcRenderer.invoke('git:status', { sessionId }),
    read: (sessionId: SessionId, rel: string): Promise<
      | { ok: true; text: string; eol: 'lf' | 'crlf'; bom: boolean; mtimeMs: number; size: number }
      | { ok: false; error: 'too-large' | 'binary' | 'not-found' | 'denied' | 'failed' }
    > => ipcRenderer.invoke('fs:read', { sessionId, rel }),
    readImage: (sessionId: SessionId, rel: string): Promise<
      | { ok: true; base64: string; mtimeMs: number; size: number }
      | { ok: false; error: 'too-large' | 'binary' | 'not-found' | 'denied' | 'failed' }
    > => ipcRenderer.invoke('fs:readImage', { sessionId, rel }),
    readPdf: (sessionId: SessionId, rel: string): Promise<
      | { ok: true; data: Uint8Array; mtimeMs: number; size: number }
      | { ok: false; error: 'too-large' | 'binary' | 'not-found' | 'denied' | 'failed' }
    > => ipcRenderer.invoke('fs:readPdf', { sessionId, rel }),
    openExternal: (sessionId: SessionId, rel: string): Promise<boolean> =>
      ipcRenderer.invoke('fs:openExternal', { sessionId, rel }),
    pdfAsset: (kind: 'cmap' | 'font' | 'wasm', name: string): Promise<Uint8Array | null> =>
      ipcRenderer.invoke('fs:pdfAsset', { kind, name }),
    write: (
      sessionId: SessionId, rel: string, text: string, eol: 'lf' | 'crlf', bom: boolean, expectMtimeMs?: number
    ): Promise<{ ok: true; mtimeMs: number } | { ok: false; error: 'conflict' | 'denied' | 'failed'; mtimeMs?: number }> =>
      ipcRenderer.invoke('fs:write', { sessionId, rel, text, eol, bom, ...(expectMtimeMs !== undefined ? { expectMtimeMs } : {}) }),
    stat: (sessionId: SessionId, rel: string): Promise<{ mtimeMs: number; size: number } | null> =>
      ipcRenderer.invoke('fs:stat', { sessionId, rel }),
    create: (sessionId: SessionId, rel: string, kind: 'file' | 'dir'): Promise<FsOpResult> =>
      ipcRenderer.invoke('fs:create', { sessionId, rel, kind }),
    rename: (sessionId: SessionId, from: string, to: string): Promise<FsOpResult> =>
      ipcRenderer.invoke('fs:rename', { sessionId, from, to }),
    remove: (sessionId: SessionId, rel: string): Promise<FsOpResult> => ipcRenderer.invoke('fs:delete', { sessionId, rel }),
    reveal: (sessionId: SessionId, rel: string): Promise<void> => ipcRenderer.invoke('fs:reveal', { sessionId, rel }),
    move: (sessionId: SessionId, from: string[], toDir: string): Promise<TransferAnswer> =>
      ipcRenderer.invoke('fs:move', { sessionId, from, toDir }),
    copy: (sessionId: SessionId, from: string[], toDir: string): Promise<TransferAnswer> =>
      ipcRenderer.invoke('fs:copy', { sessionId, from, toDir }),
    watch: (sessionId: SessionId, dirs: string[]): Promise<{ polling: boolean }> => ipcRenderer.invoke('fs:watch', { sessionId, dirs }),
    onChanged: (cb: (v: { id: SessionId; dirs: string[] }) => void): Unsub => subscribe('fs:changed', cb)
  },
  screen: {
    /** The main process wants the text an agent's terminal shows (for an agent that reads another agent). */
    onRequest: (cb: (v: { requestId: number; sessionId: SessionId; lines: number }) => void): Unsub => subscribe('screen:request', cb),
    reply: (requestId: number, text: string | null): Promise<void> => ipcRenderer.invoke('screen:reply', { requestId, text })
  },
  spaces: {
    list: (): Promise<Space[]> => ipcRenderer.invoke('spaces:list'),
    create: (fromSpaceId: string, branch?: string): Promise<{ ok: true; value: Space } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:create', { fromSpaceId, ...(branch ? { branch } : {}) }),
    checkouts: (id: string): Promise<{ ok: true; value: Array<{ path: string; branch?: string; isMain: boolean; open: boolean; spaceId?: string }> } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:checkouts', { id }),
    openCheckout: (id: string, path: string, name?: string): Promise<{ ok: true; value: Space } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:openCheckout', { id, path, ...(name ? { name } : {}) }),
    ensureProject: (cwd: import('@shared/types/env').EnvPath): Promise<{ ok: true; value: Space } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:ensureProject', { cwd }),
    addWorkspace: (cwd: import('@shared/types/env').EnvPath): Promise<{ ok: true; value: Space } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:addWorkspace', { cwd }),
    duplicate: (id: string): Promise<{ ok: true; value: Space } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:duplicate', { id }),
    rename: (id: string, name: string): Promise<{ ok: true; value: Space } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:rename', { id, name }),
    openPr: (id: string): Promise<{ ok: true; value: string } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:openPr', { id }),
    closeProject: (id: string): Promise<{ ok: true } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:closeProject', { id }),
    assign: (sessionId: SessionId, spaceId: string): Promise<void> => ipcRenderer.invoke('spaces:assign', { sessionId, spaceId }),
    diff: (id: string): Promise<{ ok: true; value: SpaceDiffSummary } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:diff', { id }),
    diffText: (id: string): Promise<{ ok: true; value: string } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:diffText', { id }),
    risk: (id: string): Promise<{ ok: true; value: { dirty: boolean; unmerged: number } } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:risk', { id }),
    merge: (id: string): Promise<SpaceMergeResult> => ipcRenderer.invoke('spaces:merge', { id }),
    requestMerge: (id: string): Promise<{ ok: true; value: { opened: boolean; queued: boolean; merged: boolean } } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:requestMerge', { id }),
    remove: (id: string, force: boolean): Promise<{ ok: true } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:remove', { id, force }),
    send: (id: string, message: string): Promise<{ ok: true; value: { queued: boolean } } | { ok: false; error: string }> => ipcRenderer.invoke('spaces:send', { id, message }),
    getSettings: (spaceId: string): Promise<{ ok: true; root: string; settings: RepoSpaceSettings } | { ok: false }> => ipcRenderer.invoke('spaces:settingsGet', { spaceId }),
    setSettings: (spaceId: string, settings: RepoSpaceSettings): Promise<{ ok: boolean }> => ipcRenderer.invoke('spaces:settingsSet', { spaceId, settings }),
    onChanged: (cb: (spaces: Space[]) => void): Unsub => subscribe('spaces:changed', cb)
  },
  stili: {
    get: (): Promise<StiliSnapshot> => ipcRenderer.invoke('stili:get'),
    /** Opens the board in the browser; false when stili is not running. */
    openBoard: (): Promise<boolean> => ipcRenderer.invoke('stili:openBoard'),
    onChanged: (cb: (s: StiliSnapshot) => void): Unsub => subscribe('stili:changed', cb)
  },
  gitSync: {
    status: (sessionId: SessionId): Promise<RepoSyncSnapshot | null> => ipcRenderer.invoke('git:syncStatus', { sessionId }),
    fetch: (sessionId: SessionId): Promise<GitSyncResult> => ipcRenderer.invoke('git:syncFetch', { sessionId }),
    /** Fast-forward only; `expect` is the branch the user was looking at. */
    update: (sessionId: SessionId, expect: { head?: string; upstream?: string }): Promise<GitSyncResult> =>
      ipcRenderer.invoke('git:updateSafe', { sessionId, expectHead: expect.head, expectUpstream: expect.upstream }),
    preWorkCheck: (cwd: import('@shared/types/env').EnvPath): Promise<PreWorkCheck> => ipcRenderer.invoke('git:preWorkCheck', { cwd }),
    /** Files with unsaved edits in this tab's editor. */
    reportUnsaved: (sessionId: SessionId, rels: string[]): void => ipcRenderer.send('git:unsaved', { sessionId, rels }),
    onChanged: (cb: (v: { repoId: string; sessionIds: SessionId[]; snapshot: RepoSyncSnapshot }) => void): Unsub => subscribe('git:syncChanged', cb),
    /** The repository moved on outside the page's own actions (or after one): reload what shows git. */
    onRepoChanged: (cb: (v: RepoChanged) => void): Unsub => subscribe('git:repoChanged', cb)
  },
  agentStatus: {
    list: (): Promise<AgentStatus[]> => ipcRenderer.invoke('agentStatus:list'),
    /** BEL / OSC 9 / OSC 777 from a tab: a low-confidence hint; the main process decides whether the tab may raise it. */
    signal: (sessionId: SessionId): Promise<void> => ipcRenderer.invoke('agentStatus:signal', { sessionId }),
    /** The tab in front, or null: statuses of the tab being looked at are read at once. */
    active: (sessionId: SessionId | null): Promise<void> => ipcRenderer.invoke('agentStatus:active', { sessionId }),
    input: (sessionId: SessionId, kind: 'submit' | 'interrupt'): Promise<void> => ipcRenderer.invoke('agentStatus:input', { sessionId, kind }),
    markRead: (sessionId: SessionId | 'all'): Promise<void> => ipcRenderer.invoke('agentStatus:markRead', { sessionId }),
    /** `null` status: the tab no longer has one. */
    onChanged: (cb: (v: { id: SessionId; status: AgentStatus | null }) => void): Unsub => subscribe('agentStatus:changed', cb),
    /** The teammates of a Claude Code agent team led from this tab (empty when the team ended). */
    onTeam: (cb: (v: { sessionId: SessionId; members: TeamMember[] }) => void): Unsub => subscribe('agent:team', cb),
    /** The task list of that team (empty when it has none). */
    onTasks: (cb: (v: { sessionId: SessionId; tasks: TeamTask[] }) => void): Unsub => subscribe('agent:tasks', cb),
    /** An agent asked for a notification with the `notify` tool. */
    onNotifyRequest: (cb: (v: { sessionId: SessionId; title: string; body: string }) => void): Unsub => subscribe('agent:notify', cb)
  },
  agentTranscript: {
    /** What a subagent or teammate of the agent in a tab has done; `since` is the `mtime` of the last answer. null: no such transcript. */
    read: (sessionId: SessionId, agentId: string, since?: number): Promise<TranscriptView | null> =>
      ipcRenderer.invoke('agentTranscript:read', { sessionId, agentId, ...(since !== undefined ? { since } : {}) })
  },
  update: {
    getStatus: (): Promise<UpdateStatus> => ipcRenderer.invoke('update:getStatus'),
    check: (): Promise<UpdateStatus> => ipcRenderer.invoke('update:check'),
    download: (): Promise<UpdateStatus> => ipcRenderer.invoke('update:download'),
    /** Without `confirmBusy` an install is refused while sessions are running work. */
    install: (confirmBusy: boolean): Promise<UpdateInstallResult> => ipcRenderer.invoke('update:install', { confirmBusy }),
    openReleasePage: (): Promise<void> => ipcRenderer.invoke('update:openReleasePage'),
    onStatus: (cb: (s: UpdateStatus) => void): Unsub => subscribe('update:status', cb)
  },
  app: {
    diagnostics: (): Promise<Record<string, unknown>> => ipcRenderer.invoke('app:diagnostics'),
    /** The recent log, with paths and secrets masked, to paste into a bug report. */
    logTail: (): Promise<string> => ipcRenderer.invoke('app:logTail'),
    pickFolder: (): Promise<{ env: 'windows'; path: string } | { env: 'wsl'; distro: string; path: string } | null> =>
      ipcRenderer.invoke('app:pickFolder'),
    openExternal: (url: string): Promise<void> => ipcRenderer.invoke('app:openExternal', { url }),
    openPath: (sessionId: SessionId): Promise<void> => ipcRenderer.invoke('app:openPath', { sessionId }),
    notify: (sessionId: SessionId, title: string, body: string): Promise<void> =>
      ipcRenderer.invoke('app:notify', { sessionId, title, body }),
    /** macOS: the menus of the system menu bar (File ... Help). */
    setMenu: (menus: Array<{ label: string; items: NativeMenuItem[] }>): Promise<void> => ipcRenderer.invoke('app:setMenu', { menus }),
    onMenu: (cb: (v: { id: string }) => void): Unsub => subscribe('app:menu', cb),
    /** The main process asks whether to quit while these tabs still run something. */
    onConfirmQuit: (cb: (v: { sessionIds: SessionId[] }) => void): Unsub => subscribe('app:confirm-quit', cb),
    /** The page can show the quit prompt itself (its listener is mounted). */
    quitPromptReady: (ready?: boolean): Promise<void> => ipcRenderer.invoke('app:quitPromptReady', ready),
    quitConfirmed: (): Promise<void> => ipcRenderer.invoke('app:quitConfirmed'),
    quitAll: (): Promise<void> => ipcRenderer.invoke('app:quitAll')
  }
};

export type ArctriApi = typeof api;
contextBridge.exposeInMainWorld('arctri', api);
