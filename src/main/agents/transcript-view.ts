import { open, stat } from 'node:fs/promises';
import type { TranscriptEntry, TranscriptView } from '@shared/types/transcript';

const MAX_TAIL_BYTES = 2 * 1024 * 1024;
const MAX_RESULT = 500;
const MAX_TEXT = 6000;

const cut = (s: string, n: number): string => (s.length > n ? `${s.slice(0, n)}…` : s);

/** The one line that says what a tool call is about: its description, file, command, pattern or the first plain value. */
function summaryOf(input: unknown): string {
  if (!input || typeof input !== 'object') return '';
  const o = input as Record<string, unknown>;
  for (const k of ['description', 'file_path', 'path', 'command', 'pattern', 'query', 'url', 'prompt']) {
    if (typeof o[k] === 'string' && o[k]) return cut((o[k] as string).replace(/\s+/g, ' ').trim(), 140);
  }
  const first = Object.values(o).find((v) => typeof v === 'string' && v);
  return typeof first === 'string' ? cut(first.replace(/\s+/g, ' ').trim(), 140) : '';
}

function resultText(content: unknown): string {
  if (typeof content === 'string') return content;
  if (Array.isArray(content)) return content.map((c) => (c && typeof c === 'object' && typeof (c as { text?: unknown }).text === 'string' ? (c as { text: string }).text : '')).join('\n');
  return '';
}

/**
 * Turns the JSONL transcript Claude Code keeps for a subagent or teammate into the lines a person reads: what was said, the tools it
 * called (one line each) and what they returned (cut short). Thinking blocks and unknown lines are left out; a half-written last line
 * is ignored. Only the last `max` entries are kept.
 */
export function parseTranscript(text: string, max = 300): TranscriptEntry[] {
  const out: TranscriptEntry[] = [];
  for (const line of text.split('\n')) {
    if (!line.trim()) continue;
    let e: { type?: string; message?: { role?: string; content?: unknown } };
    try {
      e = JSON.parse(line) as typeof e;
    } catch {
      continue;
    }
    if (e.type !== 'user' && e.type !== 'assistant') continue;
    const role = e.type;
    const content = e.message?.content;
    if (typeof content === 'string') {
      if (content.trim()) out.push({ kind: 'text', role, text: cut(content.trim(), MAX_TEXT) });
      continue;
    }
    if (!Array.isArray(content)) continue;
    for (const b of content as Array<Record<string, unknown>>) {
      if (b['type'] === 'text' && typeof b['text'] === 'string' && b['text'].trim()) out.push({ kind: 'text', role, text: cut(b['text'].trim(), MAX_TEXT) });
      else if (b['type'] === 'tool_use' && typeof b['name'] === 'string') out.push({ kind: 'tool', name: b['name'], summary: summaryOf(b['input']) });
      else if (b['type'] === 'tool_result') {
        const t = resultText(b['content']).trim();
        if (t) out.push({ kind: 'result', text: cut(t, MAX_RESULT) });
      }
    }
  }
  return out.slice(-max);
}

/** Reads the end of a transcript file (at most 2 MB) and parses it; `since` is the mtime the caller already has. */
export async function readTranscriptFile(file: string, since?: number, max = 300): Promise<TranscriptView | null> {
  try {
    const st = await stat(file);
    if (since !== undefined && st.mtimeMs === since) return { mtime: st.mtimeMs, changed: false, entries: [] };
    const start = Math.max(0, st.size - MAX_TAIL_BYTES);
    const fh = await open(file, 'r');
    try {
      const buf = Buffer.alloc(st.size - start);
      await fh.read(buf, 0, buf.length, start);
      let text = buf.toString('utf8');
      if (start > 0) text = text.slice(text.indexOf('\n') + 1); // the cut can fall in the middle of a line
      return { mtime: st.mtimeMs, changed: true, entries: parseTranscript(text, max) };
    } finally {
      await fh.close();
    }
  } catch {
    return null;
  }
}
