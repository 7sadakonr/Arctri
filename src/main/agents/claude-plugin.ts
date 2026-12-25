import { readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

export const PLUGIN_NAME = 'arctri';
export const PLUGIN_ID = 'arctri@arctri';

export interface ClaudePluginStatus {
  installed: boolean;
  /** Installed, but from an older app version or from a marketplace folder that is not this app's (the app moved or was reinstalled). */
  outdated: boolean;
  /** The marketplace "arctri" is registered at a different folder than this app's. */
  marketplaceElsewhere: boolean;
  /** The marketplace "arctri" is registered at this app's folder. */
  marketplaceHere: boolean;
}

const readJson = (file: string): unknown => {
  try {
    return JSON.parse(readFileSync(file, 'utf8'));
  } catch {
    return undefined;
  }
};

/** What Claude Code's own plugin files say about the Arctri plugin (read only: its folder is not a documented interface, so anything unexpected means "not installed"). */
export function claudePluginStatus(opts: { marketplaceDir: string; version: string; home?: string }): ClaudePluginStatus {
  const dir = join(opts.home ?? homedir(), '.claude', 'plugins');
  const installed = readJson(join(dir, 'installed_plugins.json')) as { plugins?: Record<string, Array<{ version?: unknown }>> } | undefined;
  const known = readJson(join(dir, 'known_marketplaces.json')) as Record<string, { source?: { source?: unknown; path?: unknown } }> | undefined;
  const entry = installed?.plugins?.[PLUGIN_ID]?.[0];
  const reg = known?.[PLUGIN_NAME]?.source;
  const registered = reg?.source === 'directory' && typeof reg.path === 'string';
  const here = registered && resolve(reg.path as string) === resolve(opts.marketplaceDir);
  const marketplaceElsewhere = !!known?.[PLUGIN_NAME] && !here;
  const marketplaceHere = !!here;
  if (!entry) return { installed: false, outdated: false, marketplaceElsewhere, marketplaceHere };
  return { installed: true, outdated: entry.version !== opts.version || marketplaceElsewhere, marketplaceElsewhere, marketplaceHere };
}

export interface ClaudeCli {
  /** Runs `claude <args>` the way the agent is launched (a login shell, so `node` is found). */
  run: (args: string[]) => Promise<{ code: number | null; out: string }>;
}

/** The `claude plugin ...` calls that bring the installed plugin to this app's version. Fixed words and the app's own folder: nothing typed by a person. */
export function installSteps(s: ClaudePluginStatus, marketplaceDir: string): string[][] {
  const steps: string[][] = [];
  if (s.marketplaceElsewhere) steps.push(['plugin', 'marketplace', 'remove', PLUGIN_NAME]);
  if (!s.marketplaceHere) steps.push(['plugin', 'marketplace', 'add', marketplaceDir]);
  if (!s.installed || s.marketplaceElsewhere) steps.push(['plugin', 'install', PLUGIN_ID, '--scope', 'user']);
  else if (s.outdated) steps.push(['plugin', 'update', PLUGIN_ID, '--scope', 'user']);
  return steps;
}

export const removeSteps = (s: ClaudePluginStatus): string[][] => [
  ...(s.installed ? [['plugin', 'uninstall', PLUGIN_ID, '--scope', 'user']] : []),
  ...(s.marketplaceHere || s.marketplaceElsewhere ? [['plugin', 'marketplace', 'remove', PLUGIN_NAME]] : [])
];

async function runAll(cli: ClaudeCli, steps: string[][]): Promise<boolean> {
  for (const args of steps) {
    const r = await cli.run(args);
    if (r.code !== 0) return false;
  }
  return true;
}

/** Installs the plugin, or brings it up to this version. true when it ends up current (or already was). */
export async function installClaudePlugin(cli: ClaudeCli, opts: { marketplaceDir: string; version: string; home?: string }): Promise<boolean> {
  const before = claudePluginStatus(opts);
  if (before.installed && !before.outdated) return true;
  // an uninstall in a failed state is not retried: the status below says what is true now
  await runAll(cli, installSteps(before, opts.marketplaceDir));
  const after = claudePluginStatus(opts);
  return after.installed && !after.outdated;
}

export async function removeClaudePlugin(cli: ClaudeCli, opts: { marketplaceDir: string; version: string; home?: string }): Promise<boolean> {
  await runAll(cli, removeSteps(claudePluginStatus(opts)));
  return !claudePluginStatus(opts).installed;
}
