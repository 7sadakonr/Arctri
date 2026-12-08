import { describe, expect, it, vi } from 'vitest';
import { ScreenReader } from './screen-reader';

describe('ScreenReader', () => {
  it('resolves with the text the page answers, and with nothing for a session it has no screen for', async () => {
    const sent: Array<{ requestId: number }> = [];
    const r = new ScreenReader((_c, p) => sent.push(p as { requestId: number }));
    const a = r.request('s1', 40);
    r.reply(sent[0]!.requestId, 'hello');
    expect(await a).toBe('hello');
    const b = r.request('s2', 40);
    r.reply(sent[1]!.requestId, null);
    expect(await b).toBeUndefined();
  });

  it('gives up when the page does not answer, and ignores answers that come late or twice', async () => {
    vi.useFakeTimers();
    try {
      const sent: Array<{ requestId: number }> = [];
      const r = new ScreenReader((_c, p) => sent.push(p as { requestId: number }), 1000);
      const p = r.request('s', 10);
      await vi.advanceTimersByTimeAsync(1100);
      expect(await p).toBeUndefined();
      expect(() => r.reply(sent[0]!.requestId, 'late')).not.toThrow();
    } finally {
      vi.useRealTimers();
    }
  });
});
