# GPUI parity with the old app

One row per case of the old end-to-end tests (`tests/e2e`). Status: `todo`, `pass`, `fixed`, `missing`, `cannot-check` (say why).
How: `app` (tried in the running app), `test` (Rust test), `code` (read only).

## agent-bar (owner A)

| Case | Status | How | Note |
|---|---|---|---|
| typing codex in a shell tab switches to the Codex bar, with working controls | fixed | app | Codex bar, attach, Rich Input (Thai, ctrl-g), changed files; status mark added. Tree: right-click or Alt+click pastes @path (Alt+click by code: the harness has no modifiers). Slim bar: other actions are in Commands |
| typing claude gives the Claude bar, which has /remote-control and no Codex chip | pass | app | /model /compact /clear /help /remote-control in the Commands menu; /remote-control sends |
| one-shot uses of an agent CLI do not switch the bar | pass | app | `claude --version`, `codex --version`: plain blocks, no bar |
| an agent in a background tab marks the tab and raises a notification | fixed | app | Background tab shows mark and unread dot, toast, bell badge and list; Mark all as read added |
| tab status marks: always present, never an error while a new tab starts, only spinners move | fixed | app+test | One shared mark (ui/status.rs); waiting and unknown no longer dropped. A new shell shows no error |

## agent-scrollbar (owner A)

| Case | Status | How | Note |
|---|---|---|---|
| an agent terminal has no scroll bar, on the main screen or the fullscreen one | pass | app | No scroll bar after 300 lines on the main screen, or on the alternate screen |

## agent-status (owner A)

| Case | Status | How | Note |
|---|---|---|---|
| structured events drive the tab, the attention center and the palette; plain output never asks for approval | fixed | app+test | Approval, waiting, finished, unknown (Esc) on tab, Agents column, palette and bell. State comes only from hooks, never from output (code) |
| pinned tabs stay at the left, are as wide as the others, show a filled pin instead of close and cannot be closed with the middle button | fixed | app+code | Filled pin added; pinned tab goes left, same width. Middle click is ignored on pinned tabs (by code: no middle click in the harness) |
| a shell tab goes starting, ready, running, ready; its tooltip says so in English and Thai | pass | app+test | Ready, Running, Ready and tooltip in English and Thai. Starting is too short for a shell screenshot; covered by the unit test |
| working spins without restarting, stops with reduced motion; two agents are independent; closing a tab mid-events is quiet; a reload keeps the truth | fixed | app+code | Spinner is one stepped clock; two agents independent; closing mid-events is quiet. Not checked: reduced motion (needs a system setting). The native app has no reload |
| a tab shows what the agent says it is working on, with the logo first and the status after the name | fixed | app | Topic or activity is the tab name, logo first, mark after. Agents column shows the topic, as before |
| the agent bar shows the model in use for Claude and Codex, keeps it, follows a change and hides it when unknown | pass | app+test | Claude model shown, followed on change, implausible name ignored, hidden when unknown. Codex model is core code, not driven in the app |

## agent (owner A)

| Case | Status | How | Note |
|---|---|---|---|
| agent session: native TUI, input, paste, composer, commands, approval prompt, exit and restart | pass | app+code | Agent tab: typing, Thai, multi-line Rich Input, commands, exit code, Restart. Arctri never writes on its own; resize and approval prompt by code |
| agents that are missing are shown as not installed, and the shell tabs keep working | pass | app | Missing agent is left out of the new-tab menu; Settings > Agents says Not installed with an install guide. Shell tabs work |
| resume opens the agent with its resume subcommand (agent installed as an npm-style .cmd shim) | pass | app | `--continue` (Claude) and `resume --last` (Codex) in the stand-in log. .cmd shim is Windows-only: not checked |

## alias-agent (owner A)

| Case | Status | How | Note |
|---|---|---|---|
| an alias of claude gets the agent bar and comes back through the same alias | pass | app | `claude-work` gets the bar; after relaunch it returns through the alias with one `--continue` |

## autocomplete (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| git completion: dropdown, navigation, Tab accepts, Esc dismisses, nothing is executed | todo | | |
| history suggestions and inline ghost text | todo | | |
| paths with spaces and Thai names are quoted for PowerShell | todo | | |
| WSL sessions get Linux commands and paths | todo | | |
| keys go straight to a running program, including Thai text | todo | | |

