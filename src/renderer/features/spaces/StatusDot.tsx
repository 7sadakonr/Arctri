import { cn } from '@/lib/cn';
import type { FiveState } from './priority';

/** The five states of an agent: filled while something waits for the user, a ring otherwise. */
const ring = (five: FiveState | undefined): string => {
  switch (five) {
    case 'blocked': return 'bg-warn border-warn';
    case 'done': return 'bg-ok border-ok';
    case 'working': return 'border-accent animate-pulse';
    case 'idle': return 'border-ok';
    default: return 'border-fg-muted border-dashed';
  }
};

export const StatusDot = ({ five }: { five: FiveState | undefined }) => <span aria-hidden className={cn('h-2.5 w-2.5 shrink-0 rounded-full border-[1.5px]', ring(five))} />;
