import { describe, expect, it } from 'vitest';
import { handleRpc } from './server';
import { mcpLaunch } from './launch';
import type { ToolDeps } from './tools';

const deps = { service: { spaceOfSession: () => undefined, list: () => [], get: () => undefined, canManage: () => false }, cwdOf: () => undefined, statusOf: () => undefined } as unknown as ToolDeps;

describe('space MCP', () => {
  it('answers initialize and lists the tools', async () => {
    expect((await handleRpc(deps, 's', { jsonrpc: '2.0', id: 1, method: 'initialize' }))?.['result']).toMatchObject({ serverInfo: { name: 'arctri' } });
    const l = (await handleRpc(deps, 's', { jsonrpc: '2.0', id: 2, method: 'tools/list' }))?.['result'] as { tools: Array<{ name: string }> };
    expect(l.tools.map((t) => t.name)).toEqual(['space_create', 'space_list', 'space_status', 'space_diff', 'space_send', 'space_merge', 'space_delete', 'agent_spawn', 'agent_list', 'agent_read', 'agent_wait', 'agent_send', 'agent_close', 'agent_report_status', 'notify']);
  });
  it('describes the inputs of the agent tools with the right types, and tells the agent how to use them', async () => {
    const l = (await handleRpc(deps, 's', { jsonrpc: '2.0', id: 2, method: 'tools/list' }))?.['result'] as { tools: Array<{ name: string; inputSchema: { properties: Record<string, { type: string; enum?: string[] }>; required: string[] } }> };
    const tool = (n: string) => l.tools.find((t) => t.name === n)!.inputSchema;
    expect(tool('agent_spawn').properties['direction']).toMatchObject({ type: 'string', enum: ['right', 'down'] });
    expect(tool('agent_spawn').properties['agent']).toMatchObject({ enum: ['claude-code', 'codex', 'antigravity'] });
    expect(tool('agent_wait').properties['until']?.enum).toEqual(['stopped', 'blocked', 'done']);
    expect(tool('agent_wait').properties['timeoutMs']?.type).toBe('number');
    expect(tool('agent_read').properties['lines']?.type).toBe('number');
    expect(tool('agent_wait').required).toEqual(['id']);
    const init = (await handleRpc(deps, 's', { jsonrpc: '2.0', id: 1, method: 'initialize' }))?.['result'] as { instructions: string };
    expect(init.instructions).toMatch(/agent_spawn.*agent_wait.*agent_read/);
    expect(init.instructions).toMatch(/space_create/);
  });
  it('rejects bad agent arguments as tool errors', async () => {
    for (const [name, args] of [['agent_read', { id: 'x', lines: 0 }], ['agent_wait', { id: 'x', timeoutMs: 5 }], ['agent_spawn', { prompt: 'p', direction: 'up' }]] as const) {
      const r = await handleRpc(deps, 's', { jsonrpc: '2.0', id: 9, method: 'tools/call', params: { name, arguments: args } });
      expect(r?.['result'], name).toMatchObject({ isError: true });
    }
  });
  it('lets an agent report its status and ask for a notification, with the text cleaned', async () => {
    const seen: unknown[] = [];
    const d = { ...deps, report: (id: string, r: unknown) => (seen.push([id, r]), id === 's'), notify: (id: string, t: string, b: string) => (seen.push([id, t, b]), true) } as unknown as ToolDeps;
    const call = (name: string, args: unknown) => handleRpc(d, 's', { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name, arguments: args } });
    expect((await call('agent_report_status', { state: 'blocked', message: 'need\nyour  OK' }))?.['result']).not.toMatchObject({ isError: true });
    expect(seen[0]).toEqual(['s', { state: 'blocked', message: 'need your OK' }]);
    expect((await call('agent_report_status', { state: 'thinking' }))?.['result']).toMatchObject({ isError: true });
    expect((await call('notify', { title: 'Build done', body: '42 tests' }))?.['result']).not.toMatchObject({ isError: true });
    expect(seen[1]).toEqual(['s', 'Build done', '42 tests']);
    const other = await handleRpc(d, 'x', { jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'agent_report_status', arguments: { state: 'done' } } });
    expect(other?.['result']).toMatchObject({ isError: true });
  });
  it('ignores notifications and rejects unknown methods', async () => {
    expect(await handleRpc(deps, 's', { jsonrpc: '2.0', method: 'notifications/initialized' })).toBeUndefined();
    expect((await handleRpc(deps, 's', { jsonrpc: '2.0', id: 3, method: 'nope' }))?.['error']).toMatchObject({ code: -32601 });
  });
  it('reports tool errors as tool results, not protocol errors', async () => {
    const r = await handleRpc(deps, 's', { jsonrpc: '2.0', id: 4, method: 'tools/call', params: { name: 'space_send', arguments: { id: 'x', message: 'hi' } } });
    expect(r?.['result']).toMatchObject({ isError: true });
    const bad = await handleRpc(deps, 's', { jsonrpc: '2.0', id: 5, method: 'tools/call', params: { name: 'space_merge', arguments: {} } });
    expect(bad?.['result']).toMatchObject({ isError: true });
  });
  it('builds launch args per agent and refuses odd values', () => {
    const tok = 'a'.repeat(48);
    expect(mcpLaunch('claude-code', 'http://127.0.0.1:5000/mcp', tok, '/tmp/m.json').args).toEqual(['--mcp-config=/tmp/m.json']);
    expect(mcpLaunch('codex', 'http://127.0.0.1:5000/mcp', tok, '').env).toEqual({ ARCTRI_MCP_URL: 'http://127.0.0.1:5000/mcp', ARCTRI_MCP_TOKEN: tok });
    // every agent learns where the server is, so the `arctri` command works in its tab
    expect(mcpLaunch('claude-code', 'http://127.0.0.1:5000/mcp', tok, '/tmp/m.json').env).toEqual({ ARCTRI_MCP_URL: 'http://127.0.0.1:5000/mcp', ARCTRI_MCP_TOKEN: tok });
    expect(mcpLaunch('antigravity', 'http://127.0.0.1:5000/mcp', tok, '/tmp/m.json')).toEqual({ args: [], env: { ARCTRI_MCP_URL: 'http://127.0.0.1:5000/mcp', ARCTRI_MCP_TOKEN: tok } });
    expect(mcpLaunch('codex', 'http://evil.example/mcp', tok, '').args).toEqual([]);
    expect(mcpLaunch('codex', 'http://127.0.0.1:5000/mcp', 'bad', '').args).toEqual([]);
  });
});

describe('space MCP over HTTP', () => {
  it('rejects a missing or wrong token and serves a valid one', async () => {
    const { SpaceMcpServer } = await import('./server');
    const srv = new SpaceMcpServer(deps);
    await srv.start();
    try {
      const body = JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list' });
      expect((await fetch(srv.url, { method: 'POST', body })).status).toBe(401);
      expect((await fetch(srv.url, { method: 'POST', body, headers: { Authorization: `Bearer ${'0'.repeat(48)}` } })).status).toBe(401);
      const token = srv.issue('session-1');
      const ok = await fetch(srv.url, { method: 'POST', body, headers: { Authorization: `Bearer ${token}` } });
      expect(ok.status).toBe(200);
      expect(((await ok.json()) as { result: { tools: unknown[] } }).result.tools).toHaveLength(15);
      srv.revoke('session-1');
      expect((await fetch(srv.url, { method: 'POST', body, headers: { Authorization: `Bearer ${token}` } })).status).toBe(401);
    } finally {
      srv.stop();
    }
  });
});
