import type { AgentStatus } from '@shared/types/agent-status';
import type { SessionInfo } from '@shared/types/session';

export interface Running {
  agents: number;
  commands: number;
  total: number;
}

/**
 * What would be stopped by closing a workspace: agents that are working (or starting), and commands running in plain shells.
 * An agent that waits for the person, or an idle prompt, is not work in progress.
 */
export function countRunning(
  ids: string[],
  infos: Record<string, SessionInfo | undefined>,
  status: Record<string, Pick<AgentStatus, 'state'> | undefined>
): Running {
  let agents = 0;
  let commands = 0;
  for (const id of ids) {
    const info = infos[id];
    if (!info || info.state === 'exited' || info.state === 'failed') continue;
    if (info.kind === 'agent' || info.runningAgent) {
      const st = status[id]?.state;
      if (st === 'working' || st === 'starting') agents++;
    } else if (info.phase === 'executing') commands++;
  }
  return { agents, commands, total: agents + commands };
}
