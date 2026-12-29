/**
 * How many columns block mode asks the shell for: what the pane holds (16px of room on each side, and a hair), less the columns the HTML
 * prompt was found to overflow by. That correction never takes more than half of the room: a prompt too wide to fit whatever the shell
 * does (a long path on the left) would otherwise ratchet the terminal down to a sliver, and every command after it would wrap there.
 */
export function promptColumns(paneWidth: number, cellWidth: number, overflowCols: number): number {
  if (cellWidth <= 0) return Infinity;
  const room = Math.floor((paneWidth - 32 - 2) / cellWidth);
  return Math.max(Math.ceil(room / 2), room - overflowCols);
}
