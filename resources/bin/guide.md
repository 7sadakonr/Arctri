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

- Reading, reviewing or research: `arctri spawn "PROMPT"` starts an agent in a pane beside yours and prints its id; `arctri wait ID` returns when it stops (`--until blocked|done`, `--timeout MS`); `arctri read ID [LINES]` shows what its tab shows; `arctri send ID "MESSAGE"` gives it more work; `arctri close ID` removes its pane. `arctri agents` lists the agents of your workspace.
- Work that edits code: the MCP tool `space_create` (its own git worktree, so your files and its files cannot clash) and `space_merge`. Not available as a command.
- Start all the agents first, then wait for each. Do not poll with `read`: `wait` returns when the agent stops.
- Agents you start cannot start agents of their own, and only a limited number can be open.
