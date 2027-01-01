import { cleanReportMessage, REPORTED_STATES, type AgentReport } from '@shared/osc/protocol';
import type { AgentId } from '@shared/types/agent';
import type { AgentState } from '@shared/types/agent-status';
import type { EnvPath } from '@shared/types/env';
import type { Space } from '@shared/types/space';
import { z } from 'zod';
import type { SpaceService, WaitUntil } from '../space-service';

export interface ToolDeps {
  service: SpaceService;
  /** The folder the calling session is in (a tab's cwd). */
  cwdOf: (sessionId: string) => EnvPath | undefined;
  statusOf: (sessionId: string) => AgentState | undefined;
  /** The caller reports its own status; false when no agent runs in that tab. */
  report?: (sessionId: string, report: AgentReport) => boolean;
  /** The caller asks for a desktop notification; false when it was held back (too often, no such tab). */
  notify?: (sessionId: string, title: string, body: string) => boolean;
  /** The command the person set to check a teammate's task in the folder it works in; empty when there is none. */
  taskGate?: (sessionId: string, dir: string) => string;
}

const id = z.string().min(1).max(100);
const schemas = {
  space_create: z.object({
    prompt: z.string().min(1).max(20_000),
    name: z.string().max(60).optional(),
    agent: z.enum(['claude-code', 'codex', 'antigravity']).optional(),
    base: z.string().max(200).optional(),
    isolate: z.boolean().optional()
  }),
  space_list: z.object({}),
  space_status: z.object({ id }),
  space_diff: z.object({ id, full: z.boolean().optional() }),
  space_send: z.object({ id, message: z.string().min(1).max(20_000) }),
  space_merge: z.object({ id: id.optional() }),
  space_delete: z.object({ id, force: z.boolean().optional() }),
  agent_spawn: z.object({
    prompt: z.string().min(1).max(20_000),
    agent: z.enum(['claude-code', 'codex', 'antigravity']).optional(),
    direction: z.enum(['right', 'down']).optional()
  }),
  agent_list: z.object({}),
  agent_read: z.object({ id, lines: z.number().int().min(1).max(500).optional() }),
  agent_wait: z.object({ id, until: z.enum(['stopped', 'blocked', 'done']).optional(), timeoutMs: z.number().int().min(1000).max(600_000).optional() }),
  agent_send: z.object({ id, message: z.string().min(1).max(20_000) }),
  agent_close: z.object({ id }),
  agent_report_status: z.object({ state: z.enum(REPORTED_STATES as unknown as [string, ...string[]]), message: z.string().max(1000).optional() }),
  notify: z.object({ title: z.string().min(1).max(200), body: z.string().max(1000).optional() })
} as const;

