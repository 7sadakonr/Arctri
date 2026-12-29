export interface OscToken {
  id: number;
  payload: string;
}

const ESC = '\x1b';
const BEL = '\x07';
const MAX_PAYLOAD = 64 * 1024;
// BEL or ESC; global so lastIndex sets where the search starts
const OSC_END = /[\x07\x1b]/g;

/**
 * Streaming OSC extractor. It only observes the stream; callers forward the
 * original bytes untouched. Sequences split across chunks are handled.
 */
export class OscTokenizer {
  private state: 'ground' | 'esc' | 'osc' | 'oscEsc' = 'ground';
  private buf = '';

  push(chunk: string): OscToken[] {
    const out: OscToken[] = [];
    let i = 0;
    while (i < chunk.length) {
      // ground and osc skip over ordinary text in one step; this sees every byte of output
      if (this.state === 'ground') {
        const esc = chunk.indexOf(ESC, i);
        if (esc === -1) break;
        this.state = 'esc';
        i = esc + 1;
        continue;
      }
      if (this.state === 'osc') {
        OSC_END.lastIndex = i;
        const end = OSC_END.test(chunk) ? OSC_END.lastIndex - 1 : chunk.length;
        const room = MAX_PAYLOAD - this.buf.length;
        if (end - i > room) {
          // the char that overflows is consumed; the rest is read as ground
          this.reset();
          i += room + 1;
          continue;
        }
        this.buf += chunk.slice(i, end);
        if (end === chunk.length) break;
        if (chunk[end] === BEL) this.finish(out);
        else this.state = 'oscEsc';
        i = end + 1;
        continue;
      }
      const c = chunk[i++]!;
      if (this.state === 'esc') {
        if (c === ']') {
          this.state = 'osc';
          this.buf = '';
        } else if (c !== ESC) {
          this.state = 'ground';
        }
      } else if (c === '\\') {
        this.finish(out);
      } else {
        // aborted OSC; ESC starts a new sequence
        this.state = c === ']' ? 'osc' : 'ground';
        this.buf = '';
      }
    }
    return out;
  }

  private finish(out: OscToken[]): void {
    const sep = this.buf.indexOf(';');
    const idText = sep === -1 ? this.buf : this.buf.slice(0, sep);
    if (/^\d+$/.test(idText)) {
      out.push({ id: Number(idText), payload: sep === -1 ? '' : this.buf.slice(sep + 1) });
    }
    this.reset();
  }

  private reset(): void {
    this.state = 'ground';
    this.buf = '';
  }
}
