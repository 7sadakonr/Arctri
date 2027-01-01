import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { agentSkill, agentSkillsState, installAgentSkills, removeAgentSkills, skillsRoot } from './agent-skills';
import { AgentSkillsService } from './agent-skills-service';

const skills = (word: string) => [
  { name: 'help', text: `---\nname: help\ndescription: Show ${word}. Use /arctri:help.\ndisable-model-invocation: true\n---\n\n# /arctri:help\nSee /arctri:spawn.\n` },
  { name: 'spawn', text: '---\nname: spawn\ndescription: Hand a task over. Use /arctri:spawn.\n---\n\nRun `arctri spawn`.\n' }
];
const tmp = () => mkdtempSync(join(tmpdir(), 'arctri-sk-'));

describe('Arctri skills for Codex and Antigravity', () => {
  it('turns a plugin skill into an arctri-<name> skill with a marker and no Claude-only field', () => {
    const { dir, text } = agentSkill(skills('x')[0]!, 'v1');
    expect(dir).toBe('arctri-help');
    expect(text).toMatch(/^---\nname: arctri-help\ndescription: Show x\. Use arctri-help\.\n---\n<!-- Installed by Arctri v1: /);
    expect(text).toContain('See arctri-spawn.');
    expect(text).not.toContain('disable-model-invocation');
    expect(text).not.toContain('/arctri:');
  });

  it('writes them in the global folder of each agent, replaces them when the text changes, and removes them', () => {
    const home = tmp();
    expect(skillsRoot('codex', home)).toBe(join(home, '.agents/skills'));
    expect(skillsRoot('antigravity', home)).toBe(join(home, '.gemini/config/skills'));
    for (const t of ['codex', 'antigravity'] as const) {
      expect(agentSkillsState(t, skills('a'), 'v1', home)).toBe('missing');
      expect(installAgentSkills(t, skills('a'), 'v1', home)).toBe(true);
      expect(agentSkillsState(t, skills('a'), 'v1', home)).toBe('installed');
      expect(agentSkillsState(t, skills('b'), 'v2', home)).toBe('outdated');
      expect(installAgentSkills(t, skills('b'), 'v2', home)).toBe(true);
      expect(readFileSync(join(skillsRoot(t, home), 'arctri-help/SKILL.md'), 'utf8')).toContain('Show b.');
      expect(removeAgentSkills(t, home)).toBe(true);
      expect(existsSync(join(skillsRoot(t, home), 'arctri-help'))).toBe(false);
    }
  });

  it('never overwrites or deletes a folder that is not ours, and drops one of ours that is no longer shipped', () => {
    const home = tmp();
    const root = skillsRoot('codex', home);
    mkdirSync(join(root, 'arctri-help'), { recursive: true });
    writeFileSync(join(root, 'arctri-help/SKILL.md'), 'mine');
    mkdirSync(join(root, 'other'), { recursive: true });
    writeFileSync(join(root, 'other/SKILL.md'), 'keep');
    expect(installAgentSkills('codex', skills('a'), 'v1', home)).toBe(false); // arctri-help is the person's
    expect(readFileSync(join(root, 'arctri-help/SKILL.md'), 'utf8')).toBe('mine');
    expect(existsSync(join(root, 'arctri-spawn/SKILL.md'))).toBe(true);
    installAgentSkills('codex', skills('a').slice(1), 'v1', home);
    expect(existsSync(join(root, 'arctri-spawn/SKILL.md'))).toBe(true);
    removeAgentSkills('codex', home);
    expect(readFileSync(join(root, 'other/SKILL.md'), 'utf8')).toBe('keep');
    expect(readFileSync(join(root, 'arctri-help/SKILL.md'), 'utf8')).toBe('mine');
  });
});

