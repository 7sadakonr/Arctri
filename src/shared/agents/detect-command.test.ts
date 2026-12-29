import { describe, expect, it } from 'vitest';
import { detectAgentCommand as d, detectAgentRun as run } from './detect-command';

describe('detectAgentCommand', () => {
  it('recognises plain invocations on every shell', () => {
    expect(d('claude', 'zsh')).toBe('claude-code');
    expect(d('codex', 'bash')).toBe('codex');
    expect(d('claude --resume', 'bash')).toBe('claude-code');
    expect(d('codex resume --last', 'pwsh')).toBe('codex');
    expect(d('claude "แก้บั๊กหน้า login"', 'zsh')).toBe('claude-code');
    expect(d('codex --model gpt-5 "fix it"', 'powershell')).toBe('codex');
    expect(d('agy', 'zsh')).toBe('antigravity');
    expect(d('agy --dangerously-skip-permissions', 'zsh')).toBe('antigravity');
    expect(d('agy --continue --mode plan', 'bash')).toBe('antigravity');
    expect(d('agy -i "fix it"', 'zsh')).toBe('antigravity');
  });

  it('handles paths, extensions, wrappers and environment assignments', () => {
    expect(d('/home/me/.local/bin/claude', 'bash')).toBe('claude-code');
    expect(d('/Users/me/.local/bin/agy --dangerously-skip-permissions', 'zsh')).toBe('antigravity');
    expect(d('C:\\Users\\Me\\AppData\\codex.exe', 'pwsh')).toBe('codex');
    expect(d('& "C:\\tools\\codex.cmd"', 'pwsh')).toBe('codex');
    expect(d('FOO=1 BAR=2 claude', 'bash')).toBe('claude-code');
    expect(d('exec codex', 'bash')).toBe('codex');
    expect(d('command claude', 'zsh')).toBe('claude-code');
    expect(d('env NODE_ENV=dev codex', 'bash')).toBe('codex');
    expect(d('time claude', 'bash')).toBe('claude-code');
  });

  it('finds the agent after other commands on the line', () => {
    expect(d('cd proj && claude', 'bash')).toBe('claude-code');
    expect(d('cd proj; codex', 'zsh')).toBe('codex');
    expect(d('echo a\ncodex', 'bash')).toBe('codex');
    expect(d('git pull || claude', 'bash')).toBe('claude-code');
    expect(d('cd proj && agy --dangerously-skip-permissions', 'zsh')).toBe('antigravity');
  });

  it('recognises package runners and drops the version', () => {
    expect(d('npx @anthropic-ai/claude-code', 'bash')).toBe('claude-code');
    expect(d('npx -y @openai/codex@latest', 'bash')).toBe('codex');
    expect(d('pnpm dlx @openai/codex', 'bash')).toBe('codex');
    expect(d('yarn dlx @anthropic-ai/claude-code@1.2.3 --resume', 'bash')).toBe('claude-code');
    expect(d('bunx @openai/codex', 'zsh')).toBe('codex');
    expect(d('npm exec @openai/codex', 'bash')).toBe('codex');
  });

  it('ignores one-shot and informational uses', () => {
    expect(d('claude -p "hi"', 'bash')).toBeUndefined();
    expect(d('claude --print hello', 'bash')).toBeUndefined();
    expect(d('claude --version', 'bash')).toBeUndefined();
    expect(d('claude mcp list', 'bash')).toBeUndefined();
    expect(d('claude update', 'bash')).toBeUndefined();
    expect(d('codex exec "run tests"', 'bash')).toBeUndefined();
    expect(d('codex login', 'bash')).toBeUndefined();
    expect(d('codex --help', 'pwsh')).toBeUndefined();
    expect(d('codex mcp add x', 'bash')).toBeUndefined();
    expect(d('npx @openai/codex --version', 'bash')).toBeUndefined();
    expect(d('agy -p "hi"', 'zsh')).toBeUndefined();
    expect(d('agy --print "hi"', 'bash')).toBeUndefined();
    expect(d('agy --prompt "hi"', 'zsh')).toBeUndefined();
    expect(d('agy models', 'zsh')).toBeUndefined();
    expect(d('agy mcp list', 'bash')).toBeUndefined();
    expect(d('agy --version', 'zsh')).toBeUndefined();
    expect(d('agy --help', 'zsh')).toBeUndefined();
  });

  it('recognises `stili work` as Claude Code, and no other stili command', () => {
    expect(d('stili work', 'zsh')).toBe('claude-code');
    expect(d('cd proj && stili work', 'zsh')).toBe('claude-code');
    expect(d('/Users/me/.local/bin/stili work --model sonnet', 'bash')).toBe('claude-code');
    for (const line of [
      'stili', 'stili ls', 'stili add x', 'stili open', 'stili serve', 'stili stop', 'stili status',
      'stili work --help', 'stili work --version', 'stili work -p hi', 'stili work --print hi', 'echo stili work'
    ]) {
      expect(d(line, 'zsh'), line).toBeUndefined();
    }
  });

  it('ignores look-alikes, quoted text and piped output', () => {
    expect(d('claudette', 'bash')).toBeUndefined();
    expect(d('echo claude', 'bash')).toBeUndefined();
    expect(d('echo "cd x; claude"', 'bash')).toBeUndefined();
    expect(d('which claude', 'bash')).toBeUndefined();
    expect(d('claude | tee out.txt', 'bash')).toBeUndefined();
    expect(d('npx cowsay hi', 'bash')).toBeUndefined();
    expect(d('', 'bash')).toBeUndefined();
  });
});

