/** Terminal text without its escape sequences (colours, cursor moves, titles), the way a person would read it. */
export function stripAnsi(input: string): string {
  return input
    // OSC: ESC ] ... BEL or ESC \
    .replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, '')
    // CSI: ESC [ params intermediates final
    .replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, '')
    // two-character and charset escapes
    .replace(/\x1b[()][A-Za-z0-9]/g, '')
    .replace(/\x1b[@-Z\\-_=>78]/g, '')
    .replace(/\r\n/g, '\n')
    .replace(/\r/g, '')
    // the remaining control characters, except tab and newline
    .replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/g, '');
}

/** The last `lines` lines of `text`, with the empty lines at the end dropped and long lines kept whole. */
export function tailLines(text: string, lines: number): string {
  const all = text.split('\n').map((l) => l.replace(/\s+$/, ''));
  while (all.length && all[all.length - 1] === '') all.pop();
  return all.slice(-Math.max(1, lines)).join('\n');
}

/** What one agent tab has printed most recently, kept in memory and cut to a size that is cheap to hold. */
export const RECENT_OUTPUT_BYTES = 64 * 1024;
export function appendRecent(recent: string, chunk: string): string {
  const next = recent + chunk;
  return next.length > RECENT_OUTPUT_BYTES ? next.slice(next.length - RECENT_OUTPUT_BYTES) : next;
}
