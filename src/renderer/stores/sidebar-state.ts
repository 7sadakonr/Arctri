import { api } from '@/lib/api';
import { useSpaces, type SidebarView } from './spaces';
import { useUi } from './ui';

export interface SidebarState {
  open: boolean;
  view: SidebarView;
}

/** The right-hand panel as the Space in front has it; a Space that never chose follows the window's preference. */
export function sidebarOf(): SidebarState {
  const sp = useSpaces.getState();
  const prefs = useUi.getState().prefs;
  const own = sp.activeSpaceId ? sp.ui[sp.activeSpaceId] : undefined;
  return { open: own?.sidebarOpen ?? prefs.sidebarOpen, view: own?.sidebarView ?? prefs.sidebarView };
}

/** React side of `sidebarOf`. */
export function useSidebar(): SidebarState {
  const own = useSpaces((s) => (s.activeSpaceId ? s.ui[s.activeSpaceId] : undefined));
  const open = useUi((s) => s.prefs.sidebarOpen);
  const view = useUi((s) => s.prefs.sidebarView);
  return { open: own?.sidebarOpen ?? open, view: own?.sidebarView ?? view };
}

/** Changes the panel of the Space in front; with no Space (nothing opened yet) it changes the window's preference. */
export function setSidebar(patch: Partial<SidebarState>): void {
  const sp = useSpaces.getState();
  if (sp.activeSpaceId) {
    sp.setSpaceUi(sp.activeSpaceId, { ...(patch.open !== undefined ? { sidebarOpen: patch.open } : {}), ...(patch.view ? { sidebarView: patch.view } : {}) });
    return;
  }
  const prefs = { ...(patch.open !== undefined ? { sidebarOpen: patch.open } : {}), ...(patch.view ? { sidebarView: patch.view } : {}) };
  useUi.getState().setPrefs({ ...useUi.getState().prefs, ...prefs });
  void api.prefs.set(prefs).then((p) => useUi.getState().setPrefs(p), () => undefined);
}