## background-daemon (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| closing the app leaves a running command alive, and opening it again shows the same terminal | todo | | |
| with no background process the app behaves as before: closing it ends the shell | todo | | |
| what the person sees after opening again: the live screen of the running command, still moving | todo | | |
| an idle shell comes back at its prompt with the command bar, and takes a command | todo | | |

## block-fold (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| a finished command is folded until clicked, and hovering it does not move anything | todo | | |
| opening the last block of a long history brings its output into view | todo | | |

## blocks (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| exit codes, status, collapse, copy and rerun | todo | | |
| keyboard navigation between blocks | todo | | |
| multi-line input, Thai text and long output | todo | | |
| interrupting a long-running command with Stop | todo | | |
| opens from the menu, runs commands and shows a full-screen program | todo | | |

## close-flash (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| a closed tab does not come back for a moment | todo | | |

## crash-recovery (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| after the renderer crashes, a terminal that was flooding output keeps working | todo | | |
| after the renderer is killed, the page reloads itself and the terminal takes commands | todo | | |
| a render error shows the fallback page, quitting then asks with the system dialog, and Reload brings the app back | todo | | |

## git-sync (owner B)

| Case | Status | How | Note |
|---|---|---|---|
| git sync: sees new commits without touching files, updates by fast-forward, follows a switch made elsewhere | pass | app | Fetch shows "Behind by 2" without touching files; Update is blocked while files are changed, then fast-forwards; a branch switched outside shows in the title bar. |

## hidden-terminals (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| a terminal in a background tab is not drawn, and is drawn again when shown | todo | | |

## long-prompt (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| the input stays usable when the prompt takes the whole pane width | todo | | |

## md-pdf-viewer (owner B)

| Case | Status | How | Note |
|---|---|---|---|
| Markdown opens rendered, edits live in split view and follows the file on disk | fixed | app | Math and Mermaid were shown as source; now drawn (RaTeX, mermaid-rs-renderer). Front matter, table, tasks, code, image, split edit, save, reload from disk and link all seen working. |
| PDF renders in the app, with selectable text, page jumps, zoom and search | pass | app | PDFKit: text selection, zoom, page box, search 1/2, reload on disk, error for a half-written file and recovery. |
| PDF assets are served over IPC and a Thai PDF is readable | pass | app | Thai PDF with an embedded font renders and selects. PDFKit needs no asset channel, so that part of the old case does not apply. |

## menubar (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| menu bar: menus switch on hover, File opens Settings and a new terminal, tabs sit on their own row | todo | | |

## pane-repaint (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| a quiet terminal keeps its text while another pane switches tabs | todo | | |

## perf-mac (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| idle cost: animations, frames and CPU of a window that is doing nothing | todo | | |
| tab cost: opening a tab, and switching between two | todo | | |

## quit-sound (owner A)

| Case | Status | How | Note |
|---|---|---|---|
| quitting with running work asks in the app: Cancel keeps it, Quit ends it | pass | app+code | Cmd+Q quits at once when idle and holds while `sleep 60` runs. The system prompt is not captured, so its text, Cancel/Quit and one-prompt-only are by code (platform/quit.rs) |
| settings: the sound switch and the test button | pass | app+code | Play button and switch for both sounds; the switch is saved. Audible output not checked |

## real-agents (owner A)

| Case | Status | How | Note |
|---|---|---|---|
| real agent TUI: ${menuName} | cannot-check | code | Needs the real CLIs and accounts, which testing must not use |
| real ${agent} typed in a WSL zsh tab: bar switches, first rows are not covered | cannot-check | code | WSL exists only on Windows, and needs the real CLI |

## recent-missing (owner B)

| Case | Status | How | Note |
|---|---|---|---|
| a recent project whose folder is gone opens no tab, says so, and leaves the list | fixed | app | Was a raw error and the entry stayed. Now a toast, no tab, entry removed; the other project still opens. |

## restore-cwd-colors (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| a new tab starts where the tab in front has cd-ed to, in the same workspace | todo | | |
| after a restart the agent tab comes back with its file panel | todo | | |
| every workspace has a colour of its own (${theme}) | todo | | |

