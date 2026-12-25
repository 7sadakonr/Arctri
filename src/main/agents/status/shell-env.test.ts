import { existsSync, mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { buildShellStatusEnv } from './shell-env';

const base = () => {
  const root = mkdtempSync(join(tmpdir(), 'arctri-shellenv-'));
  return { nonce: 'n1', eventsDir: join(root, 'e'), settingsPath: join(root, 's.json'), script: '/opt/arctri/hook.sh', toPosix: async (_d: string, p: string) => p.replace(/\\/g, '/').replace(/^([A-Za-z]):/, '/mnt/$1') };
};

describe('buildShellStatusEnv', () => {
  it.skipIf(process.platform === 'win32')('local bash/zsh get the variables and settings files for claude and agy', async () => {
    const i = base();
    const agySettingsPath = join(i.settingsPath, '..', 'agy.json');
    const env = await buildShellStatusEnv({ ...i, agySettingsPath, keepMainScreen: true, env: { kind: 'local' }, shell: 'zsh' });
    expect(env).toMatchObject({ ARCTRI_EVENT_TOKEN: 'n1', ARCTRI_HOOK_SCRIPT: '/opt/arctri/hook.sh', ARCTRI_EVENTS_DIR: i.eventsDir, ARCTRI_AGY_SETTINGS: agySettingsPath });
    expect(JSON.parse(readFileSync(i.settingsPath, 'utf8')).hooks.Stop[0].hooks[0].command).toBe("sh '/opt/arctri/hook.sh' claude");
    expect(JSON.parse(readFileSync(agySettingsPath, 'utf8'))).toEqual({
      title: { type: 'command', command: "sh '/opt/arctri/hook.sh' antigravity-title" },
      altScreenMode: 'never'
    });
  });
  it.skipIf(process.platform === 'win32')('adds the Spaces MCP config for claude and the URL and token for codex', async () => {
    const i = base();
    const token = 'b'.repeat(48);
    const mcpFile = join(i.settingsPath, '..', 'mcp.json');
    const env = await buildShellStatusEnv({ ...i, env: { kind: 'local' }, shell: 'zsh', mcp: { url: 'http://127.0.0.1:5000/mcp', token, file: mcpFile } });
    expect(env).toMatchObject({ ARCTRI_MCP_CONFIG: mcpFile, ARCTRI_MCP_URL: 'http://127.0.0.1:5000/mcp', ARCTRI_MCP_TOKEN: token });
    expect(JSON.parse(readFileSync(mcpFile, 'utf8')).mcpServers.arctri.headers.Authorization).toBe(`Bearer ${token}`);
    // the /arctri:... plugin goes to local tabs only (it needs the `arctri` command)
    expect((await buildShellStatusEnv({ ...i, env: { kind: 'local' }, shell: 'zsh', pluginDir: '/res/plugin' }))?.['ARCTRI_PLUGIN_DIR']).toBe('/res/plugin');
    expect((await buildShellStatusEnv({ ...i, env: { kind: 'wsl', distro: 'Ubuntu' }, shell: 'bash', pluginDir: '/res/plugin' }))?.['ARCTRI_PLUGIN_DIR']).toBeUndefined();
    expect((await buildShellStatusEnv({ ...i, env: { kind: 'local' }, shell: 'zsh', pluginDir: '/res/../plugin' }))?.['ARCTRI_PLUGIN_DIR']).toBeUndefined();
    const none = await buildShellStatusEnv({ ...i, env: { kind: 'local' }, shell: 'zsh', mcp: { url: 'http://evil/mcp', token, file: mcpFile } });
    expect(none).not.toHaveProperty('ARCTRI_MCP_URL');
  });
  it('WSL paths are translated into the distro', async () => {
    const i = base();
    const env = await buildShellStatusEnv({ ...i, env: { kind: 'wsl', distro: 'Ubuntu' }, shell: 'bash' });
    expect(env?.['ARCTRI_EVENTS_DIR']).toBe(await i.toPosix('Ubuntu', i.eventsDir));
    expect(env?.['ARCTRI_EVENTS_DIR']).toMatch(/^\/[\w/.~-]+$/);
  });
  it('is not offered for Windows shells, other shells or unusable paths', async () => {
    const i = base();
    expect(await buildShellStatusEnv({ ...i, env: { kind: 'windows' }, shell: 'bash' })).toBeNull();
    expect(await buildShellStatusEnv({ ...i, env: { kind: 'local' }, shell: 'fish' })).toBeNull();
    expect(await buildShellStatusEnv({ ...i, env: { kind: 'local' }, shell: 'bash', script: "/x/';rm;'" })).toBeNull();
    expect(existsSync(i.settingsPath)).toBe(false);
  });
});
