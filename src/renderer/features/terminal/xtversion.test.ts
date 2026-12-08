import { Terminal } from '@xterm/headless';
import { describe, expect, it } from 'vitest';
import { registerXtversion, XTVERSION_REPLY } from './xtversion';

function host() {
  const replies: string[] = [];
  const term = new Terminal({ allowProposedApi: true });
  registerXtversion(term.parser, (d) => replies.push(d));
  const write = (s: string) => new Promise<void>((r) => term.write(s, r));
  return { replies, write };
}

describe('XTVERSION reply', () => {
  it('has the form Claude Code recognises', () => {
    expect(XTVERSION_REPLY).toMatch(/^\x1bP>\|xterm\.js\(\d+\.\d+\.\d+\)\x1b\\$/);
  });

  it('answers CSI > q and CSI > 0 q', async () => {
    const { replies, write } = host();
    await write('\x1b[>q');
    await write('\x1b[>0q');
    expect(replies).toEqual([XTVERSION_REPLY, XTVERSION_REPLY]);
  });

  it('leaves other sequences alone', async () => {
    const { replies, write } = host();
    await write('\x1b[>1q');
    await write('\x1b[q');
    await write('\x1b[>c');
    expect(replies).toEqual([]);
  });
});
