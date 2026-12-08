import { useEffect, useState } from 'react';
import { randomName } from '@shared/space-names';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent } from '@/components/ui/dialog';
import { useT } from '@/lib/i18n';
import { spaceLabel, useSpaceNames, useSpaces } from '@/stores/spaces';
import { createWorktree } from './actions';

/** Asks for the branch name of a new worktree. A random name is filled in: Enter takes it. A branch that exists is checked out as it is. */
export function NewWorktreeDialog() {
  const t = useT();
  const dialog = useSpaces((s) => s.dialog);
  const open = dialog?.kind === 'newWorktree';
  const space = useSpaces((st) => st.spaces.find((x) => x.id === dialog?.spaceId));
  const where = useSpaces((st) => (space ? st.where[space.id] : undefined));
  const names = useSpaceNames();
  const label = space ? { name: names.get(space.id) ?? spaceLabel(space, where).name } : undefined;
  const [branch, setBranch] = useState('');
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (open) {
      setBranch(randomName());
      setError(undefined);
      setBusy(false);
    }
  }, [open]);
  const close = () => useSpaces.getState().setDialog(null);
  const submit = async () => {
    const name = branch.trim();
    if (!name || !dialog || busy) return;
    setBusy(true);
    const err = await createWorktree(dialog.spaceId, name);
    setBusy(false);
    if (err) setError(err);
    else close();
  };
  return (
    <Dialog open={open} onOpenChange={(o) => !o && close()}>
      {open && (
        <DialogContent title={t('spaces.newWorktreeTitle', { name: label?.name ?? '' })} closeLabel={t('spaces.cancel')} className="w-[min(440px,92vw)]">
          <form
            className="flex flex-col gap-3"
            onSubmit={(e) => {
              e.preventDefault();
              void submit();
            }}
          >
            <input
              autoFocus
              data-testid="worktree-branch"
              value={branch}
              onChange={(e) => {
                setBranch(e.target.value);
                setError(undefined);
              }}
              onFocus={(e) => e.currentTarget.select()}
              aria-label={t('spaces.branchName')}
              placeholder={t('spaces.branchName')}
              className="w-full rounded-md border border-border bg-bg px-3 py-2 text-sm text-fg outline-none focus:border-accent"
            />
            <p className="text-[12px] text-fg-muted">{t('spaces.branchHint')}</p>
            {error && <p className="text-[12px] text-danger" data-testid="worktree-error">{error}</p>}
            <div className="flex justify-end gap-2">
              <Button type="button" variant="ghost" onClick={close}>{t('spaces.cancel')}</Button>
              <Button type="submit" variant="default" disabled={!branch.trim() || busy}>{t('spaces.create')}</Button>
            </div>
          </form>
        </DialogContent>
      )}
    </Dialog>
  );
}
