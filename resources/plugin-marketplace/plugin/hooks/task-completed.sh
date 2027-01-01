#!/bin/sh
# Before a teammate's task is marked done, runs the check the person set for this project in Arctri's Settings.
# Exit 2 sends the output back to the teammate, which then keeps working. After three failures the task is let through and the person is told.
[ -n "$ARCTRI_MCP_URL" ] && command -v arctri >/dev/null 2>&1 || exit 0
input=$(head -c 65536)
case "$input" in *'"teammate_name"'*) ;; *) exit 0 ;; esac
field() { printf '%s' "$input" | sed -n "s/.*\"$1\" *: *\"\([A-Za-z0-9_-]*\)\".*/\1/p" | head -1; }
dir=$(printf '%s' "$input" | sed -n 's/.*"cwd" *: *"\([^"\\]*\)".*/\1/p' | head -1)
[ -d "$dir" ] || dir=$PWD
check=$(arctri __internal task-gate "$dir" 2>/dev/null) || exit 0
[ -n "$check" ] || exit 0

state="${TMPDIR:-/tmp}/arctri-gate-$(id -u)"
mkdir -p -m 700 "$state" 2>/dev/null
[ -d "$state" ] && [ -O "$state" ] || exit 0
count="$state/$(field team_name)-$(field task_id)"
# one check at a time in a folder: teammates finishing together must not run it over each other
lock="$state/lock-$(printf '%s' "$dir" | cksum | cut -d' ' -f1)"
while ! mkdir "$lock" 2>/dev/null; do
  [ -n "$(find "$lock" -prune -mmin +10 2>/dev/null)" ] && rmdir "$lock" 2>/dev/null
  sleep 1
done
trap 'rmdir "$lock" 2>/dev/null' EXIT
trap 'exit 0' INT TERM

out=$(cd "$dir" && sh -c "$check" 2>&1 </dev/null) && { rm -f "$count"; exit 0; }
n=$(($(cat "$count" 2>/dev/null || echo 0) + 1))
if [ "$n" -ge 3 ]; then
  rm -f "$count"
  arctri notify "Task check still fails" "$check" >/dev/null 2>&1
  exit 0
fi
printf '%s' "$n" > "$count"
printf 'Arctri: the task check `%s` failed (try %s of 3). Fix it before completing the task.\n%s\n' "$check" "$n" "$(printf '%s' "$out" | tail -n 40)" >&2
exit 2
