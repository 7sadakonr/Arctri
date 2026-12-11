import { describe, expect, it } from 'vitest';
import { activityOf } from './activity';

describe('activityOf', () => {
  it('uses the description the agent wrote, never the command', () => {
    expect(activityOf('Bash', { command: 'rm -rf /', description: 'Clean build output' })).toBe('Clean build output');
    expect(activityOf('Bash', { command: 'ls' })).toBe('Bash');
  });
  it('names the file for file tools, by its base name', () => {
    expect(activityOf('Edit', { file_path: '/a/b/foo.ts', new_string: 'x' })).toBe('Edit foo.ts');
    expect(activityOf('Read', { file_path: 'C:\\x\\bar.md' })).toBe('Read bar.md');
    expect(activityOf('Write', {})).toBe('Write');
  });
  it('TodoWrite: the task in progress', () => {
    expect(activityOf('TodoWrite', { todos: [{ status: 'completed', activeForm: 'A' }, { status: 'in_progress', activeForm: 'Running tests' }] })).toBe('Running tests');
    expect(activityOf('TodoWrite', { todos: [] })).toBe('TodoWrite');
  });
  it('maps Antigravity tool calls safely without leaking commands', () => {
    expect(activityOf('run_command', { CommandLine: 'cat .env', toolSummary: 'Check config' })).toBe('Check config');
    expect(activityOf('read_file', { Path: '/repo/src/App.tsx' })).toBe('Read App.tsx');
    expect(activityOf('edit_file', { Path: '/repo/src/AgentBar.tsx' })).toBe('Edit AgentBar.tsx');
    expect(activityOf('write_file', { Path: '/repo/README.md' })).toBe('Write README.md');
    expect(activityOf('invoke_subagent', { Role: 'Codebase Researcher' })).toBe('Codebase Researcher');
    expect(activityOf('grep_search', { Query: 'mediaBanner' })).toBe('Search mediaBanner');
    expect(activityOf('find_by_name', { Pattern: '*.test.ts' })).toBe('Find *.test.ts');
    expect(activityOf('list_dir', { DirectoryPath: '/repo/src/main' })).toBe('List main');
    expect(activityOf('search_web', { query: 'antigravity hooks' })).toBe('Web antigravity hooks');
    expect(activityOf('run_workflow', { Description: 'Audit modules' })).toBe('Audit modules');
    expect(activityOf('ask_question', {})).toBe('Asking question');
    expect(activityOf('update_steps', { steps: [{ title: 'Plan', status: 'done' }, { title: 'Run tests', status: 'in_progress' }] })).toBe('Run tests');
  });
  it('any other tool is shown by its name; odd input does not throw', () => {
    expect(activityOf('WebSearch', { query: 'secret' })).toBe('WebSearch');
    expect(activityOf('Grep', null)).toBe('Grep');
    expect(activityOf('Bash', 'x')).toBe('Bash');
  });
});