export const TOOL_DEFS = [
  { name: 'space_create', description: 'Use when the other agent will EDIT code: it works in its own git worktree (a "Space", on a new branch from your current one), so its files and yours cannot clash. Give it a task; bring the work back with space_merge. If it only reads, reviews or researches, use agent_spawn instead. You can open a limited number; those agents cannot open more. (isolate false starts it beside you in the same folder with no copy, the same as agent_spawn.)', input: { prompt: 'string: the task for the new agent', name: 'string?: short name', agent: '"claude-code" | "codex" | "antigravity"?', base: 'string?: base branch', isolate: 'boolean?: default true' }, required: ['prompt'] },
  { name: 'space_list', description: 'List the Spaces in this repository with their branch, owner and the agent\'s state.', input: {}, required: [] },
  { name: 'space_status', description: 'The state of one Space: its agent (working, waiting, finished), commits ahead of its base, uncommitted changes and changed files.', input: { id: 'string' }, required: ['id'] },
  { name: 'space_diff', description: 'Changed files of a Space against its base, or the full diff with full=true.', input: { id: 'string', full: 'boolean?' }, required: ['id'] },
  { name: 'space_send', description: 'Send a message to the agent of a Space you created. It is typed in when that agent is waiting.', input: { id: 'string', message: 'string' }, required: ['id', 'message'] },
  { name: 'space_merge', description: 'Merge a Space into the branch it started from (no fast-forward), then remove it. With no id it is the Space you are working in: commit everything and merge the base into your branch first. Otherwise a Space you created. Refuses with uncommitted work, aborts on conflicts.', input: { id: 'string?' }, required: [] },
  { name: 'space_delete', description: 'Delete a Space you created and its branch. Refuses when it has uncommitted or unmerged work unless force is true.', input: { id: 'string', force: 'boolean?' }, required: ['id'] },
  { name: 'agent_spawn', description: 'Use when the other agent will only READ, review, research or run something alongside: it starts in a pane beside yours on the same files (no copy) and you keep the focus. Returns its id; then agent_wait for it, agent_read what it printed, agent_send follow-up work and agent_close when done. If it will edit code use space_create, so the files cannot clash. An agent started this way cannot start agents of its own.', input: { prompt: 'string: the task for the new agent', agent: '"claude-code" | "codex" | "antigravity"?', direction: '"right" | "down"?: where the pane goes, default right' }, required: ['prompt'] },
  { name: 'agent_list', description: 'The agents in your workspace with their state (working, waiting, needs-approval, finished, ready, exited), which ones you started (mine) and which one is you.', input: {}, required: [] },
  { name: 'agent_read', description: 'What the terminal of an agent in your workspace shows now: its last lines, as text.', input: { id: 'string', lines: 'number?: how many lines, default 80, at most 500' }, required: ['id'] },
  { name: 'agent_wait', description: 'Wait until an agent in your workspace stops, and return its state. until: stopped (default: finished, ready or waiting for a person), blocked (waiting for an answer or an approval) or done (finished). Returns timedOut true if it is still busy after timeoutMs (default 120000, at most 600000): wait again, or read it.', input: { id: 'string', until: '"stopped" | "blocked" | "done"?', timeoutMs: 'number?: default 120000' }, required: ['id'] },
  { name: 'agent_send', description: 'Send more work to an agent you started. It is typed in when that agent has stopped.', input: { id: 'string', message: 'string' }, required: ['id', 'message'] },
  { name: 'agent_close', description: 'Close the pane of an agent you started.', input: { id: 'string' }, required: ['id'] },
  { name: 'agent_report_status', description: 'Tell Arctri what you are doing, so your tab shows it (a coloured dot and a one-line message) and the person is notified when you are blocked or done. state: working (you started or resumed a task), blocked (you cannot go on without the person: a question, an approval, a decision), done (the task is finished), idle (nothing to do now). message is one short line, e.g. "running the tests". Call it when a task starts, when you are blocked and when it is done; do not call it for every step.', input: { state: '"working" | "blocked" | "done" | "idle"', message: 'string?: one short line' }, required: ['state'] },
  { name: 'notify', description: 'Send the person a desktop notification when they are not looking at your tab (a long job ended, you found something they must see). It is not shown while they are looking at your tab, and it is limited to one every few seconds. Use agent_report_status for ordinary blocked or done: it notifies by itself.', input: { title: 'string: short headline', body: 'string?: one line of detail' }, required: ['title'] }
] as const;

/** The words after the type in a tool's input description decide the JSON type: `boolean?`, `number?`, `"a" | "b"?` (an enum), else a string. */
const propertySchema = (v: string): Record<string, unknown> => {
  const choices = v.match(/"[^"]+"/g)?.map((x) => x.slice(1, -1));
  if (choices && choices.length > 1) return { type: 'string', enum: choices, ...(v.includes(':') ? { description: v.slice(v.indexOf(':') + 1).trim() } : {}) };
  if (v.startsWith('boolean')) return { type: 'boolean' };
  if (v.startsWith('number')) return { type: 'number', description: v };
  return { type: 'string', description: v };
};
const jsonSchema = (d: (typeof TOOL_DEFS)[number]) => ({
  type: 'object',
  properties: Object.fromEntries(Object.entries(d.input).map(([k, v]) => [k, propertySchema(v)])),
  required: d.required
});
export const toolList = () => TOOL_DEFS.map((d) => ({ name: d.name, description: d.description, inputSchema: jsonSchema(d) }));

