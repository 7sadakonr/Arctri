# Changelog

## 0.7.0-beta

- **Agents.** Each teammate and subagent of a Claude Code agent has its own row with a state dot and what it is doing, under the team's task count. A teammate that asks for approval makes the tab ask and is named in the notification, and the tab is finished when the whole team is. Fixed: a teammate showed twice.
- **Agents.** Claude is told at the start of a session that it runs in Arctri and how to share work. Settings can hold a check per project (such as `npm test`) that a teammate's task must pass before it is completed.
- **Left column.** Drag the line between Workspaces and Agents to share the height (double-click puts it back), or click the Agents heading to fold the list. The workspaces always keep some room.
- **stili (macOS, Linux).** A card of the local stili board that is working or waiting for you is one row of the Agents list, marked with its key; steps and subagents are read on the board or on hover. Start a worker from a workspace's menu or the command palette. Arctri does not merge or delete stili's own worktrees.
- **Worktrees.** Merge in a worktree's menu now merges and removes it at once, without an agent; the agent is asked only when there is a conflict. Uncommitted changes on the branch being merged into stop the merge.
- **Worktrees.** A worktree that an agent opened is merged and removed by itself when its agent finishes. This is on by default and can be switched off in Settings.
- **Agents list.** Agents are grouped by state, then by workspace, with a worktree under the workspace it was made from. A folded folder stays folded when its agent changes state. Agent rows are named after the session.
- **Agents list.** The working clock counts the whole turn; an approval or a question no longer restarts it.
- **Agents.** Click a teammate or subagent row to read its transcript live.
- **Agents.** Fixed: Claude Code no longer shows as finished while a background subagent is still running. Teammate and subagent rows are cleared when the team or the agent is gone.
- **Split panes.** The focused pane has a frame.
- **Terminal.** Fixed: after a split, or with a long prompt, the terminal could stay very narrow and wrap the output of every command there. Commands now use the full width of the pane.
- **Files.** Fixed: Mermaid diagrams in Markdown no longer blink back to loading when the viewer redraws.
- **macOS.** Install Arctri also adds Arctri's commands to Claude Code, Codex and Antigravity where it finds them, and shows which ones got them.
- **macOS.** Install Arctri always shows its own version, never an old one, if its details file cannot be read.
- **Installers.** The app is packaged with only its built files, not the whole project folder.
- **Terminal.** Only one block is open at a time: opening a block folds the one that was open.
- **Agents.** An agent can tell Arctri what it is doing: the `agent_report_status` tool (working, blocked, done, with a one-line message shown under its name) and the same report as an escape sequence (OSC 7501) for CLIs that cannot use MCP. A `notify` tool raises a desktop notification when you are not looking at its tab.
- **Agents.** An `arctri` command is on the PATH of every tab (`arctri status`, `notify`, `agents`, `spawn`, `wait`, `read`, `whoami`; `arctri --help`). Claude Code gets the `/arctri:spawn`, `/arctri:worktree`, `/arctri:merge` and `/arctri:help` commands from a plugin that Arctri loads into every `claude` it starts in a tab (nothing is installed in `~/.claude`); `arctri spawn --worktree`, `merge`, `diff` and `discard` hand coding work to an agent in its own git worktree.
- **Agents.** Teammates of a Claude Code agent team, and the subagents it is running, show under their lead in the Agents list.
- **Agents.** The `/arctri:...` commands carry their instructions themselves, so Claude Code answers in one step instead of first running a command and waiting for approval.
- **Agents.** Arctri's commands are installed globally in the agents found on the computer (a plugin for Claude Code, `arctri-…` skills for Codex and Antigravity) and installed again whenever a skill text changes, even at the same app version. Settings has one switch and shows each agent's state.

## 0.6.3-beta

- **stili (macOS, Linux).** The left column shows the cards, steps and agents of the local stili board for the projects open as workspaces; a card opens its worker tab or worktree.
- **stili.** Start a worker from a workspace's menu or the command palette. `stili work` tabs get the agent bar and come back as `stili work` after a restart. stili's own worktrees cannot be merged or deleted from Arctri.
- **Agents.** Fixed: Claude Code no longer shows as finished while a background subagent is still running.
- **macOS.** Install Arctri always shows its own version, never an old one, if its details file cannot be read.
- **macOS.** Running from source: shells no longer fail to open with `posix_spawnp failed` after `npm ci`; `npm run dev`, `preview`, `test:e2e` and `test:integration` make node-pty's helper executable first.

