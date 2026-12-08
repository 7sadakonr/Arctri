/** A background copy of the app is the one macOS sees as "running" once the window is gone, so a click on the icon reaches it. */
export const MIN_AGE_MS = 2000;
export const RELAUNCH_GAP_MS = 8000;

/**
 * Whether a click on the app should start the window now. Never while a window is attached (that one is brought forward), never in the
 * first moments of the background process (its own start-up can look like a click), and not twice in a row while the first is still opening.
 */
export function shouldLaunchUi(s: { hasClient: boolean; msSinceStart: number; msSinceLastLaunch: number | undefined }): boolean {
  if (s.hasClient) return false;
  if (s.msSinceStart < MIN_AGE_MS) return false;
  return s.msSinceLastLaunch === undefined || s.msSinceLastLaunch >= RELAUNCH_GAP_MS;
}
