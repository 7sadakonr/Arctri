import { create } from 'zustand';
import type { TeamMember, TeamTask } from '@shared/types/team';

interface AgentTeamsState {
  /** The teammates and subagents of the agent in a tab. */
  byId: Record<string, TeamMember[] | undefined>;
  /** The task list of its team. */
  tasks: Record<string, TeamTask[] | undefined>;
  set(id: string, members: TeamMember[]): void;
  setTasks(id: string, tasks: TeamTask[]): void;
}

/** The record with `id` set to a list, or without `id` when the list is empty. */
const put = <T,>(all: Record<string, T[] | undefined>, id: string, list: T[]): Record<string, T[] | undefined> => {
  if (list.length > 0) return { ...all, [id]: list };
  if (!(id in all)) return all;
  const { [id]: _gone, ...rest } = all;
  return rest;
};

export const useAgentTeams = create<AgentTeamsState>()((set) => ({
  byId: {},
  tasks: {},
  set: (id, members) => set((s) => ({ byId: put(s.byId, id, members) })),
  setTasks: (id, tasks) => set((s) => ({ tasks: put(s.tasks, id, tasks) }))
}));
