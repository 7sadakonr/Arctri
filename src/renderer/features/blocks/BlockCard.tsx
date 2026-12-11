import { ChevronDown, ChevronRight, Copy, CopyPlus, Loader2, RotateCcw } from 'lucide-react';
import { memo } from 'react';
import { blockText, type CommandBlock } from '@shared/types/block';
import { formatDuration } from '@shared/i18n';
import { Tip } from '@/components/ui/tooltip';
import { cn } from '@/lib/cn';
import { copyText } from '@/lib/clipboard';
import { useT } from '@/lib/i18n';
import { useUi } from '@/stores/ui';
import { SnapshotView } from './styled-lines';

const leaf = (p: string) => p.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || p;

export const BlockCard = memo(function BlockCard({
  block, selected, onSelect, onToggle, onRerun, onCopied
}: {
  block: CommandBlock;
  selected: boolean;
  onSelect: () => void;
  onToggle: () => void;
  onRerun: () => void;
  onCopied: () => void;
}) {
  const t = useT();
  const dark = useUi((s) => s.prefs.theme === 'dark');
  const duration = block.endedAt ? block.endedAt - block.startedAt : undefined;
  const hasOutput = !!block.output && block.output.charCount > 0;
  const lines = hasOutput ? block.output!.lines.length : 0;
  const collapsed = hasOutput && block.collapsed;
  const failed = block.status === 'failed';

  const act = (label: string, icon: React.ReactNode, fn: () => void) => (
    <Tip label={label} side="bottom">
      <button
        aria-label={label}
        onClick={(e) => {
          e.stopPropagation();
          fn();
        }}
        className="rounded p-1 text-fg-muted hover:bg-hover hover:text-fg"
      >
        {icon}
      </button>
    </Tip>
  );

  return (
    <section
      data-block-id={block.id}
      data-status={block.status}
      onMouseDown={onSelect}
      className={cn(
        'group fade-in relative border-b border-border',
        failed && 'bg-danger/10',
        selected && 'ring-1 ring-inset ring-accent/50'
      )}
    >
      {failed && <span aria-hidden className="absolute inset-y-0 left-0 w-[3px] bg-danger" />}
      <header
        className={cn('relative flex items-start gap-2 px-4 py-2.5', hasOutput && 'cursor-pointer')}
        onClick={() => {
          // dragging across the command to copy it must not open the block
          if (hasOutput && !window.getSelection()?.toString()) onToggle();
        }}
      >
        {/* the column is kept for blocks without output too, so the commands line up */}
        <span className="mt-0.5 flex w-3.5 shrink-0 justify-center">
          {hasOutput && (
            <button
              data-testid="block-toggle"
              aria-expanded={!collapsed}
              aria-label={collapsed ? t('block.expand') : t('block.collapse')}
              onClick={(e) => {
                e.stopPropagation();
                onToggle();
              }}
              className="text-fg-muted hover:text-fg"
            >
              {collapsed ? <ChevronRight size={14} /> : <ChevronDown size={14} />}
            </button>
          )}
        </span>
        <div className="min-w-0 flex-1">
          <pre className="m-0 whitespace-pre-wrap break-words font-mono text-[13px] font-semibold leading-snug">
            {block.cwd && <span className="mr-2 font-normal text-fg-muted">{leaf(block.cwd.path)}</span>}
            {block.command}
          </pre>
        </div>
        <div className="group-hover:invisible flex shrink-0 items-center gap-1.5 text-[11px] text-fg-muted">
          {block.status === 'running' && <Loader2 size={13} className="animate-spin text-warn" />}
          {block.exitCode !== undefined && block.exitCode !== 0 && (
            <span className="font-medium text-danger">{t('block.exit', { code: block.exitCode })}</span>
          )}
          {lines > 0 && <span>{lines === 1 ? t('block.line') : t('block.lines', { n: lines })}</span>}
          {duration !== undefined && <span>{formatDuration(duration)}</span>}
          {block.usedAltScreen && <span>{t('block.interactive')}</span>}
        </div>
        {/* over the right end of the row, taking no room of its own: showing it must not move or re-wrap anything */}
        <div
          onClick={(e) => e.stopPropagation()}
          className="pointer-events-none absolute right-3 top-1.5 flex gap-0.5 rounded-md border border-border bg-panel p-0.5 opacity-0 group-hover:pointer-events-auto group-hover:opacity-100 focus-within:pointer-events-auto focus-within:opacity-100"
        >
          {act(t('block.copyCommand'), <Copy size={13} />, () => void copyText(block.command).then(onCopied))}
          {hasOutput && act(t('block.copyOutput'), <CopyPlus size={13} />, () => void copyText(blockText(block.output)).then(onCopied))}
          {act(t('block.rerun'), <RotateCcw size={13} />, onRerun)}
        </div>
      </header>
      {!collapsed && hasOutput && (
        <div className="px-4 pb-3">
          {block.output!.truncated && <div className="mb-1 text-[11px] text-warn">{t('block.truncated')}</div>}
          <SnapshotView snapshot={block.output!} dark={dark} />
        </div>
      )}
    </section>
  );
});