## 0.6.2-beta

- **Workspaces.** Fixed: a workspace could stay blank while its agent was running. Clicking the agent in the list, or the workspace, now shows its tab.

## 0.6.1-beta

- **macOS.** The installer now comes as a `.dmg`: open it and double-click Install Arctri.

## 0.6.0-beta

- **Agents.** Antigravity CLI (`agy`) works like Claude Code and Codex: agent bar, status, topic, attachments and starting other agents.
- **Files.** Markdown opens rendered (preview, split or source) with tables, code highlighting, math and Mermaid diagrams. PDFs open in the app with search, zoom, rotate and selectable text.
- **Blocks.** A finished command folds to one line showing its exit code, line count and time; click it to see the output.
- **Blocks.** Moving the pointer over a block no longer makes it jump.
- **Split panes.** Fixed: a pane could go black or lose most of its text when another terminal redrew, for example after switching tabs beside a running dev server.
- **Tabs.** A new tab or split starts in the folder the tab in front has `cd`-ed to, and stays in the same workspace.
- **Workspaces.** Each workspace has its own colour. After a restart, agent tabs bring their file panel back.
- **macOS.** A double-click installer, Install Arctri.

## 0.5.0-beta

- **Agents.** Claude Code or Codex started through a zsh or bash alias (for example one with its own account or API) now gets the agent bar and status, and comes back through the same alias after a restart.
- **Agents.** Terminals that run an agent no longer have a scroll bar; the mouse wheel scrolls as before.
- **Workspaces.** A column at the left lists workspaces, one per project folder; each has its own tabs, panes, right-hand panel, title bar and window title, and the same folder can be a workspace twice (Duplicate). Closing the last tab leaves the workspace with a button to open a terminal.
- **Worktrees.** Right-click a git workspace for New worktree (asks for a branch name), Open worktree (every checkout of the repository) and Close (the files and branch stay); Delete worktree removes them. Worktrees show under their workspace, and their menu has Merge into the branch they started from: the worktree's agent commits, settles conflicts and merges, then the worktree is removed.
- **Agents.** The column lists every running agent by state (working, blocked, done, idle, unknown). A pop-up in the app tells you when an agent needs you or finishes, and clicking it goes there. Settings has two alert sounds, each with its own Play and switch.
- **Workspaces remember.** Each workspace's tabs, split panes and file tabs are saved as you work and come back the next time Arctri opens, every terminal in the folder it was in. If agents or commands were running, Arctri asks once before starting them again (agents continue their last conversation). A workspace you close can be brought back with Reopen Closed Workspace (the last 10 are kept).
- **Agents start agents.** Claude Code and Codex started in Arctri can hand work to other agents over a local MCP server: in a pane beside them (read, wait, send, close) or in a git worktree of their own (merge when done).

## 0.4.3-beta

- **Autocomplete.** The grey text after the caret now comes from the best earlier command (by folder, frequency and recency, not just the newest), and falls back to the best suggestion that extends what you typed, such as `cd Des` -> `cd Desktop/`.
- **Attachments.** Clicking an attachment chip opens a preview (images) or the file in its default app; a failed removal from the agent's message now says so.
- **Agents.** The terminal main screen option for Claude Code and Codex is now off by default, so the input box stays at the bottom and the mouse wheel scrolls inside the agent; turning it on gives the terminal's own scrollback. Existing settings are migrated once.
- **Toolbar.** The agent bar has a More actions menu, and double-clicking the path button opens the folder.

## 0.4.2-beta

- **Alerts.** Arctri plays its own sound when an agent finishes or needs you and its tab is not in front: a soft pair of notes for a finished turn, a repeated note for an approval,
  a question or an error. Several tabs finishing together make one sound. Settings has a switch (on by default) and a Test button; while it is on, the system notification stays silent.
