import type { Terminal } from '@xterm/xterm';

type Position = [number, number] | undefined;

/** The part of xterm's `RenderService` (6.0) that this reaches into. */
export interface SelectionRenderer {
  _isPaused: boolean;
  _needsSelectionRefresh: boolean;
  _needsFullRefresh: boolean;
  _selectionState: { start: Position; end: Position; columnSelectMode: boolean };
  handleSelectionChanged(start: Position, end: Position, columnSelectMode: boolean): void;
}

/**
 * xterm stops drawing a terminal that is off screen, except for selection changes: those reach the renderer anyway,
 * about once a second while output scrolls, and the DOM renderer answers by replacing every row. In WebKit the rows
 * replaced inside a `content-visibility: hidden` box are not freed, so hidden terminals (which give up WebGL after a
 * minute) grew the page by megabytes a second. While paused, the change is only noted; xterm applies it, as it does
 * everything else it skipped, when the terminal is shown again.
 */
export function deferSelectionWhilePaused(service: SelectionRenderer): void {
  const draw = service.handleSelectionChanged.bind(service);
  service.handleSelectionChanged = (start, end, columnSelectMode) => {
    if (!service._isPaused) return draw(start, end, columnSelectMode);
    service._selectionState = { start, end, columnSelectMode };
    service._needsSelectionRefresh = true;
    service._needsFullRefresh = true;
  };
}

/** For a terminal that has been opened. Does nothing if xterm no longer looks as expected. */
export function pauseSelectionWithRendering(term: Terminal): void {
  const service = (term as unknown as { _core?: { _renderService?: SelectionRenderer } })._core?._renderService;
  if (typeof service?._isPaused !== 'boolean' || typeof service.handleSelectionChanged !== 'function') {
    console.warn('[terminal] hidden terminals may still redraw their selection: xterm changed inside');
    return;
  }
  deferSelectionWhilePaused(service);
}
