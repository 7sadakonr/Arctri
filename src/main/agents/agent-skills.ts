import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

export type SkillTarget = 'codex' | 'antigravity';
export type SkillState = 'installed' | 'outdated' | 'missing';

/** The global skills folder each agent reads (the person's own, not a project's). */
export const skillsRoot = (target: SkillTarget, home = homedir()): string =>
  target === 'codex' ? join(home, '.agents', 'skills') : join(home, '.gemini', 'config', 'skills');

const MARK = 'Installed by Arctri';
const markerRe = new RegExp(`<!-- ${MARK} (\\S+): `);
const PREFIX = 'arctri-';

export interface SkillText {
  /** The name in the plugin: help, spawn, worktree, merge, guide. */
  name: string;
  /** The plugin's SKILL.md as shipped. */
  text: string;
}

/**
 * The plugin's skill for an agent that has no plugin namespace: the folder and name are `arctri-<name>`, a mention of `/arctri:x`
 * becomes `arctri-x`, the Claude-only switch is dropped, and a marker line says who put it there and which version it is.
 */
export function agentSkill(s: SkillText, bundle: string): { dir: string; text: string } {
  const m = s.text.match(/^---\n([\s\S]*?)\n---\n?([\s\S]*)$/);
  const front = (m?.[1] ?? '').split('\n').filter((l) => !l.startsWith('disable-model-invocation') && !l.startsWith('name:'));
  const rename = (t: string) => t.replace(/\/arctri:([a-z]+)/g, `${PREFIX}$1`);
  const body = rename(m?.[2] ?? s.text).trim();
  const text = `---\nname: ${PREFIX}${s.name}\n${rename(front.join('\n'))}\n---\n<!-- ${MARK} ${bundle}: it is replaced when Arctri updates and removed when you turn the setting off -->\n\n${body}\n`;
  return { dir: `${PREFIX}${s.name}`, text };
}

const ours = (dir: string): string | undefined => {
  try {
    return readFileSync(join(dir, 'SKILL.md'), 'utf8').match(markerRe)?.[1];
  } catch {
    return undefined;
  }
};

/** Our folders in a skills folder: `arctri-*` that carry the marker. Anything else with that name is the person's and is left alone. */
function ourDirs(root: string): Array<{ dir: string; bundle: string }> {
  let names: string[];
  try {
    names = readdirSync(root);
  } catch {
    return [];
  }
  return names.flatMap((n) => {
    const bundle = n.startsWith(PREFIX) ? ours(join(root, n)) : undefined;
    return bundle ? [{ dir: join(root, n), bundle }] : [];
  });
}

export function agentSkillsState(target: SkillTarget, skills: SkillText[], bundle: string, home?: string): SkillState {
  const have = ourDirs(skillsRoot(target, home));
  if (have.length === 0) return 'missing';
  const want = new Set(skills.map((s) => `${PREFIX}${s.name}`));
  const complete = [...want].every((n) => have.some((h) => h.dir.endsWith(`/${n}`) && h.bundle === bundle));
  return complete && have.every((h) => want.has(h.dir.split('/').pop() as string)) ? 'installed' : 'outdated';
}

/** Writes the skills, replacing only our own folders (a same-named folder without our marker is the person's: it is skipped). Returns false when one was skipped or failed. */
export function installAgentSkills(target: SkillTarget, skills: SkillText[], bundle: string, home?: string): boolean {
  const root = skillsRoot(target, home);
  let ok = true;
  try {
    mkdirSync(root, { recursive: true });
    const want = new Set<string>();
    for (const s of skills) {
      const { dir, text } = agentSkill(s, bundle);
      want.add(dir);
      const path = join(root, dir);
      if (existsSync(path) && ours(path) === undefined) {
        ok = false; // not ours: never overwritten
        continue;
      }
      mkdirSync(path, { recursive: true });
      const tmp = join(path, `.SKILL.md.${process.pid}.tmp`);
      writeFileSync(tmp, text);
      renameSync(tmp, join(path, 'SKILL.md'));
    }
    for (const h of ourDirs(root)) if (!want.has(h.dir.split('/').pop() as string)) rmSync(h.dir, { recursive: true, force: true });
  } catch {
    return false;
  }
  return ok;
}

export function removeAgentSkills(target: SkillTarget, home?: string): boolean {
  try {
    for (const h of ourDirs(skillsRoot(target, home))) rmSync(h.dir, { recursive: true, force: true });
    return true;
  } catch {
    return false;
  }
}