- **Quitting.** Closing the window or quitting while tabs run work now asks inside the app and lists those tabs; Cancel leaves them running. The system dialog is only used if the page cannot show the prompt.
- **Agents.** New Claude Code and Codex tabs stay on the terminal's main screen, so the scrollbar and mouse wheel scroll back (Settings > turn it off to use the fullscreen screen).
- **Terminal.** A cursor style setting (bar, block, underline). The command bar draws the shell's own prompt cell for cell, including a right-hand part such as Powerlevel10k's closing corner, and a bundled Nerd Font symbols font fills in prompt icons.
- **Diagnostics.** `ARCTRI_DEBUG_PTY=<file>` records every PTY spawn, resize and chunk of output, so a layout problem can be replayed.

## 0.4.1-beta

- **Editor.** The Edit menu (copy, cut, paste, select all) acts on the file editor that has focus instead of falling through to the terminal, and the caret
  in it is now easy to see. A middle click on a file in the explorer opens it. A click on the command bar puts the caret in the input, and a long prompt wraps onto its own line instead of squeezing the input.
- **Projects.** Opening a recent project whose folder was moved or deleted no longer opens a tab that dies at once with "code 1" and no reason: no tab is opened, the message
  names the folder, and the entry is removed from the recent projects. The log gets `folder missing` / `folder not accessible`, and the line written when a shell exits now says how long it lived,
  where it started and whether the tab was being closed.
- **CI.** The macOS jobs of CI and of the release workflow run on `macos-15`; GitHub no longer provides `macos-14`.

## 0.4.0-beta

- **Split panes.** The window is a grid. Drag any tab (terminal, file or diff) onto the left, right, top or bottom edge of a pane to split there,
  or into another pane's tab strip to move it, or onto a strip along the edge of the whole window to get a pane across the full width or height (for instance under two side-by-side panes); dividers resize panes (double-click to even them out) and a pane can be zoomed. View > Split Right / Split Down /
  Focus Next Pane / Zoom Pane do the same from the keyboard or the palette. Several terminals can be on screen and running at once. Files and diffs open in a pane
  beside the terminal as before, and unsaved edits survive moving a file between panes.
  While dragging, one highlight shows the area the tab would get and says what dropping does (split, insert, or join as a tab); dropping on the edge of the window splits across the whole window, and dropping on the line between two panes inserts a full-height pane there. New panes get an equal share (halves, thirds, quarters), and the drop zones that would give the same layout are one zone. While dragging, a small compass of round buttons appears in the pane under the pointer (sides split, the middle joins as a tab), and lines on the window's edges split across the whole window; point at one, or just drag into the left, right, top or bottom half of a pane (a pane too small to split joins the tabs instead).
- **Attachments.** Ctrl+V or Alt+V of an image (the agent pastes it itself), files copied in the file manager, dropped files and the paperclip now show a preview chip
  (thumbnail for images) in the agent bar. The chips follow the agent's message box: delete the attachment there, or send the message, and the chip goes.
