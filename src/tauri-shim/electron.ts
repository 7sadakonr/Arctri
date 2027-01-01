/**
 * The part of the `electron` module that `src/preload/index.ts` uses, over Tauri. The Tauri build aliases `electron` to
 * this file, so the preload and the React code stay as they are and the channel names stay the contract.
 */
import { installWindowBehaviour } from './window-behaviour';
import { call, connect, type Frame } from './transport';

type Listener = (event: IpcRendererEvent, ...args: never[]) => void;

/** Stands in for the MessagePort that carried one session's output. */
class SessionPort {
  onmessage: ((e: { data: string }) => void) | null = null;
  constructor(private readonly drop: () => void) {}
  close(): void {
    this.drop();
  }
}

export interface IpcRendererEvent {
  ports: SessionPort[];
}

const listeners = new Map<string, Set<Listener>>();
const ports = new Map<string, SessionPort>();
/** Output that arrives after a session closed is dropped instead of piling up behind a new port. */
const closed = new Set<string>();
// a byte order mark is terminal output like any other, and the acknowledgement counts it
const decoder = new TextDecoder('utf-8', { ignoreBOM: true });

function dispatch(channel: string, payload: unknown, sessionPorts: SessionPort[] = []): void {
  const event: IpcRendererEvent = { ports: sessionPorts };
  for (const listener of [...(listeners.get(channel) ?? [])]) {
    try {
      (listener as (e: IpcRendererEvent, v: unknown) => void)(event, payload);
    } catch (e) {
      console.error(e);
    }
  }
}

function portOf(id: string): SessionPort {
  let port = ports.get(id);
  if (port) return port;
  port = new SessionPort(() => ports.delete(id));
  ports.set(id, port);
  dispatch('session:port', { id }, [port]);
  return port;
}

/**
 * Electron answers `session:create` before it says anything else about the new session. Here the core reports it from
 * other threads while the answer is still on its way, and the answer, which is older, would then overwrite the news.
 * So changes of sessions the page has not met wait until the answer is in.
 */
const met = new Set<string>();
let creating = 0;
let early: { id: string }[] = [];

function releaseEarly(): void {
  const ready = early.filter((info) => creating === 0 || met.has(info.id));
  early = early.filter((info) => !ready.includes(info));
  for (const info of ready) {
    met.add(info.id);
    dispatch('session:changed', info);
  }
}

async function created(payload: unknown): Promise<unknown> {
  creating++;
  try {
    const info = (await call('session:create', payload)) as { id: string };
    met.add(info.id);
    return info;
  } finally {
    creating--;
    // after the caller has taken the answer
    setTimeout(releaseEarly, 0);
  }
}

/** A data frame is `[length of the session id][session id][UTF-8 output]`; everything else is an event. */
function receive(frame: Frame): void {
  if (frame instanceof ArrayBuffer) {
    const bytes = new Uint8Array(frame);
    const end = 1 + bytes[0]!;
    const id = decoder.decode(bytes.subarray(1, end));
    if (!closed.has(id)) portOf(id).onmessage?.({ data: decoder.decode(bytes.subarray(end)) });
    return;
  }
  if (frame.c === 'session:closed') {
    closed.add(frame.p as string);
    early = early.filter((info) => info.id !== frame.p);
  }
  if (frame.c === 'session:changed') {
    const info = frame.p as { id: string };
    if (creating > 0 && !met.has(info.id)) {
      early.push(info);
      return;
    }
    met.add(info.id);
  }
  dispatch(frame.c, frame.p);
}

/** Channels whose answer carries bytes, sent as `{"$bytes": base64}`. */
const BINARY = new Set(['fs:readPdf', 'fs:pdfAsset']);

function revive(value: unknown): unknown {
  if (!value || typeof value !== 'object') return value;
  const packed = (value as { $bytes?: unknown }).$bytes;
  if (typeof packed === 'string') return Uint8Array.from(atob(packed), (c) => c.charCodeAt(0));
  if (Array.isArray(value)) return value.map(revive);
  return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, revive(v)]));
}

export const ipcRenderer = {
  async invoke(channel: string, payload?: unknown): Promise<never> {
    try {
      const answer = await (channel === 'session:create' ? created(payload) : call(channel, payload));
      return (BINARY.has(channel) ? revive(answer) : answer) as never;
    } catch (e) {
      throw new Error(`Error invoking remote method '${channel}': ${String(e)}`);
    }
  },
  send(channel: string, payload?: unknown): void {
    void call(channel, payload).catch((e) => console.warn(channel, e));
  },
  on(channel: string, listener: Listener): void {
    let set = listeners.get(channel);
    if (!set) listeners.set(channel, (set = new Set()));
    set.add(listener);
  },
  removeListener(channel: string, listener: Listener): void {
    listeners.get(channel)?.delete(listener);
  }
};

export const contextBridge = {
  exposeInMainWorld(name: string, value: unknown): void {
    Object.defineProperty(window, name, { value, configurable: true });
  }
};

export const webUtils = {
  /** The page cannot see paths; the shell puts them in from the drag pasteboard when `app:attachPaths` arrives. */
  getPathForFile: (file: File): string => `arctri-drop:${file.name}`
};

connect(receive);
installWindowBehaviour();
