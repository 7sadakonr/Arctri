import { describe, expect, it } from 'vitest';
import type { CommandBlock } from '@shared/types/block';
import { KEEP_BLOCKS, KEEP_OUTPUT_CHARS, packBlocks, unpackBlocks } from './persist';

const block = (i: number, extra: Partial<CommandBlock> = {}): CommandBlock =>
  ({ id: `b${i}`, sessionId: 'old', command: `echo ${i}`, env: { kind: 'local' }, shell: 'zsh', status: 'success', startedAt: i, usedAltScreen: false, collapsed: false,
    output: { lines: [{ runs: [{ text: String(i), style: 0 }] }], styles: [], truncated: false, charCount: 1 }, ...extra }) as CommandBlock;

describe('block history', () => {
  it('keeps the newest blocks and moves them to the terminal they come back in', () => {
    const json = packBlocks(Array.from({ length: KEEP_BLOCKS + 5 }, (_, i) => block(i)));
    const back = unpackBlocks(json, 'new', false);
    expect(back).toHaveLength(KEEP_BLOCKS);
    expect(back[0]!.id).toBe('b5');
    expect(back.every((b) => b.sessionId === 'new')).toBe(true);
  });

  it('drops the output of a huge block but keeps its command', () => {
    const [b] = unpackBlocks(packBlocks([block(1, { output: { lines: [], styles: [], truncated: false, charCount: KEEP_OUTPUT_CHARS + 1 } })]), 's', true);
    expect(b!.command).toBe('echo 1');
    expect(b!.output).toMatchObject({ truncated: true, charCount: 0 });
  });

  it('a command that was running has no one to finish it: unknown in the same process, interrupted in a new one', () => {
    const json = packBlocks([block(1, { status: 'running' })]);
    expect(unpackBlocks(json, 's', true)[0]!.status).toBe('unknown');
    expect(unpackBlocks(json, 's', false)[0]!.status).toBe('interrupted');
  });

  it('brings history back folded, even blocks that were left open', () => {
    expect(unpackBlocks(packBlocks([block(1, { collapsed: false })]), 's', true)[0]!.collapsed).toBe(true);
  });

  it('ignores text that is not block history', () => {
    expect(unpackBlocks('nope', 's', true)).toEqual([]);
    expect(unpackBlocks('{"a":1}', 's', true)).toEqual([]);
  });
});
