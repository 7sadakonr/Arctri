---
name: merge
description: Merge the worktree of an agent you started back into its base branch. Use /arctri:merge, optionally followed by the agent id.
disable-model-invocation: true
---

# /arctri:merge: bring the work of a worktree agent back

The person typed `/arctri:merge`, perhaps followed by an id. Use that id; with none, take the worktree of the agent you started last (`arctri worktrees` lists them).

1. `arctri worktree ID` and `arctri diff ID`: check it is finished and has no uncommitted work.
2. `arctri merge ID`. It merges the worktree into the branch it started from (no fast-forward) and removes it. It refuses when there is uncommitted work and stops on conflicts.
3. If it says there is uncommitted work, ask the agent to commit (`arctri send ID "commit everything"`, then `arctri wait ID`) and try again. On a conflict, tell the person what conflicts: do not resolve it without asking.
4. Say what was merged. `arctri discard ID` only if the person asked to throw the work away.

Outside an Arctri tab the `arctri` command is missing: say so and stop.
