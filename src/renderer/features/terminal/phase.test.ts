import { describe, expect, it } from 'vitest';
import { needsPromptRedraw, visiblePhase } from './phase';

describe('visiblePhase', () => {
  it('takes what the main process knows until the window has seen a mark of its own', () => {
    expect(visiblePhase(undefined, 'executing')).toBe('executing');
    expect(visiblePhase('unknown', 'executing')).toBe('executing');
  });
  it('prefers what the window saw itself', () => {
    expect(visiblePhase('prompt', 'executing')).toBe('prompt');
    expect(visiblePhase('executing', 'prompt')).toBe('executing');
  });
  it('knows which phases a redraw of the prompt makes sense in', () => {
    expect(needsPromptRedraw('prompt')).toBe(true);
    expect(needsPromptRedraw('editing')).toBe(true);
    expect(needsPromptRedraw('executing')).toBe(false);
    expect(needsPromptRedraw('unknown')).toBe(false);
  });
});
