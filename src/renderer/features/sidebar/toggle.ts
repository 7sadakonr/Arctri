import { setSidebar, sidebarOf } from '@/stores/sidebar-state';

/** Shows or hides the panel at the right, for the workspace in front (each one keeps its own). */
export function toggleSidebar(): void {
  setSidebar({ open: !sidebarOf().open });
}
