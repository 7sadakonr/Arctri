/** The part of `window.__TAURI__` this experiment uses, so that it needs no extra npm package. */
interface Channel<T> {
  onmessage: (message: T) => void;
}

interface TauriGlobal {
  core: {
    invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
    Channel: new <T>() => Channel<T>;
  };
}

export const { invoke, Channel } = (window as unknown as { __TAURI__: TauriGlobal }).__TAURI__.core;

export interface Bench {
  tabs: number;
  switch_ms: number;
  hide: 'visibility' | 'display';
  type_text: string | null;
  keys: string | null;
}

export const report = (line: string): void => void invoke('report', { line });
