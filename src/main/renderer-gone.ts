/**
 * Whether to reload the page after its renderer process went away. Every reason but a clean exit counts, including
 * 'killed' (e.g. from Activity Monitor). `recent` holds the times of earlier losses and is updated in place: a page lost
 * more than 3 times within 60s is left alone instead of reloading in a loop.
 */
export function shouldReload(reason: string, recent: number[], now: number): boolean {
  if (reason === 'clean-exit') return false;
  recent.push(now);
  while (recent.length && now - recent[0]! > 60_000) recent.shift();
  return recent.length <= 3;
}
