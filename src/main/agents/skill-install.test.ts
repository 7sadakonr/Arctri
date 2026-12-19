import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { installArctriSkill } from './skill-install';

const source = join(import.meta.dirname, '../../../resources/skills/arctri/SKILL.md');

describe('installArctriSkill', () => {
  it('copies the skill into the project, keeps it out of git, and rewrites only when it changed', () => {
    const dir = mkdtempSync(join(tmpdir(), 'arctri-skill-'));
    expect(installArctriSkill(dir, source)).toBe(true);
    const file = join(dir, '.claude/skills/arctri/SKILL.md');
    expect(readFileSync(file, 'utf8')).toBe(readFileSync(source, 'utf8'));
    expect(readFileSync(join(dir, '.claude/skills/arctri/.gitignore'), 'utf8')).toBe('*\n');
    expect(installArctriSkill(dir, source)).toBe(false);
    writeFileSync(file, 'old');
    expect(installArctriSkill(dir, source)).toBe(true);
    expect(readFileSync(file, 'utf8')).toBe(readFileSync(source, 'utf8'));
  });
  it('does nothing for a folder that does not exist or a missing source', () => {
    expect(installArctriSkill(join(tmpdir(), 'arctri-no-such-folder-x'), source)).toBe(false);
    expect(existsSync(join(tmpdir(), 'arctri-no-such-folder-x'))).toBe(false);
    expect(installArctriSkill(tmpdir(), '/no/such/SKILL.md')).toBe(false);
  });
});
