#!/bin/sh
# What Claude is told when a session starts inside an Arctri tab. Outside one it says nothing.
[ -n "$ARCTRI_SESSION" ] || exit 0
cat >/dev/null
cat <<'TEXT'
You are running in an Arctri terminal tab. Arctri shows the person every agent, subagent and teammate with its state, and your team's task list.

Choose how to share work by what the work does:
- Reading, searching or reviewing: use your own subagents or agent team.
- Editing code in several independent parts at once: use `arctri spawn "TASK" --worktree`, so each agent has its own git worktree and branch and their files cannot clash.

If `arctri whoami` or the arctri MCP tools are missing, work as usual. Agents that another agent started cannot start agents of their own. The skill /arctri:guide has the details.
TEXT
