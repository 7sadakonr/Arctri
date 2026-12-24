import { useEffect, useRef, useState } from 'react';
import type { TranscriptEntry } from '@shared/types/transcript';
import { useT } from '@/lib/i18n';
import { cn } from '@/lib/cn';

const POLL_MS = 1000;

/** What a subagent or teammate of an agent has done: its prompt, what it said, the tools it called, and what they returned. Read-only; it follows the file while it grows. */
export function TranscriptView({ sessionId, agentId }: { sessionId: string; agentId: string }) {
  const t = useT();
  const [entries, setEntries] = useState<TranscriptEntry[] | null>(null);
  const [gone, setGone] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const stick = useRef(true);

  useEffect(() => {
    let live = true;
    let mtime: number | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const tick = async (): Promise<void> => {
      const v = await window.arctri.agentTranscript.read(sessionId, agentId, mtime).catch(() => null);
      if (!live) return;
      if (!v) setGone(true);
      else {
        setGone(false);
        mtime = v.mtime;
        if (v.changed) setEntries(v.entries);
      }
      timer = setTimeout(() => void tick(), POLL_MS);
    };
    void tick();
    return () => {
      live = false;
      if (timer) clearTimeout(timer);
    };
  }, [sessionId, agentId]);

  useEffect(() => {
    const el = box.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [entries]);

  if (!entries) return <div className="absolute inset-0 flex items-center justify-center text-[12px] text-fg-muted">{gone ? t('transcript.gone') : t('viewer.loading')}</div>;
  return (
    <div
      ref={box}
      data-testid="transcript-view"
      className="absolute inset-0 overflow-y-auto px-5 py-4 text-[13px]"
      onScroll={(e) => {
        const el = e.currentTarget;
        stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40; // follows the end until the person scrolls up
      }}
    >
      {gone && <div className="mb-3 text-[12px] text-fg-muted">{t('transcript.gone')}</div>}
      {entries.length === 0 && <div className="text-fg-muted">{t('transcript.empty')}</div>}
      <div className="mx-auto flex max-w-3xl flex-col gap-2">
        {entries.map((e, i) => (
          <Entry key={i} e={e} t={t} />
        ))}
      </div>
    </div>
  );
}

function Entry({ e, t }: { e: TranscriptEntry; t: (k: 'transcript.you' | 'transcript.agent') => string }) {
  if (e.kind === 'tool')
    return (
      <div className="flex min-w-0 gap-2 font-mono text-[12px] text-fg-muted">
        <span className="shrink-0 text-fg">{e.name}</span>
        <span className="min-w-0 truncate">{e.summary}</span>
      </div>
    );
  if (e.kind === 'result')
    return <pre className="max-h-24 overflow-hidden whitespace-pre-wrap break-words rounded-md bg-hover px-2.5 py-1.5 font-mono text-[11.5px] text-fg-muted">{e.text}</pre>;
  const user = e.role === 'user';
  return (
    <div className={cn('whitespace-pre-wrap break-words rounded-lg px-3 py-2', user ? 'bg-hover text-fg-muted' : 'text-fg')}>
      <div className="mb-0.5 text-[11px] font-medium text-fg-muted">{user ? t('transcript.you') : t('transcript.agent')}</div>
      {e.text}
    </div>
  );
}
