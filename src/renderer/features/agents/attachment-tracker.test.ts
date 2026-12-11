import { describe, expect, it } from 'vitest';
import { AGENT_META } from '@shared/agents/meta';
import { GRACE_MS, inputRegion, isBannerMediaToken, numberOf, placeholdersIn, reconcile, type InputPatterns, type TrackedAttachment } from './attachment-tracker';

const claude: InputPatterns = { prompt: /^\s*[│|]?\s*[>❯]/, placeholder: /\[Image #\d+\]/g };
const agy: InputPatterns = AGENT_META.antigravity.input;

const att = (over: Partial<TrackedAttachment> = {}): TrackedAttachment => ({
  id: '1', ref: '@docs/a.png', name: 'a.png', image: true, addedAt: 0, tokensBefore: [], seen: false, ...over
});

describe('inputRegion', () => {
  it('starts at the last prompt line', () => {
    expect(inputRegion(['> old', 'answer', '│ > new │', 'footer'], claude.prompt)).toBe('│ > new │\nfooter');
  });
  it('is undefined without a prompt', () => {
    expect(inputRegion(['working...'], claude.prompt)).toBeUndefined();
  });
});

describe('reconcile', () => {
  it('finds the prompt drawn as ❯', () => {
    expect(reconcile(['❯ @docs/a.png'], [att()], claude, 10)).toHaveLength(1);
  });
  it('shows an image pasted with the agent\'s own key, with the preview taken at that moment', () => {
    const out = reconcile(['❯ [Image #3]'], [], claude, 10, () => ({ thumb: 'data:x' }));
    expect(out).toHaveLength(1);
    expect(out[0]!.name).toBe('Image #3');
    expect(out[0]!.thumb).toBe('data:x');
  });
  it('does not show the same placeholder twice, nor one already bound to an attachment', () => {
    const bound = att({ seen: true, token: '[Image #1]' });
    expect(reconcile(['❯ [Image #1] [Image #2]'], [bound], claude, 10)).toHaveLength(2);
  });
  it('a file that is not an image never takes a placeholder', () => {
    const out = reconcile(['❯ [Image #1]'], [att({ image: false })], claude, 10);
    expect(out.find((a) => a.id === '1')?.token).toBeUndefined();
  });
  it('keeps an attachment whose ref is in the message, even when the path wraps', () => {
    const out = reconcile(['│ > look at @docs/', '│   a.png │'], [att()], claude, 10);
    expect(out).toHaveLength(1);
    expect(out[0]!.seen).toBe(true);
  });
  it('binds the placeholder the agent made of the path', () => {
    const out = reconcile(['> [Image #1]'], [att()], claude, 10);
    expect(out[0]!.token).toBe('[Image #1]');
  });
  it('does not bind a placeholder that was already there', () => {
    const out = reconcile(['> [Image #1]'], [att({ tokensBefore: ['[Image #1]'] })], claude, 10);
    expect(out[0]!.token).toBeUndefined();
  });
  it('drops it once the user deleted it from the message', () => {
    const seen = att({ seen: true, token: '[Image #1]' });
    expect(reconcile(['> hello'], [seen], claude, 10)).toEqual([]);
  });
  it('drops it after the message was sent (a new empty prompt)', () => {
    const seen = att({ seen: true });
    expect(reconcile(['> @docs/a.png', 'answer', '> '], [seen], claude, 10)).toEqual([]);
  });
  it('waits for the agent to draw it, then gives up', () => {
    const fresh = att();
    expect(reconcile(['> '], [fresh], claude, 100)).toHaveLength(1);
    expect(reconcile(['> '], [fresh], claude, GRACE_MS + 1)).toEqual([]);
  });
  it('changes nothing when no prompt is showing', () => {
    const list = [att({ seen: true })];
    expect(reconcile(['Allow this command?'], list, claude, 10)).toBe(list);
  });
});

describe('numberOf', () => {
  it('reads N from the placeholder', () => {
    expect(numberOf({ token: '[Image #12]' })).toBe(12);
    expect(numberOf({ token: '[Media #2]' })).toBe(2);
    expect(numberOf({})).toBeUndefined();
    expect(isBannerMediaToken('[Media #1]')).toBe(true);
    expect(isBannerMediaToken('[Image #1]')).toBe(false);
  });
});

describe('Antigravity media banner', () => {
  const divider = '────────────────────────────────────────────────────────────────────────────────';

  it('tracks a single collapsed pasted image above the prompt divider with thumb and high-res preview', () => {
    const screen = [
      '  ▸ 📎 1 media attached (clipboard, 29 KB, image/png)  (ctrl+o to expand)',
      divider,
      '> Auto mode: edits & safe commands auto-approved (shift+tab to cycle)',
      divider
    ];
    const out = reconcile(screen, [], agy, 10, () => ({ name: 'image', thumb: 'data:thumb1', preview: 'data:full1' }));
    expect(out).toHaveLength(1);
    expect(out[0]).toMatchObject({ token: '[Media #1]', thumb: 'data:thumb1', preview: 'data:full1', image: true });
    expect(numberOf(out[0]!)).toBe(1);
  });

  it('tracks multiple pasted images in both collapsed and expanded (ctrl+o) views, preserving earlier thumbnails', () => {
    const screen1 = [
      '  ▸ 📎 1 media attached (clipboard, 29 KB, image/png)  (ctrl+o to expand)',
      divider,
      '> ',
      divider
    ];
    const previews = [
      { name: 'image', thumb: 'data:t1', preview: 'data:f1' },
      { name: 'image', thumb: 'data:t2', preview: 'data:f2' }
    ];
    const first = reconcile(screen1, [], agy, 10, () => previews.shift());
    expect(first).toHaveLength(1);

    const screen2Collapsed = [
      '  ▸ 📎 2 media attached  (ctrl+o to expand)',
      divider,
      '> ',
      divider
    ];
    const second = reconcile(screen2Collapsed, first, agy, 20, () => previews.shift());
    expect(second).toHaveLength(2);
    expect(second[0]!.thumb).toBe('data:t1');
    expect(second[1]!.thumb).toBe('data:t2');
    expect(second[1]!.preview).toBe('data:f2');

    const screen2Expanded = [
      '  ▾ 📎 2 Media(s) attached',
      '    1. clipboard · 29 KB · image/png',
      '    2. file · 44 KB · image/png',
      '  (ctrl+o to collapse)',
      divider,
      '> ',
      divider
    ];
    const expanded = reconcile(screen2Expanded, second, agy, 30);
    expect(expanded).toHaveLength(2);
    expect(placeholdersIn(screen2Expanded, agy)).toEqual(['[Media #1]', '[Media #2]']);

    const screen2Images = ['  ▸ 📎 2 image(s) (73 KB)  (ctrl+o to expand)', divider, '> '];
    expect(placeholdersIn(screen2Images, agy)).toEqual(['[Media #1]', '[Media #2]']);

    // Cleared after Esc or send
    const cleared = reconcile([divider, '> ', divider], expanded, agy, 40);
    expect(cleared).toEqual([]);
  });

  it('ignores older media banners in chat scrollback separated from the current prompt', () => {
    const screen = [
      '  ▸ 📎 1 media attached (clipboard, 29 KB, image/png)',
      'Assistant: I see your screenshot.',
      '',
      divider,
      '> ',
      divider
    ];
    expect(placeholdersIn(screen, agy)).toEqual([]);
    expect(reconcile(screen, [], agy, 10)).toEqual([]);
  });
});
