import { z } from 'zod';

const windowShape = {
  x: z.number().int().optional(),
  y: z.number().int().optional(),
  width: z.number().int().min(640),
  height: z.number().int().min(400),
  maximized: z.boolean()
};

// The fields without defaults. A patch must not inherit defaults: omitted keys have to stay untouched.
const shape = {
  language: z.enum(['auto', 'en', 'th']),
  theme: z.enum(['dark', 'light']),
  defaultProfile: z.string().max(200).optional(),
  fontSize: z.number().int().min(9).max(28),
  cursorStyle: z.enum(['bar', 'block', 'underline']),
  uiScale: z.number().min(0.8).max(1.5),
  sidebarOpen: z.boolean(),
  sidebarView: z.enum(['files', 'changes', 'branches', 'history']),
  filePanelWidth: z.number().int().min(200).max(600),
  spacesRailOpen: z.boolean(),
  spacesRailWidth: z.number().int().min(160).max(400),
  /** The most of the left column, in percent, that the Agents list takes from the workspaces. */
  spacesRailAgents: z.number().int().min(15).max(75),
  viewerWidth: z.number().int().min(280).max(1600),
  scrollback: z.number().int().min(1000).max(200000),
  agentNormalBuffer: z.boolean(),
  /** Install Arctri's commands (/arctri:... in Claude Code, arctri-... skills in Codex and Antigravity) and keep them current. */
  claudePluginAuto: z.boolean(),
  /** A worktree an agent opened is merged into its base branch and removed when that agent finishes. */
  autoMergeWorktrees: z.boolean(),
  /** By project folder: the command a Claude Code teammate's task must pass before it is marked done. Kept here, never read from the project. */
  taskGates: z.record(z.string().max(4096), z.string().max(500)),
  /** The `version+hash` of the skills last installed in the agents (so the automatic step runs again whenever a skill text changes). */
  skillsInstalled: z.string().max(80),
  /** Terminals keep running in a background process when the window closes, and are found again when the app opens. */
  backgroundDaemon: z.boolean(),
  conptyMode: z.enum(['bundled', 'inbox']),
  osc52: z.boolean(),
  historyLimit: z.number().int().min(100).max(200000),
  agentPaths: z.record(z.string().max(100), z.string().max(1000)),
  agentNotifications: z.boolean(),
  agentSoundAttention: z.boolean(),
  agentSoundDone: z.boolean(),
  agentToast: z.boolean(),
  gitAutoFetch: z.boolean(),
  dismissedHints: z.array(z.string().max(100)).max(50),
  updates: z.object({ autoCheck: z.boolean(), channel: z.enum(['beta', 'stable']).optional() }),
  recentProjects: z
    .array(
      z.object({
        env: z.enum(['windows', 'wsl', 'local']),
        distro: z.string().max(200).optional(),
        path: z.string().max(4096),
        openedAt: z.number()
      })
    )
    .max(20),
  window: z.object(windowShape)
};

export const prefsSchema = z.object({
  language: shape.language.default('auto'),
  theme: shape.theme.default('dark'),
  defaultProfile: shape.defaultProfile,
  fontSize: shape.fontSize.default(14),
  cursorStyle: shape.cursorStyle.default('bar'),
  uiScale: shape.uiScale.default(1.1),
  sidebarOpen: shape.sidebarOpen.default(true),
  sidebarView: shape.sidebarView.default('files'),
  filePanelWidth: shape.filePanelWidth.default(280),
  spacesRailOpen: shape.spacesRailOpen.default(true),
  spacesRailWidth: shape.spacesRailWidth.default(220),
  spacesRailAgents: shape.spacesRailAgents.default(40),
  viewerWidth: shape.viewerWidth.default(560),
  scrollback: shape.scrollback.default(10000),
  agentNormalBuffer: shape.agentNormalBuffer.default(false),
  claudePluginAuto: shape.claudePluginAuto.default(true),
  autoMergeWorktrees: shape.autoMergeWorktrees.default(true),
  taskGates: shape.taskGates.default({}),
  skillsInstalled: shape.skillsInstalled.default(''),
  backgroundDaemon: shape.backgroundDaemon.default(false),
  conptyMode: shape.conptyMode.default('bundled'),
  osc52: shape.osc52.default(false),
  historyLimit: shape.historyLimit.default(10000),
  agentPaths: shape.agentPaths.default({}),
  agentNotifications: shape.agentNotifications.default(true),
  agentSoundAttention: shape.agentSoundAttention.default(true),
  agentSoundDone: shape.agentSoundDone.default(true),
  agentToast: shape.agentToast.default(true),
  gitAutoFetch: shape.gitAutoFetch.default(true),
  dismissedHints: shape.dismissedHints.default([]),
  // `channel` stays unset until the user picks one; the update service then follows the installed version (a prerelease follows beta).
  updates: z
    .object({ autoCheck: shape.updates.shape.autoCheck.default(true), channel: shape.updates.shape.channel })
    .default({ autoCheck: true }),
  recentProjects: shape.recentProjects.default([]),
  // One-time changes to stored values that were already applied (see PrefsStore). Not in `shape`: the window cannot write it.
  migrations: z.array(z.string().max(60)).max(50).default([]),
  window: z
    .object({
      ...windowShape,
      width: windowShape.width.default(1100),
      height: windowShape.height.default(700),
      maximized: windowShape.maximized.default(false)
    })
    .default({ width: 1100, height: 700, maximized: false })
});

/** Validates a partial update coming from the renderer; only the keys that were sent are present. */
export const prefsPatchSchema = z.object(shape).partial();

export type Prefs = z.infer<typeof prefsSchema>;
export const defaultPrefs = (): Prefs => prefsSchema.parse({});
