import { describe, expect, it } from 'vitest';
import { OscTokenizer } from './tokenizer';
import { encodeB64, parseOsc } from './protocol';

const N = 'abc123';
const osc = (body: string, term = '\x07') => `\x1b]${body}${term}`;

describe('OscTokenizer', () => {
  it('extracts BEL and ST terminated sequences', () => {
    const t = new OscTokenizer();
    const out = t.push(`hi${osc('133;A;aid=x')}text${osc('0;title', '\x1b\\')}`);
    expect(out).toEqual([
      { id: 133, payload: 'A;aid=x' },
      { id: 0, payload: 'title' }
    ]);
  });

  it('handles every possible chunk split of a sequence', () => {
    const data = `a${osc('6973;n;cwd;' + encodeB64('C:\\งาน'))}b${osc('133;D;3;aid=n', '\x1b\\')}c`;
    const whole = new OscTokenizer().push(data);
    expect(whole).toHaveLength(2);
    for (let i = 1; i < data.length; i++) {
      const t = new OscTokenizer();
      expect([...t.push(data.slice(0, i)), ...t.push(data.slice(i))]).toEqual(whole);
    }
  });

  it('ignores non-OSC escapes and drops oversized payloads', () => {
    const t = new OscTokenizer();
    expect(t.push('\x1b[31mred\x1b[0m')).toEqual([]);
    expect(t.push('\x1b]6973;' + 'x'.repeat(70000) + '\x07')).toEqual([]);
    expect(t.push(osc('133;A;aid=x'))).toHaveLength(1);
  });

  it('recovers when an OSC is aborted by a new ESC', () => {
    const t = new OscTokenizer();
    expect(t.push('\x1b]133;A\x1b[0m' + osc('133;B;aid=x'))).toEqual([{ id: 133, payload: 'B;aid=x' }]);
  });
});

describe('OscTokenizer chunking equivalence', () => {
  const MAX = 64 * 1024;
  const tail = osc('133;B');
  const fill = (n: number) => '1;' + 'x'.repeat(n - 2);
  const b = { id: 133, payload: 'B' };

  const feed = (chunks: Iterable<string>) => {
    const t = new OscTokenizer();
    const out = [];
    for (const chunk of chunks) out.push(...t.push(chunk));
    return out;
  };

  const cases: [string, string, { id: number; payload: string }[]][] = [
    ['plain text only', 'just some text\r\n', []],
    ['nested ESC before an OSC', `a\x1b\x1b\x1b]133;B\x07`, [b]],
    ['non-OSC escape', `\x1b[31mred\x1b]133;B\x07`, [b]],
    ['oscEsc abort into a CSI', `\x1b]133;A\x1b[0m\x07${tail}`, [b]],
    // The "]" that aborts restarts an OSC with an empty buffer.
    ['oscEsc abort into a new OSC', `\x1b]133;A\x1b]133;B\x07`, [b]],
    ['oscEsc abort by a second ESC', `\x1b]133;A\x1b\x1b]9;no\x07${tail}`, [b]],
    ['BEL right after oscEsc', `\x1b]133;A\x1b\x07${tail}`, [b]],
    ['ST terminator then stray BEL', `\x1b]0;t\x1b\\x\x07${tail}`, [{ id: 0, payload: 't' }, b]],
    ['empty and non-numeric ids', `${osc('')}${osc('x;1')}${osc('7')}`, [{ id: 7, payload: '' }]],
    ['unterminated', '\x1b]133;A', []],
    ['payload of exactly MAX', osc(fill(MAX)), [{ id: 1, payload: 'x'.repeat(MAX - 2) }]],
    ['payload of MAX + 1', osc(fill(MAX + 1)) + tail, [b]],
    // The char that overflows is consumed; what follows it is read as ground.
    ['OSC starting right after the overflow', `\x1b]${fill(MAX + 1)}${tail}`, [b]],
    ['ESC on a full buffer does not overflow', `\x1b]${fill(MAX)}\x1b]133;B\x07`, [b]],
    ['long remainder after the overflow', `\x1b]${fill(MAX + 500)}${tail}`, [b]]
  ];

  it.each(cases)('%s: whole, per character and split agree', (_name, data, expected) => {
    expect(feed([data])).toEqual(expected);
    expect(feed(data)).toEqual(expected);
    // Splitting at every index is too slow for the 64KB cases; probe the edges.
    const splits =
      data.length < 200
        ? Array.from({ length: data.length }, (_, i) => i)
        : [1, 2, 3, MAX - 1, MAX, MAX + 1, MAX + 2, MAX + 3, data.length - 2, data.length - 1];
    for (const i of splits) {
      expect(feed([data.slice(0, i), data.slice(i)])).toEqual(expected);
    }
  });
});

describe('parseOsc', () => {
  it('requires the nonce', () => {
    expect(parseOsc(133, 'A', N)).toBeNull();
    expect(parseOsc(133, 'A;aid=wrong', N)).toBeNull();
    expect(parseOsc(133, 'A;aid=' + N, N)).toEqual({ t: 'promptStart' });
    expect(parseOsc(6973, 'wrong;cwd;QQ==', N)).toBeNull();
    expect(parseOsc(133, 'A;aid=x', '')).toBeNull();
  });

  it('parses D with and without exit code', () => {
    expect(parseOsc(133, `D;130;aid=${N}`, N)).toEqual({ t: 'finished', exitCode: 130 });
    expect(parseOsc(133, `D;aid=${N}`, N)).toEqual({ t: 'finished' });
  });

  it('reads what an alias expanded to, when the shell sends it', () => {
    const body = `${N};cmd;3;${encodeB64('claude-work')}`;
    expect(parseOsc(6973, `${body};${encodeB64('FOO=1 claude')}`, N)).toStrictEqual({ t: 'commandLine', commandId: 3, text: 'claude-work', expanded: 'FOO=1 claude' });
    expect(parseOsc(6973, body, N)).toStrictEqual({ t: 'commandLine', commandId: 3, text: 'claude-work' });
  });

  it('decodes Thai command text and path', () => {
    const text = 'echo "สวัสดี น้ำ ผู้ใหญ่"';
    expect(parseOsc(6973, `${N};cmd;7;${encodeB64(text)}`, N)).toEqual({
      t: 'commandLine',
      commandId: 7,
      text
    });
    expect(parseOsc(6973, `${N};cwd;${encodeB64('/home/ผู้ใช้')}`, N)).toEqual({
      t: 'cwd',
      path: '/home/ผู้ใช้'
    });
  });

  it('parses hello', () => {
    expect(parseOsc(6973, `${N};hello;bash;5.2.21;1`, N)).toEqual({
      t: 'hello',
      shell: 'bash',
      version: '5.2.21',
      blocks: true
    });
  });
});
