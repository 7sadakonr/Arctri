import { useState } from 'react';
import { gateFolder } from '@shared/agents/task-gate';
import { useT } from '@/lib/i18n';
import { useSessions } from '@/stores/sessions';

/** The command a teammate's task must pass in the project in front, before Claude Code marks it done. */
export function TaskGateRow({ gates, save }: { gates: Record<string, string>; save: (gates: Record<string, string>) => void }) {
  const t = useT();
  // the folder the tab in front is in; a check already set for a folder above it is the one shown
  const cwd = useSessions((s) => (s.activeId ? s.infos[s.activeId]?.cwd?.path : undefined));
  const root = cwd ? (gateFolder(gates, cwd) ?? cwd) : undefined;
  const [draft, setDraft] = useState<string | null>(null);
  if (!root) return null;
  const value = draft ?? gates[root] ?? '';
  const commit = () => {
    if (draft === null) return;
    const { [root]: _old, ...others } = gates;
    save(draft.trim() ? { ...others, [root]: draft.trim() } : others);
    setDraft(null);
  };
  return (
    <div className="py-3">
      <label className="block text-[13px] text-fg" htmlFor="task-gate">{t('settings.taskGate', { project: root.split(/[\\/]/).filter(Boolean).pop() ?? root })}</label>
      <p className="mb-2 text-[12px] leading-snug text-fg-muted">{t('settings.taskGateHint')}</p>
      <input
        id="task-gate"
        data-testid="task-gate"
        value={value}
        maxLength={500}
        spellCheck={false}
        placeholder="npm test"
        className="w-full rounded-md border border-border bg-bg px-2 py-1 font-mono text-[12px] text-fg outline-none focus-visible:ring-1 focus-visible:ring-accent"
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === 'Enter') commit();
        }}
      />
    </div>
  );
}
