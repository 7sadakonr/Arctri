/** How the page reaches the shell: Tauri's IPC, or what an end-to-end test build injects before the page loads. */
import { Channel, invoke } from '@tauri-apps/api/core';

export type Frame = ArrayBuffer | { c: string; p: unknown };

interface Transport {
  call(channel: string, payload: unknown): Promise<unknown>;
  connect(onFrame: (frame: Frame) => void): void;
}

declare global {
  interface Window {
    __ARCTRI_TRANSPORT__?: Transport;
    __ARCTRI_PLATFORM__?: string;
  }
}

const tauri: Transport = {
  call: (channel, payload) => invoke('ipc', { channel, payload: payload ?? null }),
  connect(onFrame) {
    const frames = new Channel<Frame>();
    frames.onmessage = onFrame;
    void invoke('ipc', { channel: 'shell:connect', payload: frames });
  }
};

const transport = (): Transport => window.__ARCTRI_TRANSPORT__ ?? tauri;

export const call = (channel: string, payload?: unknown): Promise<unknown> => transport().call(channel, payload);
export const connect = (onFrame: (frame: Frame) => void): void => transport().connect(onFrame);
