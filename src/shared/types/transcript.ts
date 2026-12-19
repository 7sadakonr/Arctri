/** One line of what a subagent or teammate did, as the transcript tab shows it. */
export type TranscriptEntry =
  | { kind: 'text'; role: 'user' | 'assistant'; text: string }
  | { kind: 'tool'; name: string; summary: string }
  | { kind: 'result'; text: string };

export interface TranscriptView {
  /** Modification time of the file; the page sends it back as `since` and gets `changed: false` (and no entries) while it stands. */
  mtime: number;
  changed: boolean;
  entries: TranscriptEntry[];
}
