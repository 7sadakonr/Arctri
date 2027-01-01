import { describe, expect, it } from 'vitest';
import { gateFolder } from './task-gate';

describe('gateFolder', () => {
  const gates = { '/p/app': 'a', '/p/app/web': 'w' };
  it('takes the nearest folder that holds the one asked about, worktrees included', () => {
    expect(gateFolder(gates, '/p/app')).toBe('/p/app');
    expect(gateFolder(gates, '/p/app/web/src')).toBe('/p/app/web');
    expect(gateFolder(gates, '/p/app.worktrees/fix')).toBe('/p/app');
    expect(gateFolder(gates, '/p/apple')).toBeUndefined();
    expect(gateFolder(gates, '/p')).toBeUndefined();
  });
});