const brief = (s: Space, state?: AgentState, deps?: ToolDeps) => ({
  id: s.id, name: s.name, branch: s.branch, base: s.baseBranch, createdBy: s.createdBy,
  ...(s.parentId ? { parent: s.parentId } : {}),
  state: s.state,
  agent: state ?? (deps && s.sessionIds.map((x) => deps.statusOf(x)).find(Boolean)) ?? 'unknown'
});

export class ToolError extends Error {}

/** Runs one tool for the agent in session `caller`. Throws ToolError with a message the agent can act on. */
export async function callTool(deps: ToolDeps, caller: string, name: string, raw: unknown): Promise<unknown> {
  const schema = (schemas as Record<string, z.ZodTypeAny>)[name];
  if (!schema) throw new ToolError(`Unknown tool ${name}`);
  const parsed = schema.safeParse(raw ?? {});
  if (!parsed.success) throw new ToolError(`Invalid arguments: ${parsed.error.issues[0]?.message ?? 'invalid'}`);
  const a = parsed.data as Record<string, unknown>;
  const me = { sessionId: caller };
  const { service } = deps;
  const own = service.spaceOfSession(caller);
  const cwd = own?.path ?? deps.cwdOf(caller);

  const need = (): Space => {
    const s = service.get(a['id'] as string);
    if (!s) throw new ToolError('No such Space.');
    return s;
  };
  const inside = (root: string): boolean => !!cwd && (cwd.path === root || cwd.path.startsWith(`${root}/`) || cwd.path.startsWith(`${root}\\`));
  const sameRepo = (s: Space): boolean => (own ? s.repoRoot.path === own.repoRoot.path : inside(s.repoRoot.path));
  const unwrap = <T>(r: { ok: true; value: T } | { ok: false; error: string }): T => {
    if (!r.ok) throw new ToolError(r.error);
    return r.value;
  };

  switch (name) {
    case 'space_create': {
      if (a['isolate'] === false) {
        const r = unwrap(await service.openAgentHere({
          caller: me, cwd, prompt: a['prompt'] as string,
          ...(a['agent'] ? { agentId: a['agent'] as AgentId } : {})
        }));
        return { opened: 'agent beside you', space: r.space.name, tab: r.sessionId };
      }
      if (!cwd) throw new ToolError('Cannot tell which repository you are in.');
      const s = unwrap(await service.create({
        cwd, prompt: a['prompt'] as string, caller: me,
        ...(a['name'] ? { name: a['name'] as string } : {}),
        ...(a['agent'] ? { agentId: a['agent'] as AgentId } : {}),
        ...(a['base'] ? { baseBranch: a['base'] as string } : {})
      }));
      return brief(s, undefined, deps);
    }
    case 'agent_spawn': {
      const r = unwrap(await service.openAgentHere({
        caller: me, cwd, prompt: a['prompt'] as string,
        ...(a['agent'] ? { agentId: a['agent'] as AgentId } : {}),
        ...(a['direction'] ? { direction: a['direction'] as 'right' | 'down' } : {})
      }));
      return { id: r.sessionId, workspace: r.space.name, next: 'agent_wait with this id, then agent_read' };
    }
    case 'agent_list':
      return service.listAgents(me);
    case 'agent_read':
      return unwrap(await service.readAgent(me, a['id'] as string, (a['lines'] as number | undefined) ?? 80));
    case 'agent_wait':
      return unwrap(await service.waitAgent(me, a['id'] as string, (a['until'] as WaitUntil | undefined) ?? 'stopped', (a['timeoutMs'] as number | undefined) ?? 120_000));
    case 'agent_send':
      return unwrap(service.sendToAgent(me, a['id'] as string, a['message'] as string));
    case 'agent_close':
      unwrap(await service.closeAgent(me, a['id'] as string));
      return { closed: a['id'] };
    case 'agent_report_status': {
      const message = typeof a['message'] === 'string' ? cleanReportMessage(a['message']) : undefined;
      const ok = deps.report?.(caller, { state: a['state'] as AgentReport['state'], ...(message ? { message } : {}) });
      if (!ok) throw new ToolError('Arctri cannot tell which tab you run in, so the status was not shown.');
      return { reported: a['state'] };
    }
    case 'notify': {
      const title = cleanReportMessage(a['title'] as string);
      if (!title) throw new ToolError('The title is empty.');
      const body = typeof a['body'] === 'string' ? (cleanReportMessage(a['body']) ?? '') : '';
      const sent = deps.notify?.(caller, title.slice(0, 80), body) ?? false;
      return { sent, ...(sent ? {} : { note: 'Held back: too soon after the last notification.' }) };
    }
    case 'space_list':
      return service.list().filter(sameRepo).map((s) => ({ ...brief(s, undefined, deps), mine: service.canManage(s, me) }));
    case 'space_status': {
      const s = need();
      if (!sameRepo(s)) throw new ToolError('No such Space.');
      return { ...brief(s, undefined, deps), ...unwrap(await service.diff(s.id)) };
    }
    case 'space_diff': {
      const s = need();
      if (!sameRepo(s)) throw new ToolError('No such Space.');
      return a['full'] ? unwrap(await service.diffText(s.id)) : unwrap(await service.diff(s.id));
    }
    case 'space_send': {
      const s = need();
      if (!service.canManage(s, me)) throw new ToolError('Only the agent that created a Space can send to it.');
      return unwrap(service.send(s.id, a['message'] as string));
    }
    case 'space_merge': {
      const s = a['id'] ? need() : own;
      if (!s || s.kind !== 'worktree') throw new ToolError('You are not working in a task Space. Pass the id of a Space you created.');
      const r = await service.merge(s.id, me);
      if (!r.ok) throw new ToolError(r.message);
      return { merged: s.branch, into: s.baseBranch };
    }
    case 'space_delete': {
      const s = need();
      unwrap(await service.remove(s.id, a['force'] === true, me));
      return { deleted: s.name };
    }
  }
  throw new ToolError(`Unknown tool ${name}`);
}

