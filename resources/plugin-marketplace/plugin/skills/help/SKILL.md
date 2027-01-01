---
name: help
description: Show what Arctri gives you: the slash commands (/arctri:spawn, /arctri:worktree, /arctri:merge), the status dots and the commands an agent can run. Use /arctri:help.
disable-model-invocation: true
---

# /arctri:help: what Arctri gives you

The person typed `/arctri:help`. Answer in their language, briefly, as a short list. Do not run anything.

Tell them:

**Slash commands** (type them here)
- `/arctri:spawn TASK`: another agent reads, reviews or researches in a pane beside you, on the same files.
- `/arctri:worktree TASK`: another agent edits code in its own git worktree and branch, so its files and yours cannot clash.
- `/arctri:merge [ID]`: bring the work of such an agent back into its base branch.
- `/arctri:help`: this list.

**What happens by itself:** Arctri shows a coloured dot for every agent (working, needs you, finished), the Agents list in the left column groups them by state and workspace, and each teammate or subagent of a Claude Code agent shows under its agent with its own state and what it is doing (click it to read what it did, live), with the team's task count above them. A teammate that needs approval notifies the person by name.

**Check before a task is done:** Settings can hold a command per project (such as `npm test`) that a teammate's task must pass before it is completed.

**What you can ask an agent to do on its own:** say what it is doing (`arctri status working "running the tests"`, `blocked`, `done`), send a desktop notification (`arctri notify "Title" "detail"`), and hand work to other agents (`arctri spawn`, `arctri wait`, `arctri read`, `arctri merge`; the full list is `arctri --help`).

The slash commands come with Arctri as a Claude Code plugin (arctri@arctri) that the app installs for you; see `/plugin`. Settings has a switch to remove it. If they are not in the menu, Claude Code was not found when Arctri started: open Arctri again once `claude` works in a terminal.
