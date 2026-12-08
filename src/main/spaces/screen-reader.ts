/**
 * Asks the page for the text an agent's terminal shows (it has the screen; the main process has only the byte stream).
 * An agent that reads another agent gets what the person would see.
 */
export class ScreenReader {
  private next = 1;
  private pending = new Map<number, { resolve: (text: string | undefined) => void; timer: ReturnType<typeof setTimeout> }>();

  constructor(private readonly send: (channel: string, payload: unknown) => void, private readonly timeoutMs = 3000) {}

  request(sessionId: string, lines: number): Promise<string | undefined> {
    const requestId = this.next++;
    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        this.pending.delete(requestId);
        resolve(undefined);
      }, this.timeoutMs);
      this.pending.set(requestId, { resolve, timer });
      this.send('screen:request', { requestId, sessionId, lines });
    });
  }

  /** The page's answer; `null` means it has no screen for that session. */
  reply(requestId: number, text: string | null): void {
    const p = this.pending.get(requestId);
    if (!p) return;
    clearTimeout(p.timer);
    this.pending.delete(requestId);
    p.resolve(text ?? undefined);
  }
}
