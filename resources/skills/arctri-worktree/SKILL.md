---
name: arctri-worktree
description: Hand a coding task to another agent in its own git worktree and branch, so its files and yours cannot clash. Use /arctri-worktree followed by the task.
---

<!-- Installed by "arctri skill setup". Remove it with "arctri skill remove". -->

Run `arctri __internal skill worktree` and follow the guide it prints, with what the person typed after the command (`$ARGUMENTS`) as the task.

If the command is not found, you are not in an Arctri tab: say so and stop.
