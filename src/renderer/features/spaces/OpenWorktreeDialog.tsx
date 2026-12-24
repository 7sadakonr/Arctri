import { useEffect, useMemo, useRef, useState } from 'react';
import { Dialog, DialogContent } from '@/components/ui/dialog';
import { api } from '@/lib/api';
import { cn } from '@/lib/cn';
import { tidyPath } from '@/lib/path';
import { useT } from '@/lib/i18n';
import { spaceLabel, useSpaceNames, useSpaces } from '@/stores/spaces';
import { useStili } from '@/stores/stili';
import { cardName } from '../stili/model';
import { openCheckout } from './actions';

type Checkout = { path: string; branch?: string; isMain: boolean; open: boolean; spaceId?: string };

const samePath = (p: string): string => p.replace(/[\\/]+$/, '');

/** Every checkout of a repository, to open one as a workspace. Filter by typing, move with the arrows, Enter opens. */
export function OpenWorktreeDialog() {
  const t = useT();
  const dialog = useSpaces((s) => s.dialog);
  const open = dialog?.kind === 'openWorktree';
  const space = useSpaces((st) => st.spaces.find((x) => x.id === dialog?.spaceId));
  const where = useSpaces((st) => (space ? st.where[space.id] : undefined));
  const names = useSpaceNames();
  const label = space ? { name: names.get(space.id) ?? spaceLabel(space, where).name } : undefined;
  const [items, setItems] = useState<Checkout[] | undefined>();
  const [query, setQuery] = useState('');
  const [cursor, setCursor] = useState(0);
  const [error, setError] = useState<string>();
  const listRef = useRef<HTMLDivElement>(null);
  const cards = useStili((s) => s.snapshot.cards);
  /** The worktrees of stili's cards read better by the card than by the branch. */
  const titles = useMemo(() => new Map(cards.flatMap((c) => (c.worktree ? [[samePath(c.worktree), cardName(c)] as const] : []))), [cards]);
  const titleOf = (c: Checkout) => titles.get(samePath(c.path));

  useEffect(() => {
    if (!open || !dialog) return;
    setItems(undefined);
    setQuery('');
    setCursor(0);
    setError(undefined);
    let live = true;
    void api.spaces.checkouts(dialog.spaceId).then((r) => {
      if (!live) return;
      if (r.ok) setItems(r.value);
      else setError(r.error);
    });
    return () => {
      live = false;
    };
  }, [open, dialog]);

  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return (items ?? []).filter((c) => !q || `${titles.get(samePath(c.path)) ?? ''} ${c.branch ?? ''} ${c.path}`.toLowerCase().includes(q));
  }, [items, query, titles]);
  useEffect(() => setCursor(0), [query]);
  useEffect(() => {
    listRef.current?.querySelector('[data-cursor="true"]')?.scrollIntoView({ block: 'nearest' });
  }, [cursor]);

  const close = () => useSpaces.getState().setDialog(null);
  const choose = async (c: Checkout | undefined) => {
    if (!c || !dialog) return;
    const err = await openCheckout(dialog.spaceId, c.path, titleOf(c));
    if (err) setError(err);
    else close();
  };

  return (
    <Dialog open={open} onOpenChange={(o) => !o && close()}>
      {open && (
        <DialogContent title={t('spaces.openWorktreeTitle', { name: label?.name ?? '' })} closeLabel={t('spaces.cancel')} className="flex h-[min(520px,80vh)] w-[min(620px,92vw)] flex-col">
          <div className="-mt-3 mb-3 text-right text-[12px] text-fg-muted">{t('spaces.checkouts', { n: items?.length ?? 0 })}</div>
          <input
            autoFocus
            data-testid="worktree-filter"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t('spaces.filterWorktrees')}
            aria-label={t('spaces.filterWorktrees')}
            className="mb-3 w-full rounded-md border border-border bg-bg px-3 py-2 text-sm text-fg outline-none focus:border-accent"
            onKeyDown={(e) => {
              if (e.key === 'ArrowDown') {
                e.preventDefault();
                setCursor((c) => Math.min(c + 1, Math.max(0, shown.length - 1)));
              } else if (e.key === 'ArrowUp') {
                e.preventDefault();
                setCursor((c) => Math.max(c - 1, 0));
              } else if (e.key === 'Enter') {
                e.preventDefault();
                void choose(shown[cursor]);
              }
            }}
          />
          {error && <p className="mb-2 text-[12px] text-danger" data-testid="worktree-error">{error}</p>}
          <div ref={listRef} className="min-h-0 flex-1 overflow-y-auto" role="listbox">
            {shown.map((c, i) => (
              <div
                key={c.path}
                role="option"
                aria-selected={i === cursor}
                data-cursor={i === cursor}
                data-testid="worktree-item"
                onMouseMove={() => setCursor(i)}
                onClick={() => void choose(c)}
                className={cn('cursor-pointer rounded-md px-3 py-2', i === cursor && 'bg-hover')}
              >
                <div className="flex items-center gap-2">
                  <span className="min-w-0 flex-1 truncate text-sm font-medium">{titleOf(c) ?? c.branch ?? t('spaces.detached')}</span>
                  {c.isMain && <span className="shrink-0 text-[12px] text-fg-muted">{t('spaces.mainCheckout')}</span>}
                  <span className={cn('shrink-0 text-[12px]', c.open ? 'text-fg-muted' : 'text-fg')}>{c.open ? t('spaces.opened') : t('spaces.openWord')}</span>
                </div>
                <div className="truncate text-[12px] text-fg-muted">{tidyPath(c.path)}</div>
              </div>
            ))}
            {items && shown.length === 0 && <p className="px-3 py-2 text-[12px] text-fg-muted">{t('spaces.noCheckouts')}</p>}
          </div>
          <div className="mt-2 text-right text-[12px] text-fg-muted">{t('spaces.openWorktreeKeys')}</div>
        </DialogContent>
      )}
    </Dialog>
  );
}
