import { writeFileSync, mkdirSync } from 'node:fs';
import { dirname } from 'node:path';
import type { EnvironmentRef } from '@shared/types/env';
import { antigravitySettings, claudeSettings, hooksSupported, isSafeHookPath } from './launch';
import { mcpLaunch } from '../../spaces/mcp/launch';

export const SHELL_STATUS_VARS = ['ARCTRI_EVENTS_DIR', 'ARCTRI_EVENT_TOKEN', 'ARCTRI_HOOK_SCRIPT', 'ARCTRI_CLAUDE_SETTINGS', 'ARCTRI_AGY_SETTINGS', 'ARCTRI_MCP_CONFIG', 'ARCTRI_MCP_URL', 'ARCTRI_MCP_TOKEN', 'ARCTRI_PLUGIN_DIR'] as const;

export interface ShellStatusInput {
  env: EnvironmentRef;
  /** Shells whose integration script defines the `claude` / `codex` / `agy` wrappers. */
  shell: string;
  nonce: string;
  eventsDir: string;
  settingsPath: string;
  /** Where the Antigravity `--settings` JSON file goes (host path). */
  agySettingsPath?: string;
  /** Keep agents on the main screen buffer (`altScreenMode: "never"` for Antigravity). */
  keepMainScreen?: boolean;
  script: string;
  /** Arctri's Spaces MCP server, for `claude` / `codex` typed into the tab. `file` is where the Claude config goes (host path). */
  mcp?: { url: string; token: string; file: string };
  /** The Claude Code plugin with the /arctri:... commands (host path); it needs the `arctri` command, so only local tabs get it. */
  pluginDir?: string;
  toPosix: (distro: string, winPath: string) => Promise<string | null>;
}

/**
 * The environment that lets `claude`, `codex` and `agy` typed into a bash or zsh tab report their status. Writes the settings files.
 * Returns null where hooks are not offered (Windows-native shells, other shells) or a path cannot be used safely.
 */
export async function buildShellStatusEnv(i: ShellStatusInput): Promise<Record<string, string> | null> {
  if (!hooksSupported(i.env.kind === 'windows' ? 'windows' : i.env.kind === 'wsl' ? 'wsl' : 'local')) return null;
  if (i.shell !== 'bash' && i.shell !== 'zsh') return null;
  const conv = async (p: string) => (i.env.kind === 'wsl' ? i.toPosix(i.env.distro, p) : p);
  const [dir, settings, script, agySettings] = await Promise.all([
    conv(i.eventsDir),
    conv(i.settingsPath),
    conv(i.script),
    i.agySettingsPath ? conv(i.agySettingsPath) : Promise.resolve(null)
  ]);
  if (!dir || !settings || !script || !isSafeHookPath(script) || !isSafeHookPath(settings)) return null;
  mkdirSync(dirname(i.settingsPath), { recursive: true });
  writeFileSync(i.settingsPath, claudeSettings(script), { mode: 0o600 });
  const vars: Record<string, string> = { ARCTRI_EVENTS_DIR: dir, ARCTRI_EVENT_TOKEN: i.nonce, ARCTRI_HOOK_SCRIPT: script, ARCTRI_CLAUDE_SETTINGS: settings };
  if (i.agySettingsPath && agySettings && isSafeHookPath(agySettings)) {
    mkdirSync(dirname(i.agySettingsPath), { recursive: true });
    writeFileSync(i.agySettingsPath, antigravitySettings(script, !!i.keepMainScreen), { mode: 0o600 });
    vars['ARCTRI_AGY_SETTINGS'] = agySettings;
  }
  if (i.mcp) {
    const file = await conv(i.mcp.file);
    const m = file && isSafeHookPath(file) ? mcpLaunch('claude-code', i.mcp.url, i.mcp.token, file) : undefined;
    if (m?.file) {
      writeFileSync(i.mcp.file, m.file.contents, { mode: 0o600 });
      Object.assign(vars, { ARCTRI_MCP_CONFIG: file, ARCTRI_MCP_URL: i.mcp.url, ARCTRI_MCP_TOKEN: i.mcp.token });
    }
  }
  if (i.pluginDir && i.env.kind === 'local' && isSafeHookPath(i.pluginDir)) vars['ARCTRI_PLUGIN_DIR'] = i.pluginDir;
  return vars;
}
