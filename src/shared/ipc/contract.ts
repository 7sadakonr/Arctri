import { z } from 'zod';
import { prefsPatchSchema } from '../prefs';

const envRef = z.union([
  z.object({ kind: z.literal('windows') }),
  z.object({ kind: z.literal('wsl'), distro: z.string().min(1).max(200) }),
  z.object({ kind: z.literal('local') })
]);

const envPath = z.union([
  z.object({ env: z.literal('windows'), path: z.string().max(4096) }),
  z.object({ env: z.literal('wsl'), distro: z.string().max(200), path: z.string().max(4096) }),
  z.object({ env: z.literal('local'), path: z.string().max(4096) })
]);

const launchOptions = z.object({
  resume: z.enum(['last', 'picker']).optional(),
  model: z.string().max(200).optional(),
  permissionMode: z.string().max(100).optional(),
  extraArgs: z.array(z.string().max(1000)).max(50).optional()
});

export const sessionSpecSchema = z.object({
  profileId: z.string().min(1).max(200),
  kind: z.enum(['shell', 'agent']),
  cwd: envPath.optional(),
  agent: z.object({ adapterId: z.enum(['claude-code', 'codex', 'antigravity']), options: launchOptions }).optional(),
  presentation: z.enum(['blocks', 'classic']).optional(),
  title: z.string().max(80).optional(),
  spaceId: z.string().min(1).max(100).optional(),
  placement: z.object({ beside: z.string().min(1).max(100), edge: z.enum(['right', 'bottom']) }).optional(),
  cols: z.number().int().min(2).max(1000),
  rows: z.number().int().min(1).max(1000)
});

const id = z.string().min(1).max(100);

/** One entry of the macOS menu bar, as the page describes it. A click comes back on `app:menu` with the entry's `id`. */
export type NativeMenuItem =
  | { sep: true }
  | { id?: string; label: string; accelerator?: string; enabled?: boolean; checked?: boolean; submenu?: NativeMenuItem[] };
const nativeMenuItem: z.ZodType<NativeMenuItem> = z.lazy(() =>
  z.union([
    z.object({ sep: z.literal(true) }),
    z.object({
      id: z.string().max(100).optional(),
      label: z.string().max(300),
      accelerator: z.string().max(50).optional(),
      enabled: z.boolean().optional(),
      checked: z.boolean().optional(),
      submenu: z.array(nativeMenuItem).max(100).optional()
    })
  ])
);

