import type { AgentId } from '@shared/types/agent';

const SAFE_URL = /^http:\/\/127\.0\.0\.1:\d{1,5}\/mcp$/;

export interface McpLaunch {
  args: string[];
  /** Claude reads its servers from a file; the contents go to this path. */
  file?: { path: string; contents: string };
  env: Record<string, string>;
}

/**
 * How an agent CLI is told about Arctri's MCP server, on its command line so the user's own configuration stays untouched.
 * Codex gets the token from the environment, so it never appears in a process listing.
 */
export function mcpLaunch(adapter: AgentId, url: string, token: string, filePath: string): McpLaunch {
  if (!SAFE_URL.test(url) || !/^[0-9a-f]{48}$/.test(token)) return { args: [], env: {} };
  if (adapter === 'claude-code') {
    const contents = JSON.stringify({ mcpServers: { arctri: { type: 'http', url, headers: { Authorization: `Bearer ${token}` } } } });
    // one word: the option takes a list, and a space-separated form would swallow the arguments that follow
    return { args: [`--mcp-config=${filePath}`], file: { path: filePath, contents }, env: {} };
  }
  if (adapter === 'codex') {
    return {
      args: ['-c', `mcp_servers.arctri.url="${url}"`, '-c', 'mcp_servers.arctri.bearer_token_env_var="ARCTRI_MCP_TOKEN"'],
      env: { ARCTRI_MCP_TOKEN: token }
    };
  }
  // Antigravity (`agy`) has no per-session MCP flag yet; never leak Codex flags to it.
  return { args: [], env: {} };
}
