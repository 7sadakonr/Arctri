import { ChevronRight } from 'lucide-react';
import { useState } from 'react';
import type { MemberState, TeamMember } from '@shared/types/team';
import { cn } from '@/lib/cn';
import { useT } from '@/lib/i18n';
import { useAgentTeams } from '@/stores/agent-teams';
import { useLayout } from '@/stores/layout';
import { useSessions } from '@/stores/sessions';
import { StatusDot } from './StatusDot';
import type { FiveState } from './priority';

const FIVE: Record<MemberState, FiveState> = { working: 'working', idle: 'idle', 'needs-approval': 'blocked', waiting: 'blocked' };

/** What shows under an agent of the Agents list: the task list of its team, then one row per teammate or subagent. */
export function TeamRows({ sessionId, indent }: { sessionId: string; indent: boolean }) {
  const t = useT();
  const members = useAgentTeams((s) => s.byId[sessionId]);
  const tasks = useAgentTeams((s) => s.tasks[sessionId]);
  const [open, setOpen] = useState(false);
  const done = tasks?.filter((x) => x.status === 'completed').length ?? 0;
  /** What the member is doing, in the words of its state. */
  const doing = (m: TeamMember): string =>
    m.state === 'needs-approval' ? t('team.asks', { tool: m.tool ?? '' })
    : m.state === 'waiting' ? t('team.waiting')
    : m.state === 'idle' ? t('team.idle')
    : (m.activity ?? '');

  return (
    <>
      {tasks && (
        <button
          type="button"
          data-testid="agent-tasks"
          aria-expanded={open}
          onClick={() => setOpen((v) => !v)}
          className={cn('flex w-full items-center gap-1 rounded-lg py-0.5 pr-2.5 text-left text-[11px] text-fg-muted outline-none hover:bg-hover hover:text-fg focus-visible:ring-1 focus-visible:ring-accent', indent ? 'pl-12' : 'pl-7')}
        >
          <ChevronRight size={11} className={cn('shrink-0 transition-transform', open && 'rotate-90')} />
          <span className="tabular-nums">{t('team.tasks', { done, total: tasks.length })}</span>
        </button>
      )}
      {open && tasks?.map((x) => (
        <div key={x.id} data-testid="agent-task" title={x.subject} className={cn('flex items-center gap-2 py-0.5 pr-2.5 text-[11px] text-fg-muted', indent ? 'pl-14' : 'pl-9')}>
          <span aria-hidden className="w-3 shrink-0 text-center">{x.status === 'completed' ? '✓' : x.status === 'in_progress' ? '▸' : '·'}</span>
          <span className={cn('min-w-0 flex-1 truncate', x.status === 'completed' && 'line-through')}>{x.subject}</span>
          <span className="sr-only">{t(`team.task.${x.status}` as 'team.task.pending')}</span>
          {x.owner && <span className="shrink-0">{x.owner}</span>}
        </div>
      ))}
      {(members ?? []).map((m) => (
        <button
          key={`${sessionId}:${m.id ?? m.name}`}
          type="button"
          role="listitem"
          data-testid="agent-teammate"
          data-state={m.state ?? 'unknown'}
          title={[m.name, m.kind, m.task].filter(Boolean).join(' · ')}
          onClick={() => {
            useSessions.getState().setActive(sessionId); // brings its Space (and the lead's tab) to the front first
            if (m.id) useLayout.getState().openTranscript({ sessionId, agentId: m.id, title: m.name });
          }}
          className={cn('flex w-full items-center gap-2 rounded-lg py-1 pr-2.5 text-left text-[12px] text-fg-muted hover:bg-hover', indent ? 'pl-12' : 'pl-7')}
        >
          <StatusDot five={m.state ? FIVE[m.state] : undefined} />
          <span className="shrink-0 text-fg">{m.name}</span>
          <span className={cn('min-w-0 flex-1 truncate', (m.state === 'needs-approval' || m.state === 'waiting') && 'text-warn')}>{doing(m)}</span>
        </button>
      ))}
    </>
  );
}
