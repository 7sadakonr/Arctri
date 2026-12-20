// Writes the guides of resources/bin into the SKILL.md files of the Claude Code plugin, so a slash command carries its
// instructions itself: the model answers in one turn, with no `arctri __internal skill` call (and its permission prompt) first.
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const bin = join(root, 'resources/bin');
const skills = join(root, 'resources/plugin-marketplace/plugin/skills');
const outside = '\nOutside an Arctri tab the `arctri` command is missing: say so and stop.\n';
const names = { guide: ['guide.md', false], help: ['guide-help.md', false], spawn: ['guide-spawn.md', true], worktree: ['guide-worktree.md', true], merge: ['guide-merge.md', true] };

export function render(name, frontmatter) {
  const [file, runs] = names[name];
  return `${frontmatter.trimEnd()}\n\n${readFileSync(join(bin, file), 'utf8').trimEnd()}\n${runs ? outside : ''}`;
}
export const skillNames = Object.keys(names);
export const skillPath = (name) => join(skills, name, 'SKILL.md');
export const frontmatterOf = (text) => text.match(/^---\n[\s\S]*?\n---/)[0];

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  for (const n of skillNames) {
    const p = skillPath(n);
    let fm = frontmatterOf(readFileSync(p, 'utf8'));
    // typed commands only: the model must not start agents on its own
    if (n !== 'guide' && !fm.includes('disable-model-invocation')) fm = fm.replace(/\n---$/, '\ndisable-model-invocation: true\n---');
    writeFileSync(p, render(n, fm));
  }
}
