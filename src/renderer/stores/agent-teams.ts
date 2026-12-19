import { create } from 'zustand';

export interface TeamMemberView {
  /** The id of its transcript file, when Claude Code has named one. */
  id?: string;
  name: string;
  kind: string;
}

interface AgentTeamsState {
  /** The teammates of the agent team a tab leads. */
  byId: Record<string, TeamMemberView[] | undefined>;
  set(id: string, members: TeamMemberView[]): void;
}

export const useAgentTeams = create<AgentTeamsState>()((set) => ({
  byId: {},
  set: (id, members) =>
    set((s) => {
      if (members.length === 0) {
        if (!(id in s.byId)) return s;
        const { [id]: _gone, ...rest } = s.byId;
        return { byId: rest };
      }
      return { byId: { ...s.byId, [id]: members } };
    })
}));