describe('detectAgentRun (aliases)', () => {
  // what zsh hands to preexec for `alias claude-work='CLAUDE_CONFIG_DIR="$HOME/.claude-work" claude'`
  const work = 'CLAUDE_CONFIG_DIR="$HOME/.claude-work" claude';

  it('finds the agent behind an alias and names the alias', () => {
    expect(run('claude-work', work, 'zsh')).toEqual({ agentId: 'claude-code', viaAlias: { name: 'claude-work' } });
    expect(run('claude-work --resume', `${work} --resume`, 'zsh')).toEqual({ agentId: 'claude-code', viaAlias: { name: 'claude-work' } });
    expect(run('cx', 'codex --model gpt-5', 'bash')).toEqual({ agentId: 'codex', viaAlias: { name: 'cx' } });
    expect(run('ag', 'agy --dangerously-skip-permissions', 'zsh')).toEqual({ agentId: 'antigravity', viaAlias: { name: 'ag' } });
  });

  it('says nothing about an alias when the agent is typed by its own name', () => {
    expect(run('claude --resume', undefined, 'zsh')).toEqual({ agentId: 'claude-code' });
    expect(run('claude', 'claude --verbose', 'zsh')).toEqual({ agentId: 'claude-code' });
  });

  it('marks a stili worker, typed directly or through an alias', () => {
    expect(run('stili work', '', 'zsh')).toEqual({ agentId: 'claude-code', stili: true });
    expect(run('cd proj && stili work', undefined, 'zsh')).toEqual({ agentId: 'claude-code', stili: true });
    expect(run('/Users/me/.local/bin/stili work --model sonnet', undefined, 'zsh')).toEqual({ agentId: 'claude-code', stili: true });
    expect(run('sw', 'stili work', 'zsh')).toEqual({ agentId: 'claude-code', stili: true, viaAlias: { name: 'sw' } });
    expect(run('stili ls', '', 'zsh')).toBeUndefined();
    expect(run('stili add x', '', 'zsh')).toBeUndefined();
    expect(run('stili work --help', '', 'zsh')).toBeUndefined();
    expect(run('echo stili work', '', 'zsh')).toBeUndefined();
  });

  it('keeps the one-shot rules for what the alias expands to', () => {
    expect(run('claude-work -p hi', `${work} -p hi`, 'zsh')).toBeUndefined();
    expect(run('claude-work --version', `${work} --version`, 'zsh')).toBeUndefined();
    expect(run('claude-work mcp list', `${work} mcp list`, 'zsh')).toBeUndefined();
    expect(run('claude-work', undefined, 'zsh')).toBeUndefined();
  });

  it('gives no alias name when typing it again would not repeat what ran', () => {
    for (const [typed, expanded] of [
      ['cd x && claude-work', `cd x && ${work}`],
      ['FOO=1 claude-work', `FOO=1 ${work}`],
      ['time claude-work', `time ${work}`],
      ['./start claude-work', `claude`]
    ] as const) {
      expect(run(typed, expanded, 'zsh'), typed).toEqual({ agentId: 'claude-code', viaAlias: {} });
    }
  });
});
