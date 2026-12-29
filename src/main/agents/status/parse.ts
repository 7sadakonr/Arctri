import { z } from 'zod';
import { activityOf } from '@shared/agents/activity';
import { cleanAgentTopic } from '@shared/agents/topic';
import type { AgentId } from '@shared/types/agent';
import type { AgentState, AgentStatusEvent } from '@shared/types/agent-status';
import type { TeamTaskEvent } from '@shared/types/team';

/** What the hook script writes: the session secret plus the CLI's own payload, untouched. */
export const envelopeSchema = z.object({
  nonce: z.string().min(1).max(100),
  agent: z.enum(['claude', 'codex', 'antigravity', 'antigravity-title']),
  /** The model in use as the hook script found it; empty when it did not. */
  model: z.string().max(200).optional(),
  payload: z.unknown()
});

const claudePayload = z.object({
  hook_event_name: z.string().max(80),
  session_id: z.string().max(200).optional(),
  notification_type: z.string().max(80).optional(),
  tool_name: z.string().max(200).optional(),
  tool_input: z.unknown().optional(),
  /** SessionStart names the model: an id, or an object with `id` / `display_name`. */
  model: z.unknown().optional(),
  transcript_path: z.string().max(1000).optional(),
  /** Set on every event that happens inside a subagent or teammate. */
  agent_id: z.string().max(100).optional(),
  agent_type: z.string().max(100).optional(),
  /** PostToolUse: what the tool answered. */
  tool_response: z.unknown().optional(),
  /** TaskCreated. */
  task_id: z.string().max(40).optional(),
  task_subject: z.string().max(2000).optional(),
  teammate_name: z.string().max(100).optional(),
  /** Stop lists what still runs in the background; an unexpected shape is ignored, not a reason to drop the event. */
  background_tasks: z.array(z.object({ id: z.string().max(100).optional(), type: z.string().max(40).optional(), status: z.string().max(40).optional() }).passthrough()).max(200).optional().catch(undefined)
});

const taskUpdateInput = z.object({
  taskId: z.string().max(40),
  status: z.enum(['pending', 'in_progress', 'completed', 'deleted']).optional(),
  owner: z.string().max(200).optional(),
  subject: z.string().max(2000).optional()
});

const SAFE_ID = /^[A-Za-z0-9_-]{1,100}$/;
/** A name or subject shown as it is reported: one line, no control characters, cut short. */
const plain = (s: string, max: number): string => s.replace(/[\u0000-\u001f\u007f-\u009f]+/g, ' ').trim().slice(0, max);

/** The change a hook payload makes to the task list of a team, if it makes one. */
function taskEvent(p: z.infer<typeof claudePayload>): TeamTaskEvent | undefined {
  const event = p.hook_event_name;
  if (event === 'TaskCreated') {
    if (!p.task_id || !SAFE_ID.test(p.task_id)) return undefined;
    return {
      op: 'created', id: p.task_id,
      ...(p.task_subject ? { subject: plain(p.task_subject, 120) } : {}), ...(p.teammate_name ? { owner: plain(p.teammate_name, 60) } : {})
    };
  }
  if (event !== 'PostToolUse' || p.tool_name !== 'TaskUpdate') return undefined;
  if ((p.tool_response as { success?: unknown } | undefined)?.success === false) return undefined; // refused, by a check for one
  const u = taskUpdateInput.safeParse(p.tool_input);
  if (!u.success || !SAFE_ID.test(u.data.taskId)) return undefined;
  const { taskId, status, owner, subject } = u.data;
  return { op: 'update', id: taskId, ...(status ? { status } : {}), ...(owner ? { owner: plain(owner, 60) } : {}), ...(subject ? { subject: plain(subject, 120) } : {}) };
}

