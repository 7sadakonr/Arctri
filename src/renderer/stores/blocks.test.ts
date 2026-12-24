import { beforeEach, describe, expect, it } from 'vitest';
import type { CommandBlock } from '@shared/types/block';
import { useBlocks } from './blocks';

const block = (sessionId: string, id: string): CommandBlock =>
  ({ id, sessionId, command: id, env: { kind: 'local' }, shell: 'zsh', status: 'success', startedAt: 0, usedAltScreen: false, collapsed: true }) as unknown as CommandBlock;
const open = (sessionId: string) => (useBlocks.getState().blocks[sessionId] ?? []).filter((b) => !b.collapsed).map((b) => b.id);

describe('blocks: one open at a time', () => {
  beforeEach(() => {
    useBlocks.setState({ blocks: {}, selected: {} });
    for (const [s, id] of [['s1', 'a'], ['s1', 'b'], ['s1', 'c'], ['s2', 'x']] as const) useBlocks.getState().add(block(s, id));
  });

  it('opening one folds the one that was open, in its own session only', () => {
    const t = useBlocks.getState().toggleCollapsed;
    t('s1', 'a');
    t('s2', 'x');
    expect(open('s1')).toEqual(['a']);
    t('s1', 'b');
    expect(open('s1')).toEqual(['b']);
    expect(open('s2')).toEqual(['x']);
  });

  it('closing the open one leaves none open', () => {
    const t = useBlocks.getState().toggleCollapsed;
    t('s1', 'c');
    t('s1', 'c');
    expect(open('s1')).toEqual([]);
  });

  it('a block that finishes keeps its fold state', () => {
    useBlocks.getState().toggleCollapsed('s1', 'a');
    useBlocks.getState().replace({ ...block('s1', 'a'), status: 'failed' } as unknown as CommandBlock);
    expect(open('s1')).toEqual(['a']);
  });
});
