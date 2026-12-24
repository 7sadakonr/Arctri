import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { parseTranscript, readTranscriptFile } from './transcript-view';

const line = (o: unknown) => JSON.stringify(o);
const lines = [
  line({ type: 'user', message: { role: 'user', content: '<teammate-message>You are the rich-ui teammate</teammate-message>' } }),
  line({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'thinking', thinking: 'hmm' }, { type: 'text', text: 'I will start with the form.' }, { type: 'tool_use', name: 'Read', input: { file_path: '/repo/app/page.tsx' } }] } }),
  line({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', content: [{ type: 'text', text: 'x'.repeat(900) }] }] } }),
  line({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'tool_use', name: 'Bash', input: { command: 'npm test', description: 'Run the tests' } }] } }),
  line({ type: 'queue-operation', content: 'ignored' }),
  '{ half a line'
].join('\n');

describe('parseTranscript', () => {
  it('keeps what was said, one line per tool call and the cut result, and leaves out thinking, other lines and a half-written one', () => {
    const e = parseTranscript(lines);
    expect(e.map((x) => x.kind)).toEqual(['text', 'text', 'tool', 'result', 'tool']);
    expect(e[1]).toEqual({ kind: 'text', role: 'assistant', text: 'I will start with the form.' });
    expect(e[2]).toEqual({ kind: 'tool', name: 'Read', summary: '/repo/app/page.tsx' });
    expect(e[3]).toMatchObject({ kind: 'result' });
    expect((e[3] as { text: string }).text.length).toBeLessThanOrEqual(501);
    expect(e[4]).toEqual({ kind: 'tool', name: 'Bash', summary: 'Run the tests' });
  });
  it('keeps only the last entries', () => {
    expect(parseTranscript(lines, 2).map((x) => x.kind)).toEqual(['result', 'tool']);
  });
});

describe('readTranscriptFile', () => {
  it('reads the file, says "unchanged" for the mtime it already gave, and gives null for a missing file', async () => {
    const f = join(mkdtempSync(join(tmpdir(), 'arctri-tr-')), 'agent-a1.jsonl');
    writeFileSync(f, lines);
    const first = await readTranscriptFile(f);
    expect(first).toMatchObject({ changed: true });
    expect(first!.entries).toHaveLength(5);
    expect(await readTranscriptFile(f, first!.mtime)).toEqual({ mtime: first!.mtime, changed: false, entries: [] });
    expect(await readTranscriptFile(join(tmpdir(), 'arctri-none.jsonl'))).toBeNull();
  });
});
