import { describe, expect, it } from 'vitest';
import { promptColumns } from './prompt-cols';

describe('promptColumns', () => {
  it('is what the pane holds, less the overflow', () => {
    expect(promptColumns(434, 8, 0)).toBe(50);
    expect(promptColumns(434, 8, 3)).toBe(47);
  });
  it('never gives up more than half of the room, however far the prompt overflows', () => {
    expect(promptColumns(434, 8, 40)).toBe(25);
  });
  it('asks for no limit when the face could not be measured', () => {
    expect(promptColumns(434, 0, 0)).toBe(Infinity);
  });
});
