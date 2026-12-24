import { describe, expect, it } from 'vitest';
import { OSC_AGENT_STATUS, parseAgentReport, REPORT_TO_STATE } from './protocol';
import { OscTokenizer } from './tokenizer';

describe('OSC 7501 agent report', () => {
  it('accepts every state with the tab nonce', () => {
    for (const state of ['working', 'blocked', 'done', 'idle'] as const) {
      expect(parseAgentReport(`nonce=n1;state=${state}`, 'n1')).toEqual({ state });
    }
  });

  it('maps the reported words onto the status states', () => {
    expect(REPORT_TO_STATE).toEqual({ working: 'working', blocked: 'needs-approval', done: 'finished', idle: 'ready' });
  });

  it('ignores a report without or with a wrong nonce (output of a cat-ed file must not forge it)', () => {
    expect(parseAgentReport('state=blocked', 'n1')).toBeNull();
    expect(parseAgentReport('nonce=evil;state=blocked', 'n1')).toBeNull();
    expect(parseAgentReport('nonce=;state=blocked', '')).toBeNull();
  });

  it('ignores an unknown state', () => {
    expect(parseAgentReport('nonce=n1;state=thinking', 'n1')).toBeNull();
    expect(parseAgentReport('nonce=n1', 'n1')).toBeNull();
  });

  it('decodes a percent-encoded message and strips control characters, with a bound', () => {
    expect(parseAgentReport('nonce=n1;state=working;msg=running%20tests', 'n1')).toEqual({ state: 'working', message: 'running tests' });
    expect(parseAgentReport('nonce=n1;state=working;msg=a%1b%0Ab', 'n1')?.message).toBe('a b');
    expect(parseAgentReport(`nonce=n1;state=working;msg=${'x'.repeat(500)}`, 'n1')?.message).toHaveLength(200);
    expect(parseAgentReport('nonce=n1;state=done;msg=%E0%A4%A', 'n1')).toEqual({ state: 'done' });
  });

  it('arrives through the tokenizer with BEL or ST, even split across chunks', () => {
    const t = new OscTokenizer();
    expect(t.push('out\x1b]7501;nonce=n1;sta')).toEqual([]);
    const toks = [...t.push('te=blocked\x07'), ...t.push('\x1b]7501;nonce=n1;state=done\x1b\\')];
    expect(toks.map((k) => k.id)).toEqual([OSC_AGENT_STATUS, OSC_AGENT_STATUS]);
    expect(toks.map((k) => parseAgentReport(k.payload, 'n1')?.state)).toEqual(['blocked', 'done']);
  });
});
