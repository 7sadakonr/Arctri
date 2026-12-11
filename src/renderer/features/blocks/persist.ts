import type { BlockSnapshot, CommandBlock } from '@shared/types/block';

/** How much of a terminal's command history is kept for the next start. */
export const KEEP_BLOCKS = 100;
/** A block whose output is bigger than this keeps its header only (the output is marked as cut). */
export const KEEP_OUTPUT_CHARS = 200_000;

const cut = (o: BlockSnapshot | undefined): BlockSnapshot | undefined =>
  o && o.charCount > KEEP_OUTPUT_CHARS ? { lines: [], styles: [], truncated: true, charCount: 0 } : o;

/** The newest blocks of one terminal, as text to store. */
export function packBlocks(list: CommandBlock[]): string {
  return JSON.stringify(list.slice(-KEEP_BLOCKS).map((b) => ({ ...b, output: cut(b.output) })));
}

/**
 * Stored blocks, given to the terminal `sessionId`. A command that was still running when they were stored cannot be followed to its end
 * any more: in a new terminal (the old process is gone) it did not finish and is shown as interrupted; in the same one its outcome is unknown.
 */
export function unpackBlocks(json: string, sessionId: string, sameProcess: boolean): CommandBlock[] {
  try {
    const raw = JSON.parse(json) as unknown;
    if (!Array.isArray(raw)) return [];
    return raw
      .filter((b): b is CommandBlock => !!b && typeof b === 'object' && typeof (b as CommandBlock).id === 'string' && typeof (b as CommandBlock).command === 'string')
      .map((b) => ({ ...b, sessionId, collapsed: true, ...(b.status === 'running' ? { status: sameProcess ? ('unknown' as const) : ('interrupted' as const) } : {}) }));
  } catch {
    return [];
  }
}