/**
 * Arguments arriving as text (the `arctri` command sends a form) become what the schema of the tool wants: the input description
 * of the tool says which ones are numbers and booleans.
 */
export function coerceCliArgs(name: string, params: Record<string, string>): Record<string, unknown> {
  const def = TOOL_DEFS.find((d) => d.name === name);
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(params)) {
    const type = (def?.input as Record<string, string> | undefined)?.[k] ?? '';
    out[k] = type.startsWith('number') ? Number(v) : type.startsWith('boolean') ? v === 'true' || v === '1' : v;
  }
  return out;
}

/** Runs a tool for the `arctri` command and answers in text: a string as it is, anything else as indented JSON. */
export async function callToolText(deps: ToolDeps, caller: string, name: string, params: Record<string, string>): Promise<string> {
  if (name === 'whoami') return JSON.stringify(whoami(deps, caller), null, 2);
  const out = await callTool(deps, caller, name, coerceCliArgs(name, params));
  return typeof out === 'string' ? out : JSON.stringify(out, null, 2);
}

/** Who is calling: the tab, its workspace and folder, and the state of its agent. */
export function whoami(deps: ToolDeps, caller: string): Record<string, unknown> {
  const space = deps.service.spaceOfSession(caller);
  const cwd = space?.path ?? deps.cwdOf(caller)?.path;
  return {
    session: caller,
    ...(space ? { workspace: space.name, ...(space.branch ? { branch: space.branch } : {}) } : {}),
    ...(cwd ? { cwd } : {}),
    state: deps.statusOf(caller) ?? 'unknown'
  };
}

export const TOOL_NAMES: readonly string[] = TOOL_DEFS.map((d) => d.name);
