import type { ShellPhase } from '@shared/types/session';

/**
 * Where the shell is, as the window should believe it. The window learns it from the shell's own marks in the output, but a terminal
 * it only just took over (the app was closed and opened again) has said nothing yet: the main process, which has followed the
 * terminal all along, knows. Marks seen later take over.
 */
export function visiblePhase(seen: ShellPhase | undefined, fromMain: ShellPhase): ShellPhase {
  return seen && seen !== 'unknown' ? seen : fromMain;
}

/** A shell waiting at its prompt shows it again after a redraw (Ctrl-L), which also gives the window the marks it has not seen. */
export const needsPromptRedraw = (phase: ShellPhase): boolean => phase === 'prompt' || phase === 'editing';
