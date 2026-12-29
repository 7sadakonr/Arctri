import { z } from 'zod';
import { isStiliWorktree } from '@shared/stili';
import type { StiliAgent, StiliCard, StiliCardStatus, StiliProject, StiliSnapshot, StiliStep } from '@shared/types/stili';

const MAX_CARDS = 200;

/** Running work first, then what needs the person, then the rest; `closed` cards are not shown at all. */
const ORDER: Record<Exclude<StiliCardStatus, 'closed'>, number> = { running: 0, escalated: 1, queued: 2, pr: 3, done: 4, stopped: 5, backlog: 6 };

const text = z.string();
/** An optional field of the wrong shape is left out; it does not cost the whole entry. */
const maybe = text.optional().catch(undefined);
const list = z.array(z.unknown());
const optionalList = list.optional().catch(undefined);
const wsSchema = z.object({ dir: text, branch: maybe }).optional().catch(undefined);

const rootSchema = z.object({
  projects: list,
  tasks: list,
  running: z.record(text, z.unknown()).optional(),
  terminals: z.object({ sessions: list.optional(), questions: list.optional() }).optional()
});
const projectSchema = z.object({ id: text, name: text, path: text });
const taskSchema = z.object({
  id: text,
  projectId: text,
  key: text,
  title: text,
  status: z.enum(['backlog', 'queued', 'running', 'done', 'pr', 'escalated', 'stopped', 'closed']),
  reason: maybe,
  prUrl: maybe,
  session: maybe,
  adopted: z.boolean().optional().catch(undefined),
  startedAt: z.number().int().positive().optional().catch(undefined),
  ws: wsSchema,
  steps: optionalList,
  team: z.object({ members: optionalList }).optional().catch(undefined)
});
const stepSchema = z.object({ id: text, title: text, status: z.enum(['todo', 'doing', 'done', 'failed']), ws: wsSchema });
const memberSchema = z.object({ id: text, name: text });
const runningSchema = z.object({ agents: z.record(text, z.unknown()).optional().catch(undefined), questions: optionalList, now: maybe });
const runningState = z.enum(['busy', 'waiting', 'paused', 'idle']);
const sessionSchema = z.object({ sessionId: text, projectId: maybe, worker: z.boolean().catch(false), agents: optionalList });
const terminalAgentSchema = z.object({ id: text, type: maybe, title: maybe, status: z.enum(['doing', 'done']), activity: maybe, parent: maybe });
const questionSchema = z.object({ sessionId: text });

/** The entries of a list that have the right shape; the others are skipped one by one. */
function each<T>(items: unknown[] | undefined, schema: z.ZodType<T>): T[] {
  return (items ?? []).flatMap((item) => {
    const r = schema.safeParse(item);
    return r.success ? [r.data] : [];
  });
}

const firstLine = (s: string, max: number): string => (s.trim().split(/\r?\n/)[0] ?? '').slice(0, max);

/** Turns the answer of stili's `/api/state` into what Arctri shows; `undefined` when it is not that answer. Every other field is dropped. */
export function toSnapshot(raw: unknown, folderExists: (p: string) => boolean): StiliSnapshot | undefined {
  const root = rootSchema.safeParse(raw);
  if (!root.success) return undefined;
  const { running = {}, terminals = {} } = root.data;
  const sessions = each(terminals.sessions, sessionSchema);
  const questions = each(terminals.questions, questionSchema);
  const worktreeOf = (ws: { dir: string } | undefined): string | undefined => (ws && isStiliWorktree(ws.dir) && folderExists(ws.dir) ? ws.dir : undefined);

  const projects: StiliProject[] = each(root.data.projects, projectSchema).map((p) => ({
    ...p,
    workers: sessions.filter((s) => s.worker && s.projectId === p.id).length
  }));

  // ordered and capped before the folders are looked at, so a long history costs no disk work
  const tasks = each(root.data.tasks, taskSchema)
    .flatMap((t) => (t.status === 'closed' ? [] : [{ t, status: t.status }]))
    .sort((a, b) => ORDER[a.status] - ORDER[b.status])
    .slice(0, MAX_CARDS);

  const cards = tasks.map(({ t, status }): StiliCard => {
    const rawSteps = each(t.steps, stepSchema);
    const steps = rawSteps.map((s): StiliStep => {
      const worktree = worktreeOf(s.ws);
      return { id: s.id, title: firstLine(s.title, 200), status: s.status, ...(worktree ? { worktree } : {}) };
    });
    const names = new Map([...each(t.team?.members, memberSchema).map((m) => [m.id, m.name] as const), ...rawSteps.map((s) => [s.id, s.title] as const)]);

    const run = runningSchema.safeParse(Object.hasOwn(running, t.id) ? running[t.id] : undefined);
    const agents: StiliAgent[] = [];
    for (const [id, value] of Object.entries((run.success && run.data.agents) || {})) {
      const state = runningState.safeParse(value);
      if (!state.success || state.data === 'idle') continue;
      agents.push({ id, title: firstLine(names.get(id) ?? id, 200), state: state.data === 'busy' ? 'working' : state.data });
    }

    // the card's own terminal counts only while the card runs; a finished card's session may be doing something else by now
    const session = status === 'running' ? t.session : undefined;
    for (const terminal of sessions.filter((s) => session && s.sessionId === session)) {
      for (const a of each(terminal.agents, terminalAgentSchema)) {
        const activity = a.activity ? firstLine(a.activity, 120) : '';
        agents.push({
          id: a.id,
          title: firstLine(a.title || a.type || a.id, 200),
          state: a.status === 'doing' ? 'working' : 'done',
          ...(activity ? { activity } : {}),
          ...(a.parent ? { parent: a.parent } : {})
        });
      }
    }

    const reason = t.reason ? firstLine(t.reason, 300) : '';
    const worktree = worktreeOf(t.ws);
    const doing = run.success && run.data.now ? firstLine(run.data.now, 120) : '';
    return {
      id: t.id,
      projectId: t.projectId,
      key: t.key,
      title: firstLine(t.title, 200),
      status,
      ...(reason ? { reason } : {}),
      ...(t.prUrl?.startsWith('https://') ? { prUrl: t.prUrl } : {}),
      ...(t.session ? { sessionId: t.session } : {}),
      ...(worktree ? { worktree } : {}),
      ...(t.ws?.branch ? { branch: t.ws.branch } : {}),
      ...(t.adopted ? { terminal: true as const } : {}),
      ...(t.startedAt ? { startedAt: t.startedAt } : {}),
      ...(doing ? { now: doing } : {}),
      steps,
      agents,
      asks: ((run.success && run.data.questions?.length) || 0) + questions.filter((q) => session && q.sessionId === session).length
    };
  });

  return { state: 'on', projects, cards };
}
