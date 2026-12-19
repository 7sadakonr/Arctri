import type { ShellKind } from '../types/env';

/**
 * Arctri shell integration protocol.
 *  - OSC 133;A|B|C|D[;exit];aid=<nonce>   FinalTerm-compatible prompt marks
 *  - OSC 6973;<nonce>;hello;<shell>;<version>;<blocks 0|1>
 *  - OSC 6973;<nonce>;cmd;<commandId>;<base64 utf8 command text>[;<base64 utf8 command with aliases expanded>]
 *    (the last field only where an alias leads to an agent CLI; it is used to recognise that and is kept nowhere)
 *  - OSC 6973;<nonce>;cwd;<base64 utf8 path>
 *  - OSC 6973;<nonce>;cwdp;<plain path>   (cmd.exe)
 * Anything without the session nonce is ignored (a `cat`-ed file must not forge events).
 */
export const OSC_MARK = 133;
export const OSC_ARCTRI = 6973;
/** OSC 7501;nonce=<nonce>;state=working|blocked|done|idle[;msg=<percent-encoded text>]: an agent reports its own status. */
export const OSC_AGENT_STATUS = 7501;

export type ShellEvent =
  | { t: 'hello'; shell: ShellKind; version: string; blocks: boolean }
  | { t: 'promptStart' }
  | { t: 'inputStart' }
  | { t: 'commandLine'; commandId: number; text: string; expanded?: string }
  | { t: 'executed' }
  | { t: 'finished'; exitCode?: number }
  | { t: 'cwd'; path: string };

export function decodeB64(b64: string): string {
  try {
    const bin = atob(b64);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    return new TextDecoder('utf-8').decode(bytes);
  } catch {
    return '';
  }
}

export function encodeB64(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let bin = '';
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin);
}

const SHELLS: ShellKind[] = ['pwsh', 'powershell', 'cmd', 'bash', 'zsh', 'other'];

export function parseOsc(id: number, payload: string, nonce: string): ShellEvent | null {
  if (!nonce) return null;
  if (id === OSC_MARK) {
    const parts = payload.split(';');
    const aid = parts.find((p) => p.startsWith('aid='));
    if (aid !== `aid=${nonce}`) return null;
    const rest = parts.filter((p) => !p.startsWith('aid='));
    switch (rest[0]) {
      case 'A':
        return { t: 'promptStart' };
      case 'B':
        return { t: 'inputStart' };
      case 'C':
        return { t: 'executed' };
      case 'D': {
        const code = rest[1] !== undefined && /^-?\d+$/.test(rest[1]) ? Number(rest[1]) : undefined;
        return code === undefined ? { t: 'finished' } : { t: 'finished', exitCode: code };
      }
      default:
        return null;
    }
  }
  if (id === OSC_ARCTRI) {
    const parts = payload.split(';');
    if (parts[0] !== nonce) return null;
    switch (parts[1]) {
      case 'hello': {
        const shell = SHELLS.includes(parts[2] as ShellKind) ? (parts[2] as ShellKind) : 'other';
        return { t: 'hello', shell, version: parts[3] ?? '', blocks: parts[4] === '1' };
      }
      case 'cmd': {
        const commandId = Number(parts[2]);
        if (!Number.isInteger(commandId)) return null;
        const expanded = decodeB64(parts[4] ?? '');
        return { t: 'commandLine', commandId, text: decodeB64(parts[3] ?? ''), ...(expanded ? { expanded } : {}) };
      }
      case 'cwd':
        return { t: 'cwd', path: decodeB64(parts[2] ?? '') };
      case 'cwdp': // plain path, used by cmd.exe PROMPT which cannot base64
        return { t: 'cwd', path: parts.slice(2).join(';') };
      default:
        return null;
    }
  }
  return null;
}

export type ReportedState = 'working' | 'blocked' | 'done' | 'idle';
export interface AgentReport {
  state: ReportedState;
  message?: string;
}

export const REPORTED_STATES: readonly ReportedState[] = ['working', 'blocked', 'done', 'idle'];
export const MAX_REPORT_MESSAGE = 200;

/** Cleans a free-text status line: single line, no control characters, bounded. */
export function cleanReportMessage(raw: string): string | undefined {
  // eslint-disable-next-line no-control-regex
  const t = raw.replace(/[\u0000-\u001f\u007f]+/g, ' ').replace(/\s+/g, ' ').trim();
  return t ? t.slice(0, MAX_REPORT_MESSAGE) : undefined;
}

/** Parses the payload of OSC 7501. Without the tab's nonce (a `cat`-ed file, a web page's output) it is ignored. */
export function parseAgentReport(payload: string, nonce: string): AgentReport | null {
  if (!nonce) return null;
  let sawNonce = false;
  let state: ReportedState | undefined;
  let message: string | undefined;
  for (const part of payload.split(';')) {
    const eq = part.indexOf('=');
    if (eq < 0) continue;
    const k = part.slice(0, eq);
    const v = part.slice(eq + 1);
    if (k === 'nonce') sawNonce = v === nonce;
    else if (k === 'state') state = REPORTED_STATES.find((x) => x === v);
    else if (k === 'msg') {
      try {
        message = cleanReportMessage(decodeURIComponent(v));
      } catch {
        message = undefined;
      }
    }
  }
  if (!sawNonce || !state) return null;
  return { state, ...(message ? { message } : {}) };
}

/** The status state an agent's own word maps to. */
export const REPORT_TO_STATE = { working: 'working', blocked: 'needs-approval', done: 'finished', idle: 'ready' } as const;
