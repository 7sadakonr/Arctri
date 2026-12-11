import { isSafeHookPath } from './status/launch';

export const ARCTRI_HOOK_KEY = 'arctri';

const FLAT_EVENTS = ['SessionStart', 'PreInvocation', 'Stop'] as const;
const TOOL_EVENTS = ['PreToolUse', 'PostToolUse'] as const;

export interface AntigravityHooksStatus {
  enabled: boolean;
  /** True when an `arctri` hook exists, but points at an older script path (e.g. after an app update/move). */
  outdated: boolean;
}

const commandFor = (script: string): string => `sh '${script}' antigravity`;

/** Builds the `arctri` entry for `~/.gemini/config/hooks.json`. Preserves Antigravity's exact flat vs grouped schema. */
export function buildAntigravityHookEntry(script: string): Record<string, unknown> {
  if (!isSafeHookPath(script)) throw new Error('Unsafe hook script path');
  const command = commandFor(script);
  const handler = { type: 'command', command, timeout: 5 };
  const entry: Record<string, unknown> = { enabled: true };
  for (const e of FLAT_EVENTS) entry[e] = [handler];
  for (const e of TOOL_EVENTS) entry[e] = [{ matcher: '*', hooks: [handler] }];
  return entry;
}

function parseHooksObject(raw: string | null): Record<string, unknown> {
  if (raw === null || !raw.trim()) return {};
  const parsed: unknown = JSON.parse(raw);
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    throw new Error('hooks.json must be a JSON object');
  }
  return parsed as Record<string, unknown>;
}

function firstCommand(entry: Record<string, unknown>): string | undefined {
  const stop = entry['Stop'];
  if (!Array.isArray(stop) || !stop.length) return undefined;
  const first = stop[0];
  if (first && typeof first === 'object' && typeof (first as Record<string, unknown>)['command'] === 'string') {
    return (first as Record<string, unknown>)['command'] as string;
  }
  return undefined;
}

/** Inspects `~/.gemini/config/hooks.json` without modifying it. */
export function antigravityHooksStatus(raw: string | null, expectedScript: string): AntigravityHooksStatus {
  if (raw === null || !raw.trim()) return { enabled: false, outdated: false };
  try {
    const obj = parseHooksObject(raw);
    const entry = obj[ARCTRI_HOOK_KEY];
    if (!entry || typeof entry !== 'object' || Array.isArray(entry)) return { enabled: false, outdated: false };
    const rec = entry as Record<string, unknown>;
    if (rec['enabled'] === false) return { enabled: false, outdated: false };
    const cmd = firstCommand(rec);
    if (!cmd) return { enabled: false, outdated: false };
    return { enabled: true, outdated: cmd !== commandFor(expectedScript) };
  } catch {
    return { enabled: false, outdated: false };
  }
}

/**
 * Adds or updates only the `arctri` hook entry in `~/.gemini/config/hooks.json`, keeping every other user hook untouched.
 * Throws if the existing file is not valid JSON so a broken config is never overwritten silently.
 */
export function enableAntigravityHooks(raw: string | null, script: string): string {
  const obj = parseHooksObject(raw);
  const next = { ...obj, [ARCTRI_HOOK_KEY]: buildAntigravityHookEntry(script) };
  const result = `${JSON.stringify(next, null, 2)}\n`;
  JSON.parse(result);
  return result;
}

/** Removes only the `arctri` hook entry from `~/.gemini/config/hooks.json`, preserving all other hooks. */
export function disableAntigravityHooks(raw: string | null): string {
  const obj = parseHooksObject(raw);
  const { [ARCTRI_HOOK_KEY]: _removed, ...rest } = obj;
  const result = `${JSON.stringify(rest, null, 2)}\n`;
  JSON.parse(result);
  return result;
}

export const antigravityHooksBackupName = (now = new Date()): string =>
  `hooks.json.arctri-backup-${now.toISOString().replace(/[:.]/g, '-')}`;
