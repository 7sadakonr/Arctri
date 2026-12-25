---
name: worktree
description: Hand a coding task to another agent in its own git worktree and branch, so its files and yours cannot clash. Use /arctri:worktree followed by the task.
disable-model-invocation: true
---

# /arctri:worktree: hand a coding task to an agent in its own git worktree

The person typed `/arctri:worktree` followed by the task. Use their words after the command as the task.

1. `arctri spawn "TASK" --worktree --name SHORT_NAME` (add `--base BRANCH` to branch from something other than your current branch, `--agent codex` only if they named one). The agent gets a separate worktree and branch, so its files and yours cannot clash. It prints the id.
2. For several independent tasks, start them all first, then wait for each.
3. `arctri wait ID` until it stops. Then `arctri worktree ID` (its state, commits ahead, changed files) and `arctri diff ID` (what it changed).
4. Tell the person what changed. Do not merge unless they asked: `/arctri:merge` does that.

Outside an Arctri tab the `arctri` command is missing: say so and stop.