/** What an event that happens inside a subagent or teammate says about that member; null when it says nothing. */
function memberEvent(p: z.infer<typeof claudePayload>): NonNullable<AgentStatusEvent['subagent']> | null {
  const id = p.agent_id;
  if (!id || !SAFE_ID.test(id)) return null;
  const base = { id, type: (p.agent_type ?? '').replace(/[^A-Za-z0-9 _:.-]/g, '').slice(0, 60) };
  const tool = p.tool_name ? plain(p.tool_name, 60) : undefined;
  const asks = { ...base, ...(tool ? { tool } : {}) };
  switch (p.hook_event_name) {
    case 'SubagentStart': return { ...base, phase: 'start' };
    case 'SubagentStop': return { ...base, phase: 'stop' };
    case 'TeammateIdle': return { ...base, phase: 'idle' };
    case 'PermissionRequest': return { ...asks, phase: tool === 'AskUserQuestion' ? 'waiting' : 'needs-approval' };
    case 'Elicitation': return { ...asks, phase: 'waiting' };
    case 'PreToolUse': {
      if (tool === 'AskUserQuestion') return { ...asks, phase: 'waiting' };
      const activity = p.tool_name ? activityOf(p.tool_name, p.tool_input) : undefined;
      return { ...base, phase: 'tool', ...(activity ? { activity } : {}) };
    }
    case 'PostToolUse':
    case 'PostToolUseFailure':
    case 'ElicitationResult': return { ...base, phase: 'tool' };
    default: return null;
  }
}

const codexPayload = z.object({
  type: z.string().max(80),
  'thread-id': z.string().max(200).optional(),
  thread_id: z.string().max(200).optional()
});

const antigravityPayload = z.object({
  hookEventName: z.string().max(80),
  conversationId: z.string().max(200).optional(),
  modelName: z.string().max(200).optional(),
  transcriptPath: z.string().max(1000).optional(),
  terminationReason: z.string().max(80).optional(),
  toolCall: z.object({
    id: z.string().max(200).optional(),
    name: z.string().max(200),
    args: z.unknown().optional()
  }).optional()
});

const antigravityTitlePayload = z.object({
  agent_state: z.string().max(80),
  tool_confirmation_pending: z.boolean().optional(),
  conversation_id: z.string().max(200).optional(),
  session_id: z.string().max(200).optional(),
  conversation_title: z.string().max(500).optional(),
  transcript_path: z.string().max(1000).optional(),
  model: z.unknown().optional()
});

type Base = { sessionId: string; now: number };

/** Event names verified against Claude Code 2.1.x hooks (see ADR-010). Anything not listed is not guessed at: it is dropped. */
const MODEL = /^[A-Za-z0-9._:/@+()-]+( [A-Za-z0-9._:/@+()-]+)*$/; // an id (claude-opus-5-5) or a name as /model shows it (Opus 5.5, Gemini 4 Neon (High))
/** A model name is shown as it is reported, so it must be plain: anything else is ignored. */
export const cleanModel = (m: string | undefined): string | undefined => (m && m.length <= 80 && MODEL.test(m) ? m : undefined);

/** The model as the SessionStart payload names it. */
const payloadModel = (m: unknown): string | undefined => {
  if (typeof m === 'string') return cleanModel(m);
  if (m && typeof m === 'object') {
    const o = m as Record<string, unknown>;
    for (const k of ['display_name', 'id']) if (typeof o[k] === 'string' && cleanModel(o[k] as string)) return o[k] as string;
  }
  return undefined;
};

const SAFE_TRANSCRIPT = /^\/[A-Za-z0-9._/@+ -]+\.jsonl$/;
/** A transcript is followed only when its path is plain and absolute: it comes from the agent's own payload. */
export const cleanTranscriptPath = (p: string | undefined): string | undefined => (p && !p.includes('..') && SAFE_TRANSCRIPT.test(p) ? p : undefined);

