# /arctri:help: what Arctri gives you

The person typed `/arctri:help`. Answer in their language, briefly, as a short list. Do not run anything.

Tell them:

**Slash commands** (type them here)
- `/arctri:spawn TASK`: another agent reads, reviews or researches in a pane beside you, on the same files.
- `/arctri:worktree TASK`: another agent edits code in its own git worktree and branch, so its files and yours cannot clash.
- `/arctri:merge [ID]`: bring the work of such an agent back into its base branch.
- `/arctri:help`: this list.

**What happens by itself:** Arctri shows a coloured dot for every agent (working, needs you, finished), the Agents list in the left column groups them by state and workspace, and a teammate or subagent of a Claude Code agent shows under its agent (click it to read what it did, live).

**What you can ask an agent to do on its own:** say what it is doing (`arctri status working "running the tests"`, `blocked`, `done`), send a desktop notification (`arctri notify "Title" "detail"`), and hand work to other agents (`arctri spawn`, `arctri wait`, `arctri read`, `arctri merge`; the full list is `arctri --help`).

The slash commands come with Arctri: they load in every `claude` you start in an Arctri tab, and need no installation. If they are not in the menu, `claude` was not started in an Arctri tab (or under an alias that skips Arctri's wrapper).
