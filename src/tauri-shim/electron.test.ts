import { describe, expect, it, vi } from 'vitest';
import type { Frame } from './transport';

const shell = vi.hoisted(() => ({
  deliver: (_: Frame): void => undefined,
  answers: [] as Array<(value: unknown) => void>
}));

vi.mock('./transport', () => ({
  call: () => new Promise((resolve) => shell.answers.push(resolve)),
  connect: (onFrame: (frame: Frame) => void) => (shell.deliver = onFrame)
}));
vi.mock('./window-behaviour', () => ({ installWindowBehaviour: () => undefined }));

const { ipcRenderer } = await import('./electron');

const seen: string[] = [];
ipcRenderer.on('session:changed', ((_: unknown, info: { id: string; phase: string }) => seen.push(`${info.id} ${info.phase}`)) as never);
const changed = (id: string, phase: string): void => shell.deliver({ c: 'session:changed', p: { id, phase } });

describe('session:create over Tauri', () => {
  it('lets no news of the new session overtake the answer', async () => {
    changed('old', 'editing');
    const answer = ipcRenderer.invoke('session:create', {}).then(() => seen.push('answer'));
    changed('new', 'editing');
    changed('old', 'running');
    shell.answers.shift()!({ id: 'new', phase: 'unknown' });
    await answer;
    await new Promise((done) => setTimeout(done, 1));
    expect(seen).toEqual(['old editing', 'old running', 'answer', 'new editing']);
  });
});
