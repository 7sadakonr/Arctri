---
name: arctri
description: Use when you run inside Arctri (the ARCTRI_SESSION environment variable is set or the arctri MCP server is connected) and want the person to see what you are doing, to be told when you are blocked or finished, or to hand work to another agent.
---

# Working inside Arctri

Arctri is the terminal app you run in. It shows a coloured dot for every agent (working, needs the person, finished) and can notify the person. Most of this happens by itself through hooks. You only need to act in the cases below.

## Say what you are doing (`agent_report_status`)

Call the MCP tool `agent_report_status` with a `state` and an optional one-line `message`:

| state | when |
| --- | --- |
| `working` | you start or resume a task that takes a while ("running the tests") |
| `blocked` | you cannot go on without the person: a question, an approval, a decision. Arctri notifies them |
| `done` | the task is finished. Arctri notifies them |
| `idle` | nothing to do for now |

Rules: once per task and once per change of state, not for every step. Keep the message short and free of secrets. `blocked` and `done` already notify by themselves, so do not also call `notify`.

If the MCP tool is not available (a CLI without MCP, an ssh session, a nested tmux), write the same report to the terminal. `ARCTRI_EVENT_TOKEN` is this tab's key; without it the report is ignored:

```sh
printf '\033]7501;nonce=%s;state=%s;msg=%s\007' "$ARCTRI_EVENT_TOKEN" working "running%20tests"
```

`msg` is percent-encoded (`%20` for a space) and optional. Never print the token anywhere else.

## Tell the person something (`notify`)

`notify(title, body?)` raises a desktop notification, but only if they are not looking at your tab, and at most one every few seconds. Use it for something they would want to know even though you are neither blocked nor done (a long job ended, a finding they must see).

## Hand work to another agent

- Reading, reviewing or research: `agent_spawn`, then `agent_wait`, then `agent_read`. `agent_send` gives it more work; `agent_close` removes its pane.
- Work that edits code: `space_create` (its own git worktree, so your files and its files cannot clash). Merge it back with `space_merge`.
- Start all the agents first, then wait for each. Do not poll with `agent_read`: `agent_wait` returns when the agent stops.
- Agents you start cannot start agents of their own, and only a limited number can be open.
