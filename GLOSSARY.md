# Glossary

**Workspace**: One row in the left column (the list is headed "Workspaces"), and one folder. Like a group of browser tabs, it is separate from the others: its own tabs and panes, its own right-hand panel (Files, Changes, Branches, History, and whether it is open), the title bar and the window title. A new tab starts in the folder of the tab in front (it follows `cd`) and stays in this workspace; with no tab it starts in the workspace's folder. Each row has its own colour, which comes from its folder. What the row, the title bar and the window title show follows the folder the tab in front is in now (`cd src` makes the row `src`), with its branch and path; a name typed with Rename stays, and so does a worktree's. Two rows that would read the same get a number ("proj", "proj 2"). The "+" lists the folders opened lately (every way of opening or closing a workspace is remembered) and Open a folder…; right-click on the empty part of the list for New workspace, the same recent folders, Hide this column and Settings; double-click or F2 renames, the arrows move between rows, and closing a workspace with work running in it asks first. Closing its last tab leaves the workspace in place with a button to open a terminal. After a restart the workspaces come back with no tabs. Opening a folder (the "new" button, or the first tab in it) adds one. The code calls it a `Space`.

**Worktree workspace**: A workspace that is a git worktree on its own branch (`arctri/<name>`), kept next to its project as `<project>.worktrees/<name>`. An agent makes one through the Spaces MCP server to work in a copy that cannot clash with the files of others. It appears in the list like any other workspace. Right-click it for "Merge into <branch>": its agent commits, merges into the branch it started from (not necessarily `main`) and the workspace is removed. The code says `kind: 'worktree'`; a folder is `kind: 'project'`.

**Slot**: A small number that is free within a repository and given to a worktree workspace. It decides the workspace's port (`PORT = 3000 + slot × 10`) and goes to its terminals as `ARCTRI_SPACE_SLOT`, with the name as `ARCTRI_SPACE`, so dev servers in two worktrees do not collide.

**Agent-made workspace**: A worktree workspace an agent opened. It branches from the opener's branch and is managed only by the agent that opened it. They share a ceiling per repository (default 8) with agent tabs opened with `isolate: false`.

**Agents list**: The lower part of the left column: every running agent in every workspace, most urgent first (needs approval, waiting, finished and unread, working, ready).

**Pane layout** (code: `Workspace.tsx`): how tabs and panes are arranged inside a workspace. Not a workspace itself.

**Spawned agent**: An agent another agent started with `agent_spawn`. It runs in a pane beside the one that started it, in the same workspace and folder (no copy of the files). The agent that started it can wait for it, read its screen, send it more work and close it. It cannot start agents itself.

**stili card**: One task on the stili board, shown with its key (such as `ARC-1`), steps and agents in the stili section of the left column (macOS and Linux). Arctri only reads it. A card and its steps may have git worktrees under `<project>/.stili/worktrees/`, which stili merges and removes itself.

**stili worker tab**: A terminal running `stili work`, in which stili opens Claude Code to work on cards. It gets the agent bar like any Claude Code tab, is marked `stili` in the Agents list, and after a restart is started with `stili work` again, not as plain `claude`.