// No agent is looked for on Windows (its tabs have no `arctri` command), so there is no automatic step to test there.
describe.skipIf(process.platform === 'win32')('the automatic step', () => {
  function setup(found: { codex?: boolean; agy?: boolean }) {
    const home = tmp();
    const mk = join(home, 'mk');
    mkdirSync(join(mk, 'plugin/.claude-plugin'), { recursive: true });
    const put = (version: string, word: string) => {
      writeFileSync(join(mk, 'plugin/.claude-plugin/plugin.json'), JSON.stringify({ name: 'arctri', version }));
      for (const s of skills(word)) {
        mkdirSync(join(mk, 'plugin/skills', s.name), { recursive: true });
        writeFileSync(join(mk, 'plugin/skills', s.name, 'SKILL.md'), s.text);
      }
    };
    put('1.0.0+aaaa', 'a');
    const exe = (n: string) => {
      const p = join(home, n);
      writeFileSync(p, '#!/bin/sh\nexit 0\n');
      chmodSync(p, 0o755);
      return p;
    };
    const paths: Record<string, string | undefined> = { claude: undefined, codex: found.codex ? exe('codex') : undefined, antigravity: found.agy ? exe('agy') : undefined };
    const p = { claudePluginAuto: true, skillsInstalled: '' };
    const log: string[] = [];
    const svc = new AgentSkillsService({ marketplaceDir: () => mk, override: (w) => paths[w] ?? '/nonexistent/' + w, prefs: { get: () => p, set: (x) => Object.assign(p, x) }, log: (m) => log.push(m), home });
    return { home, p, svc, put, log };
  }

  it('for the installer: installs for the agents that are here, and touches nothing when none is', async () => {
    const none = setup({});
    expect(Object.values(await none.svc.installForInstaller()).every((v) => v === 'not-found')).toBe(true);
    expect(none.p.skillsInstalled).toBe('');
    expect(none.log.length).toBe(0);
    const some = setup({ codex: true, agy: true });
    const out = await some.svc.installForInstaller();
    expect(out).toEqual({ claude: 'not-found', codex: 'installed', antigravity: 'installed' });
    expect(existsSync(join(skillsRoot('codex', some.home), 'arctri-help/SKILL.md'))).toBe(true);
  });

  it('installs only for the agents that are here, once, and again when a skill text changes at the same app version', async () => {
    const { home, p, svc, put, log } = setup({ codex: true });
    // claude is pointed at a path that does not exist, so no real `claude plugin` runs here (that step is in claude-plugin.test.ts)
    await svc.auto();
    expect(existsSync(join(skillsRoot('codex', home), 'arctri-help/SKILL.md'))).toBe(true);
    expect(existsSync(join(skillsRoot('antigravity', home), 'arctri-help'))).toBe(false); // agy is not here
    expect((await svc.status()).antigravity).toBe('not-found');
    expect((await svc.status()).codex).toBe('installed');
    expect(p.skillsInstalled).toBe('1.0.0+aaaa');
    const n = log.length;
    await svc.auto();
    expect(log.length).toBe(n); // same version+hash: nothing runs
    put('1.0.0+bbbb', 'b');
    p.skillsInstalled = '1.0.0+aaaa';
    expect((await svc.status()).codex).toBe('outdated');
    await svc.auto();
    expect(readFileSync(join(skillsRoot('codex', home), 'arctri-help/SKILL.md'), 'utf8')).toContain('Show b.');
    expect((await svc.status()).codex).toBe('installed');
  });

  it('does nothing when the switch is off, and removes everything when it is turned off', async () => {
    const { home, p, svc } = setup({ codex: true, agy: true });
    p.claudePluginAuto = false;
    await svc.auto();
    expect(existsSync(skillsRoot('codex', home))).toBe(false);
    p.claudePluginAuto = true;
    await svc.auto();
    expect(existsSync(join(skillsRoot('antigravity', home), 'arctri-spawn/SKILL.md'))).toBe(true);
    await svc.disable();
    expect(p).toMatchObject({ claudePluginAuto: false, skillsInstalled: '' });
    expect(existsSync(join(skillsRoot('codex', home), 'arctri-spawn'))).toBe(false);
    expect(svc.loadWithTab()).toBe(false); // off: no plugin at all, not even with the tab
  });
});
