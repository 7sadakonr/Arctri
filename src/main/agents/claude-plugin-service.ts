import { findLocal, probeLocal } from './detect';
import { claudePluginStatus, installClaudePlugin, removeClaudePlugin, type ClaudeCli } from './claude-plugin';
import { userShell } from '../shell/local';

export interface ClaudePluginServiceDeps {
  marketplaceDir: () => string;
  version: string;
  /** The path of `claude` the person set in Settings, if any. */
  claudeOverride: () => string | undefined;
  prefs: { get(): { claudePluginAuto: boolean; claudePluginVersion: string }; set(p: { claudePluginAuto?: boolean; claudePluginVersion?: string }): unknown };
  log: (message: string, extra?: unknown) => void;
  home?: string;
}

/** The Arctri plugin in Claude Code, for Settings and for the automatic step after an install or an update of the app. */
export class ClaudePluginService {
  private busy: Promise<unknown> = Promise.resolve();

  constructor(private readonly d: ClaudePluginServiceDeps) {}

  private opts() {
    return { marketplaceDir: this.d.marketplaceDir(), version: this.d.version, ...(this.d.home ? { home: this.d.home } : {}) };
  }

  /** `claude` on this computer (macOS and Linux; Windows tabs have no `arctri` command, so no plugin). */
  private async cli(): Promise<ClaudeCli | undefined> {
    if (process.platform === 'win32') return undefined;
    const shell = userShell();
    const hit = await findLocal('claude', shell, process.env['PATH'] ?? '', this.d.claudeOverride()?.trim() || undefined);
    if (!hit) return undefined;
    return { run: (args) => probeLocal(shell, hit.path, args, 120_000) };
  }

  /** One change at a time: Settings and the automatic step must not run `claude plugin` together. */
  private serial<T>(fn: () => Promise<T>): Promise<T> {
    const run = this.busy.then(fn, fn);
    this.busy = run.catch(() => undefined);
    return run;
  }

  async status(): Promise<{ installed: boolean; outdated: boolean; available: boolean }> {
    const s = claudePluginStatus(this.opts());
    return { installed: s.installed, outdated: s.outdated, available: process.platform !== 'win32' && !!(await this.cli()) };
  }

  /** True while the plugin is installed and current, so the tabs do not load it a second time with `--plugin-dir`. */
  installedAndCurrent(): boolean {
    const s = claudePluginStatus(this.opts());
    return s.installed && !s.outdated;
  }

  /** Whether `claude` in an Arctri tab is started with `--plugin-dir`: while the plugin is wanted but not installed (yet). Turned off: no plugin at all. */
  loadWithTab(): boolean {
    return this.d.prefs.get().claudePluginAuto && !this.installedAndCurrent();
  }

  enable(): Promise<boolean> {
    return this.serial(async () => {
      this.d.prefs.set({ claudePluginAuto: true });
      const cli = await this.cli();
      if (!cli) return false;
      const ok = await installClaudePlugin(cli, this.opts());
      if (ok) this.d.prefs.set({ claudePluginVersion: this.d.version });
      this.d.log('claude plugin install', { ok });
      return ok;
    });
  }

  disable(): Promise<boolean> {
    return this.serial(async () => {
      this.d.prefs.set({ claudePluginAuto: false });
      const cli = await this.cli();
      if (!cli) return true;
      const ok = await removeClaudePlugin(cli, this.opts());
      this.d.log('claude plugin remove', { ok });
      return ok;
    });
  }

  /** Once per app version, when the person has not turned it off and Claude Code is here: install or update, quietly. */
  async auto(): Promise<void> {
    const p = this.d.prefs.get();
    if (!p.claudePluginAuto || p.claudePluginVersion === this.d.version) return;
    await this.serial(async () => {
      const cli = await this.cli();
      if (!cli) return; // no Claude Code yet: the next start looks again
      const ok = await installClaudePlugin(cli, this.opts());
      if (ok) this.d.prefs.set({ claudePluginVersion: this.d.version });
      this.d.log('claude plugin auto', { ok });
    });
  }
}
