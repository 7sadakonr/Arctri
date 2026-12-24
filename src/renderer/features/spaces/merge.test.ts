import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Space } from '@shared/types/space';

const requestMerge = vi.fn();
const switchSpace = vi.fn();
const toast = vi.fn();
vi.mock('@/lib/api', () => ({ api: { spaces: { requestMerge } } }));
vi.mock('@/lib/i18n', () => ({ tNow: (k: string) => k }));
vi.mock('@/stores/space-layouts', () => ({ switchSpace }));
vi.mock('@/stores/ui', () => ({ useUi: { getState: () => ({ toast }) } }));
const infos: Record<string, { kind: string; state: string }> = {};
let listener: (() => void) | undefined;
vi.mock('@/stores/spaces', () => ({ uniqueNames: vi.fn(), useSpaces: { getState: () => ({ activeSpaceId: 'w', spaces: [{ id: 'w', sessionIds: ['sh', 'ag'] }] }) } }));
vi.mock('@/stores/sessions', () => ({ useSessions: { getState: () => ({ infos }), subscribe: (fn: () => void) => { listener = fn; return () => { listener = undefined; }; } } }));
vi.mock('@/stores/agent-status', () => ({ useAgentStatus: { getState: () => ({ byId: {} }) } }));
vi.mock('../launcher/actions', () => ({ forgetProject: vi.fn(), openShell: vi.fn(), profileForFolder: vi.fn(), rememberProject: vi.fn() }));

const { mergeSpace } = await import('./actions');
const space = { id: 'w' } as Space;

describe('mergeSpace', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    listener = undefined;
    infos['sh'] = { kind: 'shell', state: 'running' };
    infos['ag'] = { kind: 'agent', state: 'running' };
  });

  it('brings the agent tab to the front, and says the request waits when the agent already ran', async () => {
    requestMerge.mockResolvedValue({ ok: true, value: { opened: false, queued: true } });
    await mergeSpace(space);
    expect(switchSpace).toHaveBeenCalledWith('w', 'ag');
    expect(toast).toHaveBeenCalledWith('spaces.mergeQueued', undefined);
  });

  it('only says so when the merge was done at once', async () => {
    requestMerge.mockResolvedValue({ ok: true, value: { opened: false, queued: false, merged: true } });
    await mergeSpace(space);
    expect(toast).toHaveBeenCalledWith('spaces.merged', undefined);
    expect(switchSpace).not.toHaveBeenCalled();
  });

  it('brings a just-started agent forward once its tab arrives', async () => {
    delete infos['ag'];
    requestMerge.mockResolvedValue({ ok: true, value: { opened: true, queued: true } });
    await mergeSpace(space);
    expect(switchSpace).toHaveBeenLastCalledWith('w', undefined);
    infos['ag'] = { kind: 'agent', state: 'running' };
    listener!();
    expect(switchSpace).toHaveBeenLastCalledWith('w', 'ag');
    expect(listener).toBeUndefined();
    expect(toast).not.toHaveBeenCalled();
  });

  it('reports a refusal and stays where it is', async () => {
    requestMerge.mockResolvedValue({ ok: false, error: 'nope' });
    await mergeSpace(space);
    expect(toast).toHaveBeenCalledWith('spaces.failed', 'error');
    expect(switchSpace).not.toHaveBeenCalled();
  });
});
