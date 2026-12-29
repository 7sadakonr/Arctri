import { describe, expect, it } from 'vitest';
import { shouldReload } from './renderer-gone';

describe('shouldReload', () => {
  it('does not reload or count a clean exit', () => {
    const recent: number[] = [];
    expect(shouldReload('clean-exit', recent, 0)).toBe(false);
    expect(recent).toEqual([]);
  });

  it.each(['killed', 'crashed'])('reloads when the renderer is %s', (reason) => {
    const recent: number[] = [];
    expect(shouldReload(reason, recent, 1000)).toBe(true);
    expect(recent).toEqual([1000]);
  });

  it('does not reload a fourth time within 60s', () => {
    const recent: number[] = [];
    for (const now of [0, 1000, 2000]) expect(shouldReload('crashed', recent, now)).toBe(true);
    expect(shouldReload('killed', recent, 60_000)).toBe(false);
  });

  it('reloads again once earlier entries are older than 60s', () => {
    const recent: number[] = [];
    for (const now of [0, 1000, 2000, 3000]) shouldReload('crashed', recent, now);
    expect(shouldReload('crashed', recent, 62_001)).toBe(true);
    expect(recent).toEqual([3000, 62_001]);
  });
});
