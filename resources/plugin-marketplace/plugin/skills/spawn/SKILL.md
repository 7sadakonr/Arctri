---
name: spawn
description: Hand a read-only task (review, research, find something) to another agent in a pane beside you, on the same files. Use /arctri:spawn followed by the task.
disable-model-invocation: true
---

# /arctri:spawn: hand a read-only task to another agent

The person typed `/arctri:spawn` followed by the task. Use their words after the command as the task.

1. `arctri spawn "TASK"` (add `--agent codex` or `--agent antigravity` only if they named one). It starts an agent in a pane beside yours, on the same files, and prints its id. It is for reading, reviewing and research: if the task edits files, use `arctri spawn "TASK" --worktree` instead (see `/arctri:worktree`).
2. For several independent tasks, start them all first, then wait for each.
3. `arctri wait ID` until it stops, then `arctri read ID 200` and tell the person what it found, in your own words.
4. `arctri close ID` for each agent when you are done with it.

Outside an Arctri tab the `arctri` command is missing: say so and stop.
