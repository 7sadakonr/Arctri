import type { ShellKind } from '../types/env';
import type { AgentId } from '../types/session';
import { tokenize } from '../completion/tokenize';

/** First positional words after which the CLI is not an interactive session but a one-shot command. */
const ONE_SHOT: Record<AgentId, Set<string>> = {
  'claude-code': new Set(['config', 'mcp', 'update', 'upgrade', 'doctor', 'install', 'setup-token', 'migrate-installer', 'plugin', 'plugins']),
  codex: new Set([
    'exec', 'e', 'login', 'logout', 'mcp', 'mcp-server', 'app-server', 'remote-control', 'completion', 'apply', 'a',
    'cloud', 'features', 'sandbox', 'debug', 'help', 'proto'
  ]),
  antigravity: new Set([
    'acp', 'agent', 'agents', 'changelog', 'conversations', 'help', 'install', 'login', 'logout', 'mcp',
    'mic-serve', 'models', 'plugin', 'plugins', 'remote-control', 'update', 'usage'
  ])
};
const INFO_FLAGS = new Set(['-v', '-V', '--version', '-h', '--help']);
const PACKAGES: Record<string, AgentId> = { '@anthropic-ai/claude-code': 'claude-code', '@openai/codex': 'codex' };
const PROGRAMS: Record<string, AgentId> = { claude: 'claude-code', codex: 'codex', agy: 'antigravity' };
const WRAPPERS = new Set(['command', 'exec', 'env', 'time', 'nohup', 'builtin']);

/** Splits a command line at unquoted `;`, `&&`, `||`, `|` and newlines. Pipes are kept so the left side can be ignored. */
function segments(text: string): Array<{ text: string; piped: boolean }> {
  const out: Array<{ text: string; piped: boolean }> = [];
  let quote = '';
  let cur = '';
  const push = (piped: boolean) => {
    if (cur.trim()) out.push({ text: cur, piped });
    cur = '';
  };
  for (let i = 0; i < text.length; i++) {
    const c = text[i]!;
    if (quote) {
      if (c === quote) quote = '';
      cur += c;
    } else if (c === "'" || c === '"') {
      quote = c;
      cur += c;
    } else if (c === '\n' || c === ';') push(false);
    else if (c === '&' && text[i + 1] === '&') {
      push(false);
      i++;
    } else if (c === '|' && text[i + 1] === '|') {
      push(false);
      i++;
    } else if (c === '|') push(true);
    else cur += c;
  }
  push(false);
  return out;
}

const programName = (word: string): string =>
  word.replace(/^.*[\\/]/, '').toLowerCase().replace(/\.(exe|cmd|bat|ps1)$/, '');

interface Found {
  agentId: AgentId;
  stili?: true;
}

function detectSegment(seg: string, shell: ShellKind): Found | undefined {
  const words = tokenize(seg, seg.length, shell).tokens.map((t) => t.value);
  let i = 0;
  while (i < words.length && (/^[A-Za-z_][A-Za-z0-9_]*=/.test(words[i]!) || WRAPPERS.has(programName(words[i]!)))) i++;
  const first = words[i];
  if (!first) return undefined;
  const rest = words.slice(i + 1);

  // `stili work` opens Claude Code in the same tab; its other subcommands are not an agent
  if (programName(first) === 'stili') {
    if (rest[0] !== 'work') return undefined;
    const passed = rest.slice(1);
    if (passed.some((a) => INFO_FLAGS.has(a) || a === '-p' || a === '--print')) return undefined;
    return { agentId: 'claude-code', stili: true };
  }

  let agent: AgentId | undefined = PROGRAMS[programName(first)];
  let args = rest;
  if (!agent) {
    // package runners: npx / bunx / pnpx <pkg>, pnpm dlx <pkg>, yarn dlx <pkg>, npm exec <pkg>
    const runner = programName(first);
    let r = rest;
    if (['pnpm', 'yarn'].includes(runner) && r[0] === 'dlx') r = r.slice(1);
    else if (runner === 'npm' && r[0] === 'exec') r = r.slice(1);
    else if (!['npx', 'bunx', 'pnpx'].includes(runner)) return undefined;
    while (r[0]?.startsWith('-') && r[0] !== '--') r = r.slice(1); // -y, --yes, --package=...
    if (r[0] === '--') r = r.slice(1);
    const pkg = r[0]?.replace(/(?<=.)@[^/@]*$/, ''); // drop a trailing @version
    agent = pkg ? PACKAGES[pkg] : undefined;
    args = r.slice(1);
  }
  if (!agent) return undefined;
  if (args.some((a) => INFO_FLAGS.has(a))) return undefined;
  if (agent === 'claude-code' && args.some((a) => a === '-p' || a === '--print')) return undefined;
  if (agent === 'antigravity' && args.some((a) => a === '-p' || a === '--print' || a === '--prompt')) return undefined;
  const firstPositional = args.find((a) => !a.startsWith('-'));
  if (firstPositional && ONE_SHOT[agent].has(firstPositional) && args.indexOf(firstPositional) === args.findIndex((a) => !a.startsWith('-'))) {
    return undefined;
  }
  return { agentId: agent };
}

/** The last segment of the line that starts an agent. */
function detectLine(text: string, shell: ShellKind): Found | undefined {
  const segs = segments(text);
  for (let i = segs.length - 1; i >= 0; i--) {
    const seg = segs[i]!;
    if (seg.piped) continue; // its output is being piped away: not an interactive session
    const found = detectSegment(seg.text, shell);
    if (found) return found;
  }
  return undefined;
}

/**
 * Which interactive agent CLI a typed command starts, if any. Based on the command text the shell integration
 * reports, never on what is drawn on screen. One-shot uses (`claude -p`, `codex exec`, `--version`) do not count.
 */
export function detectAgentCommand(text: string, shell: ShellKind): AgentId | undefined {
  return detectLine(text, shell)?.agentId;
}

/** A word that can be typed back into a shell as it is. */
export const isAliasName = (word: string): boolean => /^[A-Za-z0-9_.-]+$/.test(word);

export interface AgentRun {
  agentId: AgentId;
  /** Set when the agent was reached through a shell alias. `name` is there when typing it again starts the same thing. */
  viaAlias?: { name?: string };
  /** A stili worker tab: it was opened with `stili work`. */
  stili?: true;
}

/**
 * Like `detectAgentCommand`, and also sees through aliases: `expanded` is the command as the shell reports it with aliases
 * filled in. An alias may point at another account or API, so a caller must not take it for the plain agent.
 */
export function detectAgentRun(typed: string, expanded: string | undefined, shell: ShellKind): AgentRun | undefined {
  const own = detectLine(typed, shell);
  if (own) return own;
  const found = expanded ? detectLine(expanded, shell) : undefined;
  if (!found) return undefined;
  const word = typed.trim().split(/\s+/)[0]!;
  // the first word is the alias only if it is the one command of the line and the shell replaced it
  const named = segments(typed).length === 1 && isAliasName(word) && expanded!.trim().split(/\s+/)[0] !== word;
  return { ...found, viaAlias: named ? { name: word } : {} };
}
