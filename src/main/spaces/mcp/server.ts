import { randomBytes, timingSafeEqual } from 'node:crypto';
import { createServer, type IncomingMessage, type Server } from 'node:http';
import { callTool, callToolText, toolList, TOOL_NAMES, ToolError, type ToolDeps } from './tools';

const MAX_BODY = 1_000_000;
const PROTOCOL = '2025-03-26';

/** Read by the agent when it connects: how to split work into other agents. */
const INSTRUCTIONS = [
  'Arctri can run other agents for you, each in its own pane.',
  'To hand off work that only reads, reviews or researches: agent_spawn (a pane beside yours, same files), then agent_wait with the id it returns, then agent_read for the result. agent_send gives it more work; agent_close removes its pane when you are done.',
  'To hand off work that edits code, use space_create instead: the agent gets its own git worktree, so your files and its files cannot clash. Merge it back with space_merge when it is done.',
  'Several agents can run at once: spawn them all first, then wait for each. Do not poll with agent_read in a loop: agent_wait returns when the agent stops.',
  'Agents you start cannot start agents of their own, and there is a limit on how many are open at once.',
  'Say what you are doing with agent_report_status (working when a long task starts, blocked when you need the person, done when finished): Arctri shows it on your tab and notifies the person for blocked and done. notify is only for something else they must know. In a local terminal tab the same is available as the `arctri` command (`arctri status`, `arctri notify`, `arctri --help`); where that command is missing (WSL, Windows), use these tools.'
].join(' ');

type Json = Record<string, unknown>;
const rpcError = (id: unknown, code: number, message: string): Json => ({ jsonrpc: '2.0', id: id ?? null, error: { code, message } });

/** One JSON-RPC message from an agent whose token maps to `caller`. Notifications return undefined (HTTP 202). */
export async function handleRpc(deps: ToolDeps, caller: string, msg: unknown): Promise<Json | undefined> {
  if (!msg || typeof msg !== 'object') return rpcError(null, -32600, 'Invalid request');
  const m = msg as { id?: unknown; method?: unknown; params?: unknown };
  if (typeof m.method !== 'string') return rpcError(m.id, -32600, 'Invalid request');
  if (m.id === undefined) return undefined; // a notification such as notifications/initialized
  switch (m.method) {
    case 'initialize':
      return { jsonrpc: '2.0', id: m.id, result: { protocolVersion: PROTOCOL, capabilities: { tools: {} }, serverInfo: { name: 'arctri', version: '1' }, instructions: INSTRUCTIONS } };
    case 'ping':
      return { jsonrpc: '2.0', id: m.id, result: {} };
    case 'tools/list':
      return { jsonrpc: '2.0', id: m.id, result: { tools: toolList() } };
    case 'tools/call': {
      const p = (m.params ?? {}) as { name?: unknown; arguments?: unknown };
      try {
        const out = await callTool(deps, caller, String(p.name), p.arguments);
        return { jsonrpc: '2.0', id: m.id, result: { content: [{ type: 'text', text: JSON.stringify(out, null, 2) }] } };
      } catch (e) {
        if (!(e instanceof ToolError)) throw e;
        return { jsonrpc: '2.0', id: m.id, result: { isError: true, content: [{ type: 'text', text: e.message }] } };
      }
    }
    default:
      return rpcError(m.id, -32601, 'Method not found');
  }
}

async function readBody(req: IncomingMessage): Promise<string> {
  let size = 0;
  const chunks: Buffer[] = [];
  for await (const c of req) {
    size += (c as Buffer).length;
    if (size > MAX_BODY) throw new Error('too large');
    chunks.push(c as Buffer);
  }
  return Buffer.concat(chunks).toString('utf8');
}

/** Streamable-HTTP MCP (plain JSON responses) on 127.0.0.1. A bearer token, issued per agent session, says who is calling. */
export class SpaceMcpServer {
  private server?: Server;
  private tokens = new Map<string, string>();
  private byToken = new Map<string, string>();
  port = 0;

  constructor(private readonly deps: ToolDeps) {}

  /** The token an agent session presents; stable for the life of the session. */
  issue(sessionId: string): string {
    const have = this.tokens.get(sessionId);
    if (have) return have;
    const t = randomBytes(24).toString('hex');
    this.tokens.set(sessionId, t);
    this.byToken.set(t, sessionId);
    return t;
  }

  revoke(sessionId: string): void {
    const t = this.tokens.get(sessionId);
    if (t) this.byToken.delete(t);
    this.tokens.delete(sessionId);
  }

  private who(header: string | undefined): string | undefined {
    const m = /^Bearer ([0-9a-f]{48})$/.exec(header ?? '');
    if (!m) return undefined;
    for (const [t, id] of this.byToken) {
      if (timingSafeEqual(Buffer.from(t), Buffer.from(m[1]!))) return id;
    }
    return undefined;
  }

  get url(): string {
    return `http://127.0.0.1:${this.port}/mcp`;
  }

  /** `POST /cli/<tool>`: the `arctri` command. A form in, plain text out (200, or 422 with the reason), through the same tools as MCP. */
  private async cli(res: import('node:http').ServerResponse, caller: string, name: string, req: IncomingMessage): Promise<void> {
    const text = (code: number, body: string) => void res.writeHead(code, { 'Content-Type': 'text/plain; charset=utf-8' }).end(`${body}\n`);
    // the plugin's own hook asks for it: not a tool an agent is offered
    if (name === 'task_gate') {
      const dir = new URLSearchParams(await readBody(req).catch(() => '')).get('dir') ?? '';
      return void res.writeHead(200, { 'Content-Type': 'text/plain; charset=utf-8' }).end(this.deps.taskGate?.(caller, dir) ?? '');
    }
    if (name !== 'whoami' && !TOOL_NAMES.includes(name)) return text(404, `Unknown command ${name}`);
    try {
      const params = Object.fromEntries(new URLSearchParams(await readBody(req)));
      text(200, await callToolText(this.deps, caller, name, params));
    } catch (e) {
      if (e instanceof ToolError) return text(422, e.message);
      if (e instanceof Error && e.message === 'too large') return text(413, 'Too large: the message must be under 1 MB');
      text(400, 'Bad request');
    }
  }

  async start(): Promise<void> {
    this.server = createServer((req, res) => {
      void (async () => {
        const caller = this.who(req.headers.authorization);
        if (!caller) return void res.writeHead(401).end();
        if (req.method !== 'POST') return void res.writeHead(405, { Allow: 'POST' }).end();
        const cli = /^\/cli\/([a-z_]+)$/.exec(req.url ?? '');
        if (cli) return void (await this.cli(res, caller, cli[1]!, req));
        try {
          const body = JSON.parse(await readBody(req)) as unknown;
          const msgs = Array.isArray(body) ? body : [body];
          const out = (await Promise.all(msgs.map((m) => handleRpc(this.deps, caller, m)))).filter((x): x is Json => !!x);
          if (!out.length) return void res.writeHead(202).end();
          res.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(Array.isArray(body) ? out : out[0]));
        } catch {
          res.writeHead(400, { 'Content-Type': 'application/json' }).end(JSON.stringify(rpcError(null, -32700, 'Parse error')));
        }
      })();
    });
    await new Promise<void>((resolve, reject) => {
      this.server!.once('error', reject);
      this.server!.listen(0, '127.0.0.1', () => resolve());
    });
    this.port = (this.server.address() as { port: number }).port;
  }

  stop(): void {
    this.server?.close();
  }
}
