import { describe, expect, it } from 'vitest';
import { shouldLaunchUi } from './reopen';

describe('shouldLaunchUi', () => {
  it('opens the window when a click comes and none is attached', () => {
    expect(shouldLaunchUi({ hasClient: false, msSinceStart: 60_000, msSinceLastLaunch: undefined })).toBe(true);
  });
  it('leaves an attached window alone', () => {
    expect(shouldLaunchUi({ hasClient: true, msSinceStart: 60_000, msSinceLastLaunch: undefined })).toBe(false);
  });
  it('ignores the first moments after the background process started', () => {
    expect(shouldLaunchUi({ hasClient: false, msSinceStart: 500, msSinceLastLaunch: undefined })).toBe(false);
  });
  it('does not open a second window while the first is still coming up, but tries again later', () => {
    expect(shouldLaunchUi({ hasClient: false, msSinceStart: 60_000, msSinceLastLaunch: 3000 })).toBe(false);
    expect(shouldLaunchUi({ hasClient: false, msSinceStart: 60_000, msSinceLastLaunch: 9000 })).toBe(true);
  });
});