- **Shortcuts on other keyboard layouts.** Ctrl/Alt/Cmd chords of the terminal (paste, copy, the agent's image paste) follow the physical key, so Ctrl+V and Alt+V work on a Thai layout.
- **Redesign.** Monochrome colour tokens for the dark and light themes, matching window and title bar colours, and a new app icon and mark.

## 0.3.4-beta

- **Updates.** Arctri checks GitHub Releases for a newer version (Help > Check for Updates, Settings > Updates, and automatically). On Windows the update is
  downloaded in the app and installed on **Restart to update**; if tabs are running work you are asked first and nothing is closed unattended. macOS shows the
  release link (the app is not signed or notarized). Betas and final releases are told apart by the prerelease flag of the GitHub release (the metadata is always `latest.yml`). Versions up to 0.3.3-beta have no updater and need one manual install.
- **Releases.** The workflow now publishes updater metadata and blockmaps, checks that the tag equals the package version and that no release exists for it,
  verifies metadata against the files, and pins its actions. A pass of the Windows integration suite only on retry is flagged on the CI run.
- **Tests.** CI installs the build, offers it the next version from a loopback feed and checks the upgrade, a missing feed and a damaged installer (`scripts/smoke-update.mjs`).
- **Sessions.** A crashed PTY worker now fails the tab with a clear message, finishes its running command, keeps the output already received and ends the
  shell it had started (before, that shell kept running unseen). Closing everything that runs out of time ends what is left before the app exits. Quitting asks
  first, before any session is closed, so Cancel really leaves them running. A crashed page is reloaded and the terminals keep running. Memory held for closed
  tabs and for a window that is gone is bounded. The PTY lifecycle is now in the log.
- **Environment.** The welcome page shows the shells, WSL state and agent CLIs found, whether each is usable, and how to get what is missing; start-up errors say how to
  recover. **Settings > Copy recent log** gives a masked log for bug reports; logs mask home paths and token-shaped strings. Issue template and troubleshooting guide added.
- **Busy tabs.** Command Prompt and other tabs without blocks now count as busy while a program runs in them, so closing or updating asks first.
- **Signing.** Windows (Azure Artifact Signing) and macOS (Developer ID, notarization) builds and their verification are wired behind `SIGN_WINDOWS` / `SIGN_MACOS`, off until credentials exist. Installers remain unsigned.
- **CI.** Integration tests run one file per process; a file that passes only on retry is reported as a flake and fails main unless quarantined with a reason.
- **Docs.** Baseline method and bug inventory, compatibility matrix with untested combinations marked, and a go/no-go checklist (kept in the maintainer's notes; the user-facing parts are in the README).
- **Data.** Before a newer version migrates an existing database, a copy is kept as `arctri.db.bak-v<n>` (two newest).

## 0.3.3-beta

- **Terminal.** Fixes garbled text after switching tabs: the terminal is repainted once the layout has settled and after a WebGL context loss.

## 0.3.2-beta

- **Git sync.** Branches and Changes share one sync status (ahead / behind) per repository, fed by an automatic fetch (deduplicated across tabs). An **Update Branch**
  dialog does a safe fast-forward, and Arctri checks the branch before an agent starts work. Changes made to the repository outside Arctri are detected.
- **Live tab names.** A tab is named after the tool the agent is running; the model is read at SessionStart, follows `/model`, and is refreshed after tool calls.
- **Notifications.** The title says what happened (agent and state); the body shows the project folder instead of the session name.
- **Terminal.** Cascadia Mono with no negative letter spacing, and the glyph atlas is rebuilt when WebGL is re-enabled.

## 0.3.1-beta

- **Files panel.** Dotfiles are shown (dimmed), with a right-click menu, multi-select, cut / copy / paste, drag and drop and live updates when files change on disk.
- **Tabs.** Pin and unpin moved into a right-click menu, together with duplicate, close others and more.
- **Fonts.** Roboto for the app, Roboto Mono for code and one Thai face; Thai Backspace fixes.
- **macOS menus.** File, Edit, View, Terminal and Help live in the system menu bar.

## 0.3.0-beta

- **Model in the agent bar.** The bar under an agent's terminal names the model the session is really using, for Claude Code and Codex, and follows `/model`
  switches. The hook script reads only the model's name from the agent's own session files (Claude's transcript at session start and at the end of a turn;
  Codex's rollout of the thread at the end of a turn) and nothing else leaves it; the chip stays hidden until a model is known. Limits: Windows-native agents and
  shells other than bash/zsh have no hooks (no chip); Codex shows it after its first finished turn.
- The green "Enable Codex notifications" button is gone from the Codex bar.
- **Agent status you can trust.** Tab marks, the tooltip, the command palette and the attention bell (bell icon in the tab bar) show one status, from
  hook / notify events and the process only; output text is never read. Looking at a tab only clears its unread marker: a question or an approval
  still reads Waiting / Approval, and stays in the bell until the agent moves on. Ordinary typing no longer dismisses a pending approval; only
  Esc / Ctrl+C (the CLI sends no event then) makes it Unknown, with the reason in the tooltip. Codex reports only the end of a turn, so after you press
  Enter on a finished turn its mark becomes Unknown ("a new turn may have started") until the next turn-complete. A failed or non-zero exit is unread news.
  The bell badge counts each unresolved item once and unread news only until it is seen. OS notifications are decided per event (state + when it began)
  instead of one per tab every 10 s, so an approval right after a finished turn is announced. Hook event files are read in bounded passes
  (at most 25 per pass) and a tab never keeps two watchers.
  Known limits: Windows-native agents and agents in shells other than bash/zsh have no hooks and show "Status tracking unavailable" with the reason;
  Codex has no working / approval events; a "No" answered on a Claude permission prompt stays Approval until Claude's next hook event; macOS is untested here.
- **macOS (Apple Silicon and Intel).** Arctri finds the shells of the Mac (zsh, bash, Homebrew bash), opens the login shell by
  default and gives it the same command blocks, completion, Files/Changes/Branches/History and agent support as on Windows.
  The window uses the traffic lights, a menu in the system menu bar for Cmd+Q / Cmd+H / Edit, and Cmd shortcuts (Cmd+T, Cmd+W,
  Cmd+1…9, Cmd+, and zoom, Cmd+C / Cmd+V). The `.dmg` and `.zip` are ad-hoc signed and not notarized.
- Releases: a `Release` workflow builds the Windows installer and the macOS dmg/zip for a `v*` tag and attaches them to a GitHub Release.
- New environment kind `local` (the machine itself, POSIX paths) next to `windows` and `wsl`; recent projects and saved tabs keep working.

## 0.2.0-beta

- **Menu bar** (File, Edit, View, Terminal, Help) in the title bar, with the current folder in the middle and the git branch
  next to the window buttons. The tab row sits below it. Open Folder, Open Recent, Clone, Settings, zoom (Ctrl+= / Ctrl+- /
  Ctrl+0), theme and a shortcuts list are all reachable from the menus.
- **Sidebar, open by default**, with four views: Files, Changes (click a file for its diff), Branches (click one to run
  `git switch` in the terminal) and History (commits of the branch; a file of a commit opens as a diff of that commit).
- Command blocks only: the Native prompt and Classic modes are gone, and shells that cannot show blocks (Command Prompt,
  Git Bash) are no longer offered. Blocks now look like the terminal: full-width rows headed by the shell's own prompt and
  command, failures in red, newest at the bottom, and a fold button only for long output. The command editor shows the
  shell's real prompt.
- **New tab menu** follows Windows Terminal: its profiles in its order, and a "Terminal" entry that opens its default
  profile. WSL distributions appear once each (zsh when you use it, bash otherwise) with explicit zsh and bash entries below.
- The app opens on the welcome page; tabs from the last session are listed under Recent instead of being reopened. Open
  Project and Recent open in the same shell as "Terminal".
- WSL is remembered between runs and a failed probe no longer makes distributions disappear.
- Git queries for a repository on a Windows drive (`/mnt/d/...`) go through git for Windows, which is much faster than git
  inside WSL for big repositories.
- AI agents are no longer started from the new tab menu; type the agent's command in a terminal.

## 0.1.3-beta

- Multi-tab file viewer on the left side of the terminal: several files open at once, image preview, word wrap,
  maximize, and a resizable width.
- CI fixes: installer smoke test, cleanup test and publishing behaviour.

## 0.1.2

- New welcome page when no tab is open: New Terminal, Open Project, Clone Repository and the five most recent projects
  (Ctrl+1 to Ctrl+5). Arctri no longer opens a terminal by itself at start; tabs from the last session are still restored.
- Files can be opened beside the terminal: clicking a file in the file panel opens it (editable, Ctrl+S saves), clicking a
  changed file in the changes list shows what changed against HEAD. Alt+click still inserts the path into the message.
- Fixed a closed tab flashing back for a moment as "The process ended (code 1)".

## 0.1.1

- Fixed the WSL file panel so an unreadable folder is reported with a retry action instead of appearing empty.
- Fixed agent terminal content remaining visible over a newly created tab.

## 0.1.0 (MVP 1)

First release. Windows 10 22H2 and Windows 11, x64.

- Real PTY terminal (xterm.js + node-pty on ConPTY): Windows PowerShell 5.1, PowerShell 7, Command Prompt, and
  WSL2 bash/zsh in any installed distribution. Tabs, rename, reorder, resize, scrollback, copy/paste, full-screen programs.
- Command blocks for PowerShell, bash and zsh through OSC 133 shell integration, with exit code, duration,
  working directory, shell, copy/rerun/collapse and keyboard navigation. Falls back to a classic terminal when the
  integration is not available.
- Autocomplete in the block editor: history, commands, files and folders, git subcommands and branches, npm/pnpm
  scripts; per environment (Windows or WSL). Suggestions are never run automatically.
- Codex CLI and Claude Code launchers for Windows and WSL with capability-based toolbar.
- Thai and English interface; Thai input in the editor, in terminals and in agent sessions.
- Local-only storage: preferences (electron-store) and command history (SQLite).

See `docs/RELEASE.md` for known limitations.
