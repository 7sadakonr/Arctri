import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { findLocal, probeLocal } from './detect';
import { claudePluginStatus, installClaudePlugin, removeClaudePlugin, type ClaudeCli } from './claude-plugin';
import { agentSkillsState, installAgentSkills, removeAgentSkills, type SkillState, type SkillTarget, type SkillText } from './agent-skills';
import { userShell } from '../shell/local';

export type AgentSkillsStatus = Record<'claude' | 'codex' | 'antigravity', SkillState | 'not-found'>;
type Who = keyof AgentSkillsStatus;

const COMMAND: Record<Who, string> = { claude: 'claude', codex: 'codex', antigravity: 'agy' };
const SKILLS = ['guide', 'help', 'spawn', 'worktree', 'merge'];

export interface AgentSkillsServiceDeps {
  /** The folder `claude plugin marketplace add` registers, and the plugin inside it. */
  marketplaceDir: () => string;
  /** The path of an agent's command the person set in Settings, if any. */
  override: (who: Who) => string | undefined;
  prefs: { get(): { claudePluginAuto: boolean; skillsInstalled: string }; set(p: { claudePluginAuto?: boolean; skillsInstalled?: string }): unknown };
  log: (message: string, extra?: unknown) => void;
  home?: string;
}

/**
 * Arctri's commands (/arctri:spawn, ...) in the agents on this computer, for Settings and for the automatic step at start.
 * Claude Code gets a plugin (`claude plugin`, user scope); Codex and Antigravity get skill folders in their global skills folder.
 * An agent that is not on this computer gets nothing. "Current" is the `version+hash` of the shipped plugin, which changes with any skill text.
 */
export class AgentSkillsService {
  private busy: Promise<unknown> = Promise.resolve();

  constructor(private readonly d: AgentSkillsServiceDeps) {}

  /** `<app version>+<hash of the skills>` from the shipped plugin.json. */
  bundle(): string {
    try {
      const j = JSON.parse(readFileSync(join(this.d.marketplaceDir(), 'plugin', '.claude-plugin', 'plugin.json'), 'utf8')) as { version?: string };
      return j.version ?? '';
    } catch {
      return '';
    }
  }

  private skills(): SkillText[] {
    return SKILLS.flatMap((name) => {
      try {
        return [{ name, text: readFileSync(join(this.d.marketplaceDir(), 'plugin', 'skills', name, 'SKILL.md'), 'utf8') }];
      } catch {
        return [];
      }
    });
  }

  private claudeOpts() {
    return { marketplaceDir: this.d.marketplaceDir(), version: this.bundle(), ...(this.d.home ? { home: this.d.home } : {}) };
  }

  /** Where an agent is, or undefined (macOS and Linux; Windows tabs have no `arctri` command). */
  private async find(who: Who): Promise<string | undefined> {
    if (process.platform === 'win32') return undefined;
    const hit = await findLocal(COMMAND[who], userShell(), process.env['PATH'] ?? '', this.d.override(who)?.trim() || undefined);
    return hit?.path;
  }

  private async claudeCli(): Promise<ClaudeCli | undefined> {
    const path = await this.find('claude');
    if (!path) return undefined;
    const shell = userShell();
    return { run: (args) => probeLocal(shell, path, args, 120_000) };
  }

  /** One change at a time: Settings and the automatic step must not run together. */
  private serial<T>(fn: () => Promise<T>): Promise<T> {
    const run = this.busy.then(fn, fn);
    this.busy = run.catch(() => undefined);
    return run;
  }

  async status(): Promise<AgentSkillsStatus> {
    const [claude, codex, agy] = await Promise.all([this.find('claude'), this.find('codex'), this.find('antigravity')]);
    const bundle = this.bundle();
    const skills = this.skills();
    const c = claudePluginStatus(this.claudeOpts());
    return {
      claude: !claude ? 'not-found' : !c.installed ? 'missing' : c.outdated ? 'outdated' : 'installed',
      codex: !codex ? 'not-found' : agentSkillsState('codex', skills, bundle, this.d.home),
      antigravity: !agy ? 'not-found' : agentSkillsState('antigravity', skills, bundle, this.d.home)
    };
  }

  /** True while the Claude plugin is installed and current, so tabs do not load it a second time with `--plugin-dir`. */
  claudeInstalledAndCurrent(): boolean {
    const s = claudePluginStatus(this.claudeOpts());
    return s.installed && !s.outdated;
  }

  /** Whether `claude` in an Arctri tab is started with `--plugin-dir`: while the plugin is wanted but not installed (yet). Switched off: no plugin at all. */
  loadWithTab(): boolean {
    return this.d.prefs.get().claudePluginAuto && !this.claudeInstalledAndCurrent();
  }

  /** Brings every agent that is here to the shipped version. true when each one that is here ends up current. */
  private async installAll(): Promise<boolean> {
    const bundle = this.bundle();
    if (!bundle) return false;
    const skills = this.skills();
    let ok = true;
    const cli = await this.claudeCli();
    if (cli) ok = (await installClaudePlugin(cli, this.claudeOpts())) && ok;
    for (const who of ['codex', 'antigravity'] as const) {
      if (!(await this.find(who))) continue;
      ok = installAgentSkills(who as SkillTarget, skills, bundle, this.d.home) && ok;
    }
    return ok;
  }

  /**
   * The step the installer runs once Arctri is copied: when at least one agent is on this computer, install for each of them (as Settings
   * does) and say how it ended; when none is, touch nothing, so the person adds the commands in Settings after installing an agent.
   */
  async installForInstaller(): Promise<AgentSkillsStatus> {
    const before = await this.status();
    if (Object.values(before).every((s) => s === 'not-found')) return before;
    await this.enable();
    return this.status();
  }

  enable(): Promise<boolean> {
    return this.serial(async () => {
      this.d.prefs.set({ claudePluginAuto: true });
      const ok = await this.installAll();
      if (ok) this.d.prefs.set({ skillsInstalled: this.bundle() });
      this.d.log('agent skills install', { ok });
      return ok;
    });
  }

  disable(): Promise<boolean> {
    return this.serial(async () => {
      this.d.prefs.set({ claudePluginAuto: false, skillsInstalled: '' });
      let ok = true;
      const cli = await this.claudeCli();
      if (cli) ok = (await removeClaudePlugin(cli, this.claudeOpts())) && ok;
      ok = removeAgentSkills('codex', this.d.home) && removeAgentSkills('antigravity', this.d.home) && ok;
      this.d.log('agent skills remove', { ok });
      return ok;
    });
  }

  /** At start: when the switch is on and what was installed is not what this app carries (a new version, or only a changed skill text), install again. */
  async auto(): Promise<void> {
    const p = this.d.prefs.get();
    const bundle = this.bundle();
    if (!p.claudePluginAuto || !bundle || p.skillsInstalled === bundle) return;
    await this.serial(async () => {
      const ok = await this.installAll();
      if (ok) this.d.prefs.set({ skillsInstalled: bundle });
      this.d.log('agent skills auto', { ok });
    });
  }
}