## scroll-isolation (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| a hidden terminal never shows or catches events on its scrollbar | todo | | |

## sidebar (owner B)

| Case | Status | How | Note |
|---|---|---|---|
| sidebar: open from the start, with Files, Changes, Branches and History | fixed | app | Cmd+Shift+E was not bound. Panels, diff colours, branch switch and history diff seen working. |
| source control: stage a file, commit with a Thai message, publish, create a branch and push it | fixed | app | Added file status words, commit help line and result messages; Thai commit, publish, new branch and push checked with git. |
| file panel: dotfiles are listed; the right-click menu creates, renames and deletes | fixed | app | F2 renamed the tab instead of the file; a refused name now keeps the field open. Create, rename and delete checked on disk. |
| file panel: changes from elsewhere appear by themselves; several files can be copied, moved, dragged and deleted | fixed | app | Arrows and drag and drop were missing, Cmd+C was taken by the terminal binding. Copy, cut, drag, Alt-drag, delete of 2 and outside changes checked on disk. |

## smoke (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| starts, opens a shell tab and runs a command as a block | todo | | |

## spaces (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| workspaces: one row per folder, worktrees an AI makes appear as rows, and tabs follow the workspace | todo | | |
| right-click: a git workspace can make a worktree by branch name, close it without deleting, and open it again | todo | | |
| the same folder can be a workspace twice (Duplicate), and a worktree can be deleted from its menu | todo | | |
| settings: two alert sounds, each with its own Play and switch | todo | | |
| cd moves the workspace with the tab: its name, path and window title follow the folder, unless the name was typed | todo | | |
| the list: a folder opened twice reads "proj", "proj 2"; the empty area has its own menu; the keyboard and a double click work | todo | | |
| closing a workspace with a command running asks first | todo | | |
| the "+" lists the folders opened lately, every way of opening one is remembered, and a click opens one | todo | | |

## split-panes (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| dragging a tab to the right edge splits the window; both terminals stay visible and work | todo | | |
| Split Right from the palette opens a second terminal beside the first, and closing it closes the pane | todo | | |
| a pane can be zoomed and restored without stopping the other terminal | todo | | |
| a tab dropped on the bottom strip of the workspace spans the whole width, under both columns | todo | | |
| dropping a tab into the tab strip of another pane puts it at that place | todo | | |
| dropping on the line between two panes inserts a full-height pane there | todo | | |
| dragging into the middle of a pane says it joins the tabs there | todo | | |
| three panes made one after the other are the same width | todo | | |
| with two panes the right of the first, the line and the left of the second are one zone | todo | | |
| one compass in the pane the pointer is over, buttons on the window edges, nothing else drawn | todo | | |
| pointing at the right button of the compass splits to the right of that pane | todo | | |
| with one pane there are no buttons on the window\'s edges | todo | | |
| the left half of a pane splits it to the left, without aiming at its edge | todo | | |

## tab-isolation (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| a hidden tab never paints over the active one (agent running in tab 1, new shell in tab 2) | todo | | |

## tabs (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| several tabs: processes keep running in the background, rename, close ends the process | todo | | |
| WSL not installed: the app still works and says so | todo | | |
| the tab context menu duplicates and closes other tabs, and tabs have no pin button | todo | | |

## team-rows (owner A)

| Case | Status | How | Note |
|---|---|---|---|
| each subagent has a row with its state, and one that asks makes the tab ask | pass | app | Two member rows, one Needs approval: Bash, tab and Agents column ask, 0/1 tasks |

## thai-settings-security (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| Thai text in the editor: composition does not trigger actions, commit and history work | todo | | |
| an Enter that belongs to an input method runs nothing | todo | | |
| settings: Thai UI, light theme and persistence across restarts | todo | | |
| electron security: isolation, no node in the page, validated IPC, no navigation away | todo | | |

## update (owner C)

| Case | Status | How | Note |
|---|---|---|---|

## welcome (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| without saved tabs the app opens on the welcome page, not a terminal | todo | | |

## workspace-restore (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| a workspace comes back after the app is closed: its split and the folders of its terminals | todo | | |

## zsh-typing (owner C)

| Case | Status | How | Note |
|---|---|---|---|
| a zsh tab (WSL) accepts typing: the prompt leaves room for the input | todo | | |