export function parseClaudeHook(payload: unknown, b: Base): AgentStatusEvent | null {
  const p = claudePayload.safeParse(payload);
  if (!p.success) return null;
  const { hook_event_name: event, notification_type: nt, session_id, tool_name } = p.data;
  const task = taskEvent(p.data);
  const head = {
    sessionId: b.sessionId, agentId: 'claude-code' as AgentId, timestamp: b.now, source: 'claude-hook' as const, confidence: 'high' as const,
    ...(session_id ? { agentSessionId: session_id } : {})
  };
  // these, and whatever happens inside a member, concern the team only: the state placeholder is never reduced
  const inMember = !!p.data.agent_id || event === 'SubagentStart' || event === 'SubagentStop' || event === 'TeammateIdle';
  if (inMember || event === 'TaskCreated') {
    const subagent = inMember ? memberEvent(p.data) : null;
    if (!subagent && !task) return null;
    return { ...head, state: 'working', detail: { event }, ...(subagent ? { subagent } : {}), ...(task ? { task } : {}) };
  }
  let state: AgentState | undefined;
  switch (event) {
    case 'SessionStart': state = 'ready'; break;
    case 'UserPromptSubmit':
    case 'PostToolUse':
    case 'PostToolUseFailure':
    case 'ElicitationResult': state = 'working'; break;
    // AskUserQuestion is Claude asking the user something: waiting for an answer, shown as soon as the tool starts
    // (the permission notification for it only comes several seconds later)
    case 'PreToolUse': state = tool_name === 'AskUserQuestion' ? 'waiting' : 'working'; break;
    case 'PermissionRequest': state = tool_name === 'AskUserQuestion' ? 'waiting' : 'needs-approval'; break;
    case 'Elicitation': state = 'waiting'; break;
    case 'Notification':
      // idle_prompt: Claude has finished and simply sits at its prompt, which is the normal ready state; only a question or a dialog is waiting
      state = nt === 'permission_prompt' ? 'needs-approval' : nt === 'elicitation_dialog' ? 'waiting' : nt === 'idle_prompt' ? 'ready' : undefined;
      break;
    // with a subagent still running Claude will answer again, and send another Stop when it is done
    case 'Stop': state = p.data.background_tasks?.some((t) => t.type === 'subagent' && t.status === 'running') ? 'working' : 'finished'; break;
    // SessionEnd is not used: it also comes with /clear and resume while the process lives on; the process end is known from the PTY
  }
  if (!state) return null;
  return {
    sessionId: b.sessionId, agentId: 'claude-code' as AgentId, state, timestamp: b.now, source: 'claude-hook', confidence: 'high',
    ...(session_id ? { agentSessionId: session_id } : {}),
    detail: { event, ...(nt ? { notificationType: nt } : {}), ...(tool_name && (event.startsWith('PreToolUse') || event.startsWith('PostToolUse') || event === 'PermissionRequest') ? { tool: tool_name } : {}) },
    ...(task ? { task } : {}),
    ...(event === 'Stop' && p.data.background_tasks
      ? { running: p.data.background_tasks.flatMap((t) => (t.type === 'subagent' && t.status === 'running' && t.id ? [t.id] : [])) }
      : {})
  };
}

/** Codex's `notify` program is told about `agent-turn-complete` only; approvals cannot be confirmed from it. */
export function parseCodexNotify(payload: unknown, b: Base): AgentStatusEvent | null {
  const p = codexPayload.safeParse(payload);
  if (!p.success || p.data.type !== 'agent-turn-complete') return null;
  const thread = p.data['thread-id'] ?? p.data.thread_id;
  return {
    sessionId: b.sessionId, agentId: 'codex', state: 'finished', timestamp: b.now, source: 'codex-notify', confidence: 'high',
    ...(thread ? { agentSessionId: thread } : {}), detail: { event: p.data.type }
  };
}

/** Antigravity lifecycle hooks (`~/.gemini/config/hooks.json`, camelCase protojson payloads). */
export function parseAntigravityHook(payload: unknown, b: Base): AgentStatusEvent | null {
  const p = antigravityPayload.safeParse(payload);
  if (!p.success) return null;
  const { hookEventName: event, conversationId, terminationReason, toolCall } = p.data;
  const tool = toolCall?.name;
  let state: AgentState | undefined;
  switch (event) {
    case 'SessionStart': state = 'ready'; break;
    case 'PreInvocation':
    case 'PostToolUse':
    case 'PostInvocation': state = 'working'; break;
    case 'PreToolUse': state = tool === 'ask_question' ? 'waiting' : 'working'; break;
    case 'Stop': state = terminationReason === 'USER_CANCELED' ? 'ready' : 'finished'; break;
  }
  if (!state) return null;
  return {
    sessionId: b.sessionId, agentId: 'antigravity', state, timestamp: b.now, source: 'antigravity-hook', confidence: 'high',
    ...(conversationId ? { agentSessionId: conversationId } : {}),
    detail: { event, ...(tool && (event === 'PreToolUse' || event === 'PostToolUse') ? { tool } : {}) }
  };
}

