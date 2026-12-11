import { describe, expect, it } from 'vitest';
import {
  antigravityHooksBackupName,
  antigravityHooksStatus,
  disableAntigravityHooks,
  enableAntigravityHooks
} from './antigravity-hooks';

const SCRIPT = '/opt/arctri/resources/agent-hooks/arctri-hook.sh';

describe('antigravity hooks config', () => {
  it('enables hooks into an empty or missing file with Antigravity flat and grouped shapes', () => {
    expect(antigravityHooksStatus(null, SCRIPT)).toEqual({ enabled: false, outdated: false });
    const out = enableAntigravityHooks(null, SCRIPT);
    const parsed = JSON.parse(out) as Record<string, Record<string, unknown>>;
    expect(parsed['arctri']?.['enabled']).toBe(true);
    expect(parsed['arctri']?.['SessionStart']).toEqual([{ type: 'command', command: `sh '${SCRIPT}' antigravity`, timeout: 5 }]);
    expect(parsed['arctri']?.['PreToolUse']).toEqual([{ matcher: '*', hooks: [{ type: 'command', command: `sh '${SCRIPT}' antigravity`, timeout: 5 }] }]);
    expect(parsed['arctri']?.['PostToolUse']).toEqual([{ matcher: '*', hooks: [{ type: 'command', command: `sh '${SCRIPT}' antigravity`, timeout: 5 }] }]);
    expect(parsed['arctri']?.['Stop']).toEqual([{ type: 'command', command: `sh '${SCRIPT}' antigravity`, timeout: 5 }]);
    expect(antigravityHooksStatus(out, SCRIPT)).toEqual({ enabled: true, outdated: false });
  });

  it('preserves existing user hooks when enabling and disabling', () => {
    const existing = JSON.stringify({
      'my-linter': {
        PostToolUse: [{ matcher: 'edit_file', hooks: [{ type: 'command', command: './lint.sh' }] }]
      }
    }, null, 2);
    const enabled = enableAntigravityHooks(existing, SCRIPT);
    expect(JSON.parse(enabled)['my-linter']).toEqual(JSON.parse(existing)['my-linter']);
    expect(antigravityHooksStatus(enabled, SCRIPT)).toEqual({ enabled: true, outdated: false });

    const disabled = disableAntigravityHooks(enabled);
    expect(JSON.parse(disabled)).toEqual(JSON.parse(existing));
    expect(antigravityHooksStatus(disabled, SCRIPT)).toEqual({ enabled: false, outdated: false });
  });

  it('detects outdated script paths and updates them cleanly', () => {
    const old = enableAntigravityHooks(null, '/old/path/arctri-hook.sh');
    expect(antigravityHooksStatus(old, SCRIPT)).toEqual({ enabled: true, outdated: true });
    const updated = enableAntigravityHooks(old, SCRIPT);
    expect(antigravityHooksStatus(updated, SCRIPT)).toEqual({ enabled: true, outdated: false });
  });

  it('refuses corrupt JSON and unsafe script paths', () => {
    expect(() => enableAntigravityHooks('{broken', SCRIPT)).toThrow();
    expect(() => enableAntigravityHooks('[]', SCRIPT)).toThrow();
    expect(() => enableAntigravityHooks(null, "/tmp/';rm -rf /;'")).toThrow();
    expect(antigravityHooksStatus('{broken', SCRIPT)).toEqual({ enabled: false, outdated: false });
    expect(antigravityHooksBackupName(new Date('2026-12-10T13:00:00.000Z'))).toBe('hooks.json.arctri-backup-2026-12-10T13-00-00-000Z');
  });
});
