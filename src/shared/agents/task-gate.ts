/**
 * The folder of `gates` whose check applies in `dir`: `dir` itself, a folder it is inside, or a project whose worktrees
 * (`<project>.worktrees/...`) it is inside. The nearest one wins.
 */
export function gateFolder(gates: Record<string, string>, dir: string): string | undefined {
  return Object.keys(gates)
    .filter((k) => dir === k || ['/', '\\', '.worktrees/', '.worktrees\\'].some((sep) => dir.startsWith(`${k.replace(/[\\/]+$/, '')}${sep}`)))
    .sort((a, b) => b.length - a.length)[0];
}
