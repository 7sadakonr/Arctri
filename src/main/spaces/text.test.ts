import { describe, expect, it } from 'vitest';
import { appendRecent, RECENT_OUTPUT_BYTES, stripAnsi, tailLines } from './text';

describe('terminal text helpers', () => {
  it('removes colours, cursor moves, titles and charset escapes', () => {
    expect(stripAnsi('\x1b[31mred\x1b[0m \x1b[2K\x1b[1;5Hmoved \x1b]0;title\x07done \x1b(Bx')).toBe('red moved done x');
    expect(stripAnsi('a\r\nb\rc')).toBe('a\nbc');
    expect(stripAnsi('tab\there\x07')).toBe('tab\there');
  });
  it('keeps the last lines and drops the empty ones at the end', () => {
    expect(tailLines('1\n2\n3\n4\n\n  \n', 2)).toBe('3\n4');
    expect(tailLines('only', 5)).toBe('only');
    expect(tailLines('', 3)).toBe('');
  });
  it('keeps only the end of what an agent printed', () => {
    const big = appendRecent('', 'x'.repeat(RECENT_OUTPUT_BYTES + 100));
    expect(big).toHaveLength(RECENT_OUTPUT_BYTES);
    expect(appendRecent('abc', 'def')).toBe('abcdef');
  });
});
