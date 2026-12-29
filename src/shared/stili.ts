/** A git worktree stili made for a card or a step (`<repo>/.stili/worktrees/<id>`). stili owns it: it commits, merges and opens PRs itself. */
export const isStiliWorktree = (path: string): boolean => /[\\/]\.stili[\\/]worktrees[\\/][^\\/]+[\\/]?$/.test(path);
