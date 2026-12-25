import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

const root = join(import.meta.dirname, '../../..');
const guides: Record<string, string> = { guide: 'guide.md', help: 'guide-help.md', spawn: 'guide-spawn.md', worktree: 'guide-worktree.md', merge: 'guide-merge.md' };

describe('the slash commands of the plugin', () => {
  for (const [name, file] of Object.entries(guides)) {
    it(`/arctri:${name} carries its guide itself (run \`npm run sync:skills\` after editing ${file})`, () => {
      const skill = readFileSync(join(root, 'resources/plugin-marketplace/plugin/skills', name, 'SKILL.md'), 'utf8');
      const body = skill.replace(/^---\n[\s\S]*?\n---\n/, '');
      expect(body).toContain(readFileSync(join(root, 'resources/bin', file), 'utf8').trim());
      // a command to run first costs a model turn and a permission prompt
      expect(body).not.toContain('__internal');
    });
  }
});