/** Antigravity per-session `title` callback (`--settings`, JSON state payload emitted on every agent_state change). */
export function parseAntigravityTitle(payload: unknown, b: Base): AgentStatusEvent | null {
  const p = antigravityTitlePayload.safeParse(payload);
  if (!p.success) return null;
  const { agent_state: rawState, tool_confirmation_pending: pending, conversation_id, session_id } = p.data;
  let state: AgentState | undefined;
  let event: string;
  if (pending) {
    state = 'needs-approval';
    event = 'title:approval';
  } else {
    event = `title:${rawState}`;
    switch (rawState) {
      case 'initializing':
      case 'authenticating': state = 'starting'; break;
      case 'idle': state = 'ready'; break;
      case 'working':
      case 'tool_use': state = 'working'; break;
      case 'reviewing': state = 'waiting'; break;
      case 'error': state = 'finished'; break;
    }
  }
  if (!state) return null;
  const cid = conversation_id || session_id;
  return {
    sessionId: b.sessionId, agentId: 'antigravity', state, timestamp: b.now, source: 'antigravity-title', confidence: 'high',
    ...(cid ? { agentSessionId: cid } : {}),
    detail: { event }
  };
}

/** When the hook script wrote the event (it adds `ts`: nanoseconds, or seconds where `date` has no `%N`). Only for measuring delay. */
export function sentAtMs(text: string): number | undefined {
  const m = /"ts":(\d{9,19})/.exec(text.slice(0, 200));
  if (!m) return undefined;
  const n = Number(m[1]);
  return n > 1e17 ? n / 1e6 : n > 1e11 ? n : n * 1000;
}

/** The file is from this tab's own hook (right secret, right shape), whether or not it describes a status we use. */
export function isTrustedEnvelope(text: string, expectedNonce: string): boolean {
  if (text.length > 64 * 1024) return false;
  try {
    const e = envelopeSchema.safeParse(JSON.parse(text));
    return e.success && e.data.nonce === expectedNonce;
  } catch {
    return false;
  }
}

export function parseEnvelope(text: string, expectedNonce: string, b: Base): AgentStatusEvent | null {
  if (text.length > 64 * 1024) return null;
  let json: unknown;
  try {
    json = JSON.parse(text);
  } catch {
    return null;
  }
  const e = envelopeSchema.safeParse(json);
  if (!e.success || e.data.nonce !== expectedNonce) return null;
  const ev =
    e.data.agent === 'claude' ? parseClaudeHook(e.data.payload, b)
    : e.data.agent === 'antigravity' ? parseAntigravityHook(e.data.payload, b)
    : e.data.agent === 'antigravity-title' ? parseAntigravityTitle(e.data.payload, b)
    : parseCodexNotify(e.data.payload, b);
  if (!ev || ev.subagent) return ev; // a member's model, activity and transcript are not the tab's
  const claude = e.data.agent === 'claude' ? claudePayload.safeParse(e.data.payload).data : undefined;
  const agy = e.data.agent === 'antigravity' ? antigravityPayload.safeParse(e.data.payload).data : undefined;
  const agyTitle = e.data.agent === 'antigravity-title' ? antigravityTitlePayload.safeParse(e.data.payload).data : undefined;
  const agyModel = agy?.modelName && agy.modelName !== 'auto' ? cleanModel(agy.modelName) : undefined;
  const model = cleanModel(e.data.model) ?? payloadModel(claude?.model) ?? payloadModel(agyTitle?.model) ?? agyModel;
  const event = ev.detail?.event;
  const activity = claude
    ? (event === 'PreToolUse' && claude.tool_name ? activityOf(claude.tool_name, claude.tool_input) : undefined)
    : agy
      ? (event === 'PreToolUse' && agy.toolCall?.name ? activityOf(agy.toolCall.name, agy.toolCall.args) : undefined)
      : undefined;
  const topic = agyTitle
    ? (agyTitle.conversation_title !== undefined
        ? (cleanAgentTopic(agyTitle.conversation_title) ?? null)
        : (!(agyTitle.conversation_id || agyTitle.session_id) ? null : undefined))
    : undefined;
  const transcriptPath = cleanTranscriptPath(claude?.transcript_path ?? agy?.transcriptPath ?? agyTitle?.transcript_path);
  return model || activity || transcriptPath || topic !== undefined
    ? {
        ...ev,
        ...(model ? { model } : {}),
        ...(activity ? { activity } : {}),
        ...(topic !== undefined ? { topic } : {}),
        ...(transcriptPath ? { transcriptPath } : {})
      }
    : ev;
}
