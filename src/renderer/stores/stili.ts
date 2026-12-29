import { create } from 'zustand';
import type { StiliSnapshot } from '@shared/types/stili';

interface StiliState {
  snapshot: StiliSnapshot;
  set(snapshot: StiliSnapshot): void;
}

export const useStili = create<StiliState>()((set) => ({
  snapshot: { state: 'absent', projects: [], cards: [] },
  set: (snapshot) => set({ snapshot })
}));
