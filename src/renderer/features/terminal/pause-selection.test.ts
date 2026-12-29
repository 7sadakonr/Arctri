import { describe, expect, it, vi } from 'vitest';
import { deferSelectionWhilePaused, type SelectionRenderer } from './pause-selection';

function service(paused: boolean) {
  const draw = vi.fn();
  const s: SelectionRenderer = {
    _isPaused: paused,
    _needsSelectionRefresh: false,
    _needsFullRefresh: false,
    _selectionState: { start: undefined, end: undefined, columnSelectMode: false },
    handleSelectionChanged: draw
  };
  deferSelectionWhilePaused(s);
  return { s, draw };
}

describe('deferSelectionWhilePaused', () => {
  it('draws a selection change of a terminal on screen', () => {
    const { s, draw } = service(false);
    s.handleSelectionChanged([0, 0], [3, 1], false);
    expect(draw).toHaveBeenCalledWith([0, 0], [3, 1], false);
    expect(s._needsFullRefresh).toBe(false);
  });

  it('only notes it while the terminal is paused, for xterm to apply when shown', () => {
    const { s, draw } = service(true);
    s.handleSelectionChanged([0, 0], [3, 1], true);
    expect(draw).not.toHaveBeenCalled();
    expect(s._selectionState).toEqual({ start: [0, 0], end: [3, 1], columnSelectMode: true });
    expect(s._needsSelectionRefresh && s._needsFullRefresh).toBe(true);
  });
});
