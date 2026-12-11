import type { Attachment } from '@shared/types/attachment';

export interface TrackedAttachment extends Attachment {
  id: string;
  addedAt: number;
  /** Placeholders ("[Image #1]") that were already in the message when this was added. */
  tokensBefore: string[];
  /** The placeholder the agent turned this attachment into. */
  token?: string;
  /** Seen in the message at least once. */
  seen: boolean;
}

export interface InputPatterns {
  prompt: RegExp;
  placeholder: RegExp;
  /** Optional banner drawn immediately above the prompt box reporting attached media count (e.g. Antigravity's `📎 N media attached`). */
  mediaBanner?: RegExp;
}

/** The number in `[Image #N]` or `[Media #N]` that the agent made of this attachment. */
export const numberOf = (a: Pick<TrackedAttachment, 'token'>): number | undefined => {
  const m = /#(\d+)/.exec(a.token ?? '');
  return m ? Number(m[1]) : undefined;
};

/** True when a token represents a banner-level media attachment (e.g. Antigravity's `📎 N media attached`) rather than inline text. */
export const isBannerMediaToken = (token: string | undefined): boolean => !!token && /^\[Media #\d+\]$/.test(token);

/** How long an attachment may stay unseen before it counts as gone (the agent has to draw it first). */
export const GRACE_MS = 3000;

const squash = (s: string): string => s.replace(/[\s│|╭╮╰╯─]/g, '');

const DIVIDER_LINE = /^\s*[─━═-]{4,}\s*$/;
const COLLAPSE_HINT = /\(ctrl\+o to collapse\)/i;
const EXPANDED_ITEM = /^\s+\d+\.\s+/;

function promptIndex(lines: string[], prompt: RegExp): number {
  for (let i = lines.length - 1; i >= 0; i--) {
    if (prompt.test(lines[i]!)) return i;
  }
  return -1;
}

/**
 * Counts attached media in a banner rendered immediately above the prompt box (e.g. Antigravity's `▸ 📎 1 media attached`
 * collapsed above `────`, or `▾ 📎 2 Media(s) attached` with numbered items and `(ctrl+o to collapse)`).
 * Stops at the first unrelated or blank line so older messages in scrollback are never miscounted.
 */
export function mediaBannerCount(lines: string[], promptIdx: number, banner: RegExp): number {
  const limit = Math.max(0, promptIdx - 60);
  for (let i = promptIdx - 1; i >= limit; i--) {
    const line = lines[i]!;
    const m = banner.exec(line);
    if (m) return Math.min(50, Math.max(0, Number(m[1])));
    if (DIVIDER_LINE.test(line) || COLLAPSE_HINT.test(line) || EXPANDED_ITEM.test(line)) continue;
    break;
  }
  return 0;
}

function tokensAt(lines: string[], idx: number, patterns: InputPatterns): string[] {
  const region = lines.slice(idx).join('\n');
  const inline: string[] = region.match(patterns.placeholder) ?? [];
  const count = patterns.mediaBanner ? mediaBannerCount(lines, idx, patterns.mediaBanner) : 0;
  if (!count) return inline;
  const banner = Array.from({ length: count }, (_, k) => `[Media #${k + 1}]`);
  return [...inline, ...banner];
}

/** The message box as text: from the last prompt line to the bottom of the screen. Undefined when no prompt is showing. */
export function inputRegion(lines: string[], prompt: RegExp): string | undefined {
  const idx = promptIndex(lines, prompt);
  return idx >= 0 ? lines.slice(idx).join('\n') : undefined;
}

/**
 * Compares the attachments with what the message box shows now and returns the ones that are still in it.
 * An attachment is in the message when its `@ref` or the placeholder the agent made of it is there. If the
 * prompt cannot be found (an approval is showing, say) nothing changes.
 */
export function reconcile(
  lines: string[],
  list: TrackedAttachment[],
  patterns: InputPatterns,
  now: number,
  /** Preview for a placeholder nobody here made (an image the user pasted with the agent's own key, like Alt+V). */
  onOrphan?: (token: string) => { name?: string; thumb?: string; preview?: string } | undefined
): TrackedAttachment[] {
  const idx = promptIndex(lines, patterns.prompt);
  if (idx < 0) return list;
  const region = lines.slice(idx).join('\n');
  const flat = squash(region);
  const tokens = tokensAt(lines, idx, patterns);
  const claimed = new Set(list.map((a) => a.token).filter((t): t is string => !!t));
  const out: TrackedAttachment[] = [];
  for (const a of list) {
    let token = a.token;
    const byRef = flat.includes(squash(a.ref));
    if (!byRef && !token && a.image) {
      token = tokens.find((t) => !claimed.has(t) && !a.tokensBefore.includes(t));
      if (token) claimed.add(token);
    }
    const present = byRef || (!!token && tokens.includes(token));
    if (present) out.push({ ...a, token, seen: true });
    else if (!a.seen && now - a.addedAt < GRACE_MS) out.push(a);
  }
  // placeholders nobody here made: the agent's own paste (Alt+V / Ctrl+V). They stay while the placeholder is in the message
  for (const token of new Set(tokens)) {
    if (claimed.has(token)) continue;
    const extra = onOrphan?.(token);
    out.push({
      id: `token-${token}`, ref: token, name: extra?.name ?? token.replace(/^\[|\]$/g, ''), image: true, thumb: extra?.thumb, preview: extra?.preview,
      addedAt: now, tokensBefore: [], token, seen: true
    });
  }
  return out;
}

/** The placeholders in the message box now (taken when an attachment is added, so later ones can be told apart). */
export function placeholdersIn(lines: string[], patterns: InputPatterns): string[] {
  const idx = promptIndex(lines, patterns.prompt);
  return idx >= 0 ? tokensAt(lines, idx, patterns) : [];
}
