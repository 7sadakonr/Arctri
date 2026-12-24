import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { DataPump } from './data-pump';

describe('DataPump', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it('batches small chunks into one message per interval, in order', () => {
    const sent: string[] = [];
    const p = new DataPump((c) => sent.push(c), () => {}, () => {});
    p.push('a');
    p.push('b');
    p.push('c');
    expect(sent).toEqual([]);
    vi.advanceTimersByTime(10);
    expect(sent).toEqual(['abc']);
  });

  it('flushes at once when a batch is large', () => {
    const sent: string[] = [];
    const p = new DataPump((c) => sent.push(c), () => {}, () => {}, { intervalMs: 8, maxBatch: 10, high: 1e9, low: 1 });
    p.push('x'.repeat(10));
    expect(sent).toHaveLength(1);
  });

  it('pauses the PTY above the high-water mark and resumes below the low-water mark', () => {
    const events: string[] = [];
    const p = new DataPump((c) => events.push(`send${c.length}`), () => events.push('pause'), () => events.push('resume'), {
      intervalMs: 1, maxBatch: 100, high: 250, low: 100
    });
    for (let i = 0; i < 3; i++) p.push('y'.repeat(100));
    expect(events).toEqual(['send100', 'send100', 'send100', 'pause']);
    p.ack(100);
    p.ack(100);
    expect(events).not.toContain('resume'); // 100 still outstanding is not below the low mark
    p.ack(50);
    expect(events.at(-1)).toBe('resume');
    p.ack(1000); // over-acknowledging never goes negative
    p.push('z'.repeat(100));
    expect(events.filter((e) => e === 'pause')).toHaveLength(1);
  });

  it('reset forgets unacknowledged output and resumes a paused PTY, keeping what is not flushed yet', () => {
    const events: string[] = [];
    const p = new DataPump((c) => events.push(`send${c.length}`), () => events.push('pause'), () => events.push('resume'), {
      intervalMs: 8, maxBatch: 100, high: 150, low: 50
    });
    p.push('a'.repeat(100));
    p.push('b'.repeat(100));
    p.push('c'.repeat(10)); // still buffered
    events.length = 0;
    p.reset(); // the page that would have acknowledged is gone
    expect(events).toEqual(['resume']);
    vi.advanceTimersByTime(8);
    expect(events).toEqual(['resume', 'send10']);
    p.ack(200); // a late ack from the old page never goes negative
    p.push('d'.repeat(100));
    p.push('e'.repeat(100));
    expect(events.slice(2)).toEqual(['send100', 'send100', 'pause']);
  });

  it('reset does not resume a PTY that was never paused', () => {
    const resume = vi.fn();
    const p = new DataPump(() => {}, () => {}, resume);
    p.reset();
    expect(resume).not.toHaveBeenCalled();
  });
});
