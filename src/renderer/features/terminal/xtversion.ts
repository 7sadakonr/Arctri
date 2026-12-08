/**
 * Claude Code asks the terminal who it is (XTVERSION, `CSI > q`). When the answer starts with "xterm.js" it scrolls with its smoothed
 * wheel handling (a decay curve, paced draining of queued wheel events, 3 lines per event); an unknown terminal gets one line per
 * event, which feels choppy. xterm.js does not answer the query itself, so it is answered here.
 */
export const XTERM_JS_VERSION = '6.0.0';

/** The reply: DCS > | name(version) ST. */
export const XTVERSION_REPLY = `\x1bP>|xterm.js(${XTERM_JS_VERSION})\x1b\\`;

interface ParserLike {
  registerCsiHandler(id: { prefix?: string; final: string }, cb: (params: (number | number[])[]) => boolean): unknown;
}

/** Answers `CSI > q` / `CSI > 0 q` through `reply`; other parameters are left alone. */
export function registerXtversion(parser: ParserLike, reply: (data: string) => void): void {
  parser.registerCsiHandler({ prefix: '>', final: 'q' }, (params) => {
    const p = params[0];
    if (p !== undefined && p !== 0) return false;
    reply(XTVERSION_REPLY);
    return true;
  });
}
