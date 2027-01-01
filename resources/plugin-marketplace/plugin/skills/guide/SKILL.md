---
name: guide
description: Use when you run inside Arctri (the ARCTRI_SESSION environment variable is set) and want the person to see what you are doing, to be told when you are blocked or finished, or to hand work to another agent.
---

# Working inside Arctri

Arctri is the terminal app you run in. It shows a coloured dot for every agent (working, needs the person, finished) and can notify the person. Most of this happens by itself through hooks. You act only in the cases below, with the `arctri` command (or the same tools of the `arctri` MCP server, when you have it).

Start with `arctri whoami`: it says which tab, workspace and folder you are in. If it says the command is not found, use the tools of the `arctri` MCP server instead (the same names: `agent_report_status`, `notify`, ...); if it says this is not an Arctri tab, you are not in one.

## Say what you are doing: `arctri status STATE [MESSAGE]`

| state | when |
| --- | --- |
| `working` | you start or resume a task that takes a while: `arctri status working "running the tests"` |
| `blocked` | you cannot go on without the person: a question, an approval, a decision. Arctri notifies them |
| `done` | the task is finished. Arctri notifies them |
| `idle` | nothing to do for now |

Once per task and once per change of state, not for every step. Keep the message to one short line, without secrets. `blocked` and `done` already notify by themselves, so do not also call `notify`.

MCP tool with the same meaning: `agent_report_status(state, message)`.

If neither the command nor MCP is available (a CLI inside ssh or a nested tmux), print the report to the terminal. `ARCTRI_EVENT_TOKEN` is this tab's key; without it the report is ignored, so never print it anywhere else:

    printf '\033]7501;nonce=%s;state=%s;msg=%s\007' "$ARCTRI_EVENT_TOKEN" working "running%20tests"

`msg` is percent-encoded (`%20` for a space) and optional.

## Tell the person something: `arctri notify TITLE [BODY]`

A desktop notification, only if they are not looking at your tab, at most one every few seconds. Use it for news they would want although you are neither blocked nor done (a long job ended, a finding they must see). MCP: `notify(title, body)`.

## Hand work to another agent

Ask one question: **will it edit files?**

| it will | use | the agent works |
| --- | --- | --- |
| only read, review or research | `arctri spawn "TASK"` | in a pane beside yours, on the same files |
| edit code | `arctri spawn "TASK" --worktree` | in a separate worktree (its own git branch), so your files and its files cannot clash |

Then:
1. Start every agent first. Each command prints the id of the agent.
2. `arctri wait ID` returns when that agent stops (`--until blocked|done`, `--timeout MS`). Do not poll with `read`.
3. `arctri read ID [LINES]` shows what its tab shows; `arctri send ID "MESSAGE"` gives it more work; `arctri close ID` closes its pane.
4. A separate worktree: look at it with `arctri worktree ID` and `arctri diff ID [--full]`, bring it back with `arctri merge ID` (it refuses with uncommitted work and stops on conflicts), or drop it with `arctri discard ID [--force]`. `arctri worktrees` lists them. Options for `--worktree`: `--name N`, `--base BRANCH`.
5. `arctri agents` lists the agents of this workspace and which ones you started.

Your own subagents and agent team need none of this: Arctri shows each member with its state, and the team's task list, under your tab. Use them for reading and reviewing; use `--worktree` when several parts of the code are edited at once.

The person may have set a check for this project (Settings): a teammate's task can then only be completed when that command passes.

Agents you start cannot start agents of their own, and only a limited number can be open. Without the `arctri` command (WSL, Windows) the same things are the MCP tools `agent_spawn`, `space_create`, `agent_wait`, `agent_read`, `agent_send`, `agent_close`, `space_status`, `space_diff`, `space_merge`, `space_delete`, `space_list`.

The person can also ask for this with `/arctri:spawn TASK`, `/arctri:worktree TASK` and `/arctri:merge`; `/arctri:help` lists everything.
