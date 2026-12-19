import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

/**
 * Puts Arctri's skill in the project an agent works in (`<folder>/.claude/skills/arctri/SKILL.md`), so the agent learns what
 * Arctri offers without the person setting anything up. A `.gitignore` of `*` inside keeps the copy out of the project's commits.
 * Only an existing folder is touched, the file is rewritten only when it differs, and a failure never fails a launch.
 */
export function installArctriSkill(folder: string, source: string): boolean {
  try {
    if (!existsSync(source) || !statSync(folder).isDirectory()) return false;
    const text = readFileSync(source, 'utf8');
    const dir = join(folder, '.claude', 'skills', 'arctri');
    const file = join(dir, 'SKILL.md');
    if (existsSync(file) && readFileSync(file, 'utf8') === text) return false;
    mkdirSync(dir, { recursive: true });
    writeFileSync(file, text);
    writeFileSync(join(dir, '.gitignore'), '*\n');
    return true;
  } catch {
    return false;
  }
}
