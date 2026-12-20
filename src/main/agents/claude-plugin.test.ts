import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { claudePluginStatus, installClaudePlugin, installSteps, removeClaudePlugin, removeSteps, type ClaudeCli } from './claude-plugin';
import { ClaudePluginService } from './claude-plugin-service';

const MK = '/Applications/Arctri.app/Contents/Resources/plugin-marketplace';

function home() {
  const h = mkdtempSync(join(tmpdir(), 'arctri-cp-'));
  const dir = join(h, '.claude', 'plugins');
  mkdirSync(dir, { recursive: true });
  const put = (installed?: object, known?: object) => {
    if (installed) writeFileSync(join(dir, 'installed_plugins.json'), JSON.stringify(installed));
    if (known) writeFileSync(join(dir, 'known_marketplaces.json'), JSON.stringify(known));
  };
  return { h, put };
}
const installedAt = (version: string) => ({ version: 2, plugins: { 'arctri@arctri': [{ scope: 'user', version }] } });
const known = (path: string) => ({ arctri: { source: { source: 'directory', path }, installLocation: path } });

describe('the Arctri plugin in Claude Code', () => {
  it('is read from the files Claude Code keeps, and anything unexpected means "not installed"', () => {
    const { h, put } = home();
    expect(claudePluginStatus({ marketplaceDir: MK, version: '1.0.0', home: h })).toEqual({ installed: false, outdated: false, marketplaceElsewhere: false, marketplaceHere: false });
    put(installedAt('1.0.0'), known(MK));
    expect(claudePluginStatus({ marketplaceDir: MK, version: '1.0.0', home: h })).toMatchObject({ installed: true, outdated: false, marketplaceHere: true });
    expect(claudePluginStatus({ marketplaceDir: MK, version: '1.1.0', home: h })).toMatchObject({ installed: true, outdated: true });
    put(installedAt('1.0.0'), known('/old/place/plugin-marketplace')); // the app moved: Claude Code still points at the old folder
    expect(claudePluginStatus({ marketplaceDir: MK, version: '1.0.0', home: h })).toMatchObject({ installed: true, outdated: true, marketplaceElsewhere: true });
    writeFileSync(join(h, '.claude', 'plugins', 'installed_plugins.json'), '{ not json');
    expect(claudePluginStatus({ marketplaceDir: MK, version: '1.0.0', home: h }).installed).toBe(false);
  });

  it('is brought up with fixed `claude plugin` calls only: add + install, update, or move the marketplace', () => {
    const none = { installed: false, outdated: false, marketplaceElsewhere: false, marketplaceHere: false };
    expect(installSteps(none, MK)).toEqual([['plugin', 'marketplace', 'add', MK], ['plugin', 'install', 'arctri@arctri', '--scope', 'user']]);
    expect(installSteps({ ...none, marketplaceHere: true }, MK)).toEqual([['plugin', 'install', 'arctri@arctri', '--scope', 'user']]);
    expect(installSteps({ installed: true, outdated: true, marketplaceElsewhere: false, marketplaceHere: true }, MK)).toEqual([['plugin', 'update', 'arctri@arctri', '--scope', 'user']]);
    expect(installSteps({ installed: true, outdated: true, marketplaceElsewhere: true, marketplaceHere: false }, MK).map((s) => s.slice(0, 3).join(' '))).toEqual([
      'plugin marketplace remove', 'plugin marketplace add', 'plugin install arctri@arctri'
    ]);
    expect(removeSteps({ ...none, installed: true, marketplaceHere: true })).toEqual([['plugin', 'uninstall', 'arctri@arctri', '--scope', 'user'], ['plugin', 'marketplace', 'remove', 'arctri']]);
  });

  it('installs, updates and removes through a claude that writes the files as Claude Code does', async () => {
    const { h, put } = home();
    const calls: string[] = [];
    const version = { v: '1.0.0' };
    const cli: ClaudeCli = {
      run: async (args) => {
        calls.push(args.slice(1, 3).join(' '));
        if (args[1] === 'marketplace' && args[2] === 'add') put(undefined, known(args[3]!));
        if (args[1] === 'install' || args[1] === 'update') put(installedAt(version.v));
        if (args[1] === 'uninstall') put({ version: 2, plugins: {} });
        if (args[1] === 'marketplace' && args[2] === 'remove') put(undefined, {});
        return { code: 0, out: '' };
      }
    };
    const o = { marketplaceDir: MK, version: '1.0.0', home: h };
    expect(await installClaudePlugin(cli, o)).toBe(true);
    expect(calls).toEqual(['marketplace add', 'install arctri@arctri']);
    calls.length = 0;
    expect(await installClaudePlugin(cli, o)).toBe(true); // already current: nothing runs
    expect(calls).toEqual([]);
    version.v = '1.1.0';
    expect(await installClaudePlugin(cli, { ...o, version: '1.1.0' })).toBe(true);
    expect(calls).toEqual(['update arctri@arctri']);
    calls.length = 0;
    expect(await removeClaudePlugin(cli, { ...o, version: '1.1.0' })).toBe(true);
    expect(calls).toEqual(['uninstall arctri@arctri', 'marketplace remove']);
    expect(claudePluginStatus({ ...o, version: '1.1.0' }).installed).toBe(false);
  });

  it('says it failed when claude fails, and does not carry on to the next call', async () => {
    const { h } = home();
    const calls: string[][] = [];
    const cli: ClaudeCli = { run: async (a) => (calls.push(a), { code: 1, out: 'nope' }) };
    expect(await installClaudePlugin(cli, { marketplaceDir: MK, version: '1.0.0', home: h })).toBe(false);
    expect(calls).toHaveLength(1);
  });

  it('is installed automatically once per version, and not at all when the person turned it off', async () => {
    const p = { claudePluginAuto: true, claudePluginVersion: '' };
    const log: string[] = [];
    const svc = new ClaudePluginService({ marketplaceDir: () => MK, version: '1.0.0', claudeOverride: () => '/nonexistent/claude', prefs: { get: () => p, set: (x) => Object.assign(p, x) }, log: (m) => log.push(m), home: home().h });
    await svc.auto(); // no claude at that path: nothing happens, and the version is not marked as done
    expect(p.claudePluginVersion).toBe('');
    p.claudePluginAuto = false;
    expect(svc.loadWithTab()).toBe(false); // off: no plugin at all, not even with the tab
    p.claudePluginAuto = true;
    expect(svc.loadWithTab()).toBe(true); // wanted, not installed yet: the tab loads it
    p.claudePluginAuto = false;
    p.claudePluginVersion = '';
    await svc.auto();
    expect(log).toEqual([]);
  });

  it('ships a plugin whose version is the app version, in a marketplace that names it', () => {
    const root = join(import.meta.dirname, '../../../resources/plugin-marketplace');
    const pkg = JSON.parse(readFileSync(join(import.meta.dirname, '../../../package.json'), 'utf8')) as { version: string };
    const plugin = JSON.parse(readFileSync(join(root, 'plugin/.claude-plugin/plugin.json'), 'utf8')) as { name: string; version: string };
    const market = JSON.parse(readFileSync(join(root, '.claude-plugin/marketplace.json'), 'utf8')) as { name: string; plugins: Array<{ name: string; source: string }> };
    expect(plugin).toMatchObject({ name: 'arctri', version: pkg.version });
    expect(market).toMatchObject({ name: 'arctri', plugins: [{ name: 'arctri', source: './plugin' }] });
  });
});