/** Request schemas for every invoke/send channel. The main process validates all of them. */
export const requestSchemas = {
  'profiles:list': z.object({ refreshWsl: z.boolean().optional(), waitWsl: z.boolean().optional() }).optional(),
  'session:create': sessionSpecSchema,
  'session:close': z.object({ id }),
  'session:rename': z.object({ id, title: z.string().max(80) }),
  'session:resize': z.object({ id, cols: z.number().int().min(2).max(1000), rows: z.number().int().min(1).max(1000) }),
  'session:submit': z.object({ id, command: z.string().max(100_000) }),
  'session:write': z.object({ id, data: z.string().max(1_000_000) }),
  'session:ack': z.object({ id, length: z.number().int().min(0).max(1e9) }),
  'session:list': z.undefined().or(z.null()),
  'session:saved': z.undefined().or(z.null()),
  /** Snapshots are JSON text the page writes and reads; the main process stores them as they are. */
  'workspace:save': z.object({ snapshots: z.record(id, z.string().max(1_000_000)) }),
  'workspace:load': z.undefined().or(z.null()),
  'workspace:saveBlocks': z.object({ blocks: z.record(id, z.string().max(8_000_000)) }),
  'workspace:loadBlocks': z.undefined().or(z.null()),
  'workspace:close': z.object({ spaceId: id, name: z.string().max(200), path: envPath }),
  'workspace:closed': z.undefined().or(z.null()),
  'workspace:reopen': z.object({ id: z.number().int().optional() }),
  'prefs:get': z.undefined().or(z.null()),
  'prefs:set': prefsPatchSchema,
  'history:search': z.object({ sessionId: id, prefix: z.string().max(1000), limit: z.number().int().min(1).max(500) }),
  'history:clear': z.undefined().or(z.null()),
  'completion:query': z.object({
    requestId: z.number().int(), sessionId: id, line: z.string().max(10_000), cursor: z.number().int().min(0).max(10_000)
  }),
  'agents:detect': z.object({ refresh: z.boolean().optional() }).optional(),
  'git:status': z.object({ sessionId: id }),
  'fs:read': z.object({ sessionId: id, rel: z.string().min(1).max(4096) }),
  'fs:readImage': z.object({ sessionId: id, rel: z.string().min(1).max(4096) }),
  'fs:readPdf': z.object({ sessionId: id, rel: z.string().min(1).max(4096) }),
  'fs:openExternal': z.object({ sessionId: id, rel: z.string().min(1).max(4096) }),
  'fs:pdfAsset': z.object({ kind: z.enum(['cmap', 'font', 'wasm']), name: z.string().regex(/^[A-Za-z0-9._-]{1,120}$/) }),
  'fs:write': z.object({
    sessionId: id, rel: z.string().min(1).max(4096), text: z.string().max(5_500_000),
    eol: z.enum(['lf', 'crlf']), bom: z.boolean(), expectMtimeMs: z.number().optional()
  }),
  'fs:stat': z.object({ sessionId: id, rel: z.string().min(1).max(4096) }),
  'fs:create': z.object({ sessionId: id, rel: z.string().min(1).max(4096), kind: z.enum(['file', 'dir']) }),
  'fs:rename': z.object({ sessionId: id, from: z.string().min(1).max(4096), to: z.string().min(1).max(4096) }),
  'fs:delete': z.object({ sessionId: id, rel: z.string().min(1).max(4096) }),
  'fs:reveal': z.object({ sessionId: id, rel: z.string().max(4096) }),
  'fs:watch': z.object({ sessionId: id, dirs: z.array(z.string().max(4096)).max(500) }),
  'fs:move': z.object({ sessionId: id, from: z.array(z.string().min(1).max(4096)).min(1).max(500), toDir: z.string().max(4096) }),
  'fs:copy': z.object({ sessionId: id, from: z.array(z.string().min(1).max(4096)).min(1).max(500), toDir: z.string().max(4096) }),
  'git:changes': z.object({ sessionId: id }),
  'fs:list': z.object({ sessionId: id, rel: z.string().max(4096) }),
  'app:pickFiles': z.object({ sessionId: id }),
  'app:clipboardAttachments': z.object({ sessionId: id }),
  'app:attachPaths': z.object({ sessionId: id, paths: z.array(z.string().min(1).max(4096)).min(1).max(100) }),
  'agent:pastedImage': z.object({ sessionId: id, n: z.number().int().min(1).max(100000), agentSessionId: z.string().regex(/^[\w.-]{1,200}$/).optional() }),
  'app:attachmentImage': z.object({ path: z.string().min(1).max(4096) }),
  'app:openAttachment': z.object({ path: z.string().min(1).max(4096) }),
  'app:pickFolder': z.undefined().or(z.null()),
  'git:headText': z.object({ sessionId: id, rel: z.string().min(1).max(4096) }),
  'git:refs': z.object({ sessionId: id }),
  'git:stage': z.object({ sessionId: id, paths: z.union([z.literal('all'), z.array(z.string().min(1).max(4096)).min(1).max(5000)]) }),
  'git:unstage': z.object({ sessionId: id, paths: z.union([z.literal('all'), z.array(z.string().min(1).max(4096)).min(1).max(5000)]) }),
  'git:commit': z.object({ sessionId: id, message: z.string().min(1).max(10_000) }),
  'git:createBranch': z.object({ sessionId: id, name: z.string().min(1).max(200) }),
  'git:branchPreflight': z.object({ sessionId: id }),
  'git:push': z.object({ sessionId: id }),
  'git:fetch': z.object({ sessionId: id }),
  'git:pull': z.object({ sessionId: id }),
  'git:switch': z.object({ sessionId: id, name: z.string().min(1).max(200), remote: z.boolean() }),
  'git:syncStatus': z.object({ sessionId: id }),
  'git:syncFetch': z.object({ sessionId: id }),
  'git:updateSafe': z.object({ sessionId: id, expectHead: z.string().max(100).optional(), expectUpstream: z.string().max(300).optional() }),
  'git:preWorkCheck': z.object({ cwd: envPath }),
  'git:unsaved': z.object({ sessionId: id, rels: z.array(z.string().min(1).max(4096)).max(500) }),
  'git:log': z.object({ sessionId: id, limit: z.number().int().min(1).max(500) }),
  'git:commitFiles': z.object({ sessionId: id, hash: z.string().regex(/^[0-9a-f]{7,40}$/) }),
  'git:revText': z.object({
    sessionId: id, rel: z.string().min(1).max(4096), rev: z.string().regex(/^[0-9a-f]{7,40}\^?$/)
  }),
  'agents:codexNotifications': z.object({ sessionId: id, action: z.enum(['status', 'enable']) }),
  'agents:antigravityHooks': z.object({ env: envRef, action: z.enum(['status', 'enable', 'disable']) }),
  'agents:agentSkills': z.object({ action: z.enum(['status', 'enable', 'disable']) }),
  'agentStatus:list': z.undefined().or(z.null()),
  'agentTranscript:read': z.object({ sessionId: id, agentId: z.string().regex(/^[A-Za-z0-9_-]{1,100}$/), since: z.number().optional() }),
  'agentStatus:signal': z.object({ sessionId: id }),
  'agentStatus:active': z.object({ sessionId: id.nullable() }),
  'agentStatus:input': z.object({ sessionId: id, kind: z.enum(['submit', 'interrupt']) }),
  'agentStatus:markRead': z.object({ sessionId: id.or(z.literal('all')) }),
  'app:notify': z.object({ sessionId: id, title: z.string().max(200), body: z.string().max(1000) }),
  'app:quitPromptReady': z.boolean().or(z.undefined()).or(z.null()),
  'app:quitConfirmed': z.undefined().or(z.null()),
  /** Quit and also stop every terminal the background process holds. */
  'app:quitAll': z.undefined().or(z.null()),
  'app:diagnostics': z.undefined().or(z.null()),
  'app:logTail': z.undefined().or(z.null()),
  'app:openExternal': z.object({ url: z.string().max(2000) }),
  'app:openPath': z.object({ sessionId: id }),
  'update:getStatus': z.undefined().or(z.null()),
  'update:check': z.undefined().or(z.null()),
  'spaces:list': z.undefined().or(z.null()),
  'spaces:create': z.object({ fromSpaceId: id, branch: z.string().min(1).max(200).optional() }),
  'spaces:checkouts': z.object({ id }),
  'spaces:openCheckout': z.object({ id, path: z.string().min(1).max(4096), name: z.string().min(1).max(200).optional() }),
  'spaces:ensureProject': z.object({ cwd: envPath }),
  'spaces:addWorkspace': z.object({ cwd: envPath }),
  'spaces:duplicate': z.object({ id }),
  'spaces:rename': z.object({ id, name: z.string().min(1).max(60) }),
  'spaces:openPr': z.object({ id }),
  'spaces:closeProject': z.object({ id }),
  'spaces:assign': z.object({ sessionId: id, spaceId: id }),
  'spaces:diff': z.object({ id }),
  'spaces:diffText': z.object({ id }),
  'spaces:risk': z.object({ id }),
  'spaces:merge': z.object({ id }),
  'spaces:requestMerge': z.object({ id }),
  'spaces:remove': z.object({ id, force: z.boolean() }),
  'spaces:send': z.object({ id, message: z.string().min(1).max(20_000) }),
  'spaces:settingsGet': z.object({ spaceId: id }),
  'spaces:settingsSet': z.object({
    spaceId: id,
    settings: z.object({
      setupCommand: z.string().max(2000).optional(),
      copyGlobs: z.array(z.string().max(500)).max(50).optional(),
      maxAgentSpaces: z.number().int().min(1).max(32).optional()
    })
  }),
  'stili:get': z.undefined().or(z.null()),
  'stili:openBoard': z.undefined().or(z.null()),
  'screen:reply': z.object({ requestId: z.number().int(), text: z.string().max(400_000).nullable() }),
  'update:download': z.undefined().or(z.null()),
  'update:install': z.object({ confirmBusy: z.boolean() }),
  'update:openReleasePage': z.undefined().or(z.null()),
  'app:setMenu': z.object({ menus: z.array(z.object({ label: z.string().max(100), items: z.array(nativeMenuItem).max(100) })).max(20) })
} as const;

export type RequestChannel = keyof typeof requestSchemas;
export type Req<C extends RequestChannel> = z.infer<(typeof requestSchemas)[C]>;

export const eventChannels = ['session:changed', 'session:closed', 'session:port', 'app:menu', 'app:focus-session', 'app:confirm-quit', 'agentStatus:changed', 'git:syncChanged', 'git:repoChanged', 'update:status', 'spaces:changed', 'screen:request', 'stili:changed'] as const;
export type EventChannel = (typeof eventChannels)[number];
