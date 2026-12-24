# Arctri shell integration for bash (>= 4.4, uses PS0).
# Loaded with `bash --rcfile`. Inert unless ARCTRI_NONCE is set.
if [ "$(uname)" = Darwin ]; then
  # Terminal on a Mac starts login shells: Homebrew and friends set PATH in the profile files, not in .bashrc
  if [ -f "$HOME/.bash_profile" ]; then . "$HOME/.bash_profile"
  elif [ -f "$HOME/.profile" ]; then . "$HOME/.profile"
  elif [ -f "$HOME/.bashrc" ]; then . "$HOME/.bashrc"; fi
else
  [ -f "$HOME/.bashrc" ] && . "$HOME/.bashrc"
fi
[ -n "$ARCTRI_NONCE" ] || return 0 2>/dev/null
[ -z "$__AD_LOADED" ] || return 0 2>/dev/null
__AD_LOADED=1

__ad_b64() { if base64 -w0 </dev/null >/dev/null 2>&1; then base64 -w0; else base64 | tr -d '\n'; fi; }
# macOS before 13 only knows `base64 -D`
if [ "$(uname)" = Darwin ] && ! printf '' | base64 -d >/dev/null 2>&1; then
  base64() { if [ "$1" = -d ]; then command base64 -D; else command base64 "$@"; fi; }
fi

# Multi-line commands arrive as one line: eval "$(printf %s 'BASE64' | base64 -d)". The original text is what
# gets reported (and what ends up in history).
__ad_original() {
  local line b
  line=$(HISTTIMEFORMAT= builtin history 1 2>/dev/null | sed -e 's/^ *[0-9]* *//')
  b=$(printf '%s' "$line" | sed -n "s/^eval \"\$(printf %s '\([A-Za-z0-9+\/=]*\)' | base64 -d)\"\$/\1/p")
  if [ -n "$b" ]; then printf '%s' "$b" | base64 -d 2>/dev/null; else printf '%s' "$line"; fi
}

# The command with an alias in its first word filled in, where that names an agent (so `claude-work` is recognised); else nothing.
__ad_expanded() {
  local word=${1%%[[:space:]]*} full
  case "$word" in ''|*[!A-Za-z0-9_.-]*) return ;; esac
  [ -n "${BASH_ALIASES[$word]+x}" ] || return 0
  full="${BASH_ALIASES[$word]}${1#"$word"}"
  case "$full" in *claude*|*codex*|*agy*|*stili*) printf '%s' "${full:0:4096}" ;; esac
}

__ad_ps0() {
  local text x
  text=$(__ad_original)
  x=$(__ad_expanded "$text")
  [ -n "$x" ] && x=";$(printf '%s' "$x" | __ad_b64)"
  printf '\033]6973;%s;cmd;%s;%s%s\007' "$ARCTRI_NONCE" "$1" "$(printf '%s' "$text" | __ad_b64)" "$x"
  # Block mode: wipe the echoed command so the output always starts at row 0. Terminal resizes (ConPTY
  # re-wraps the echo) can then never shift where the output begins. Only for the first command of an
  # input buffer: later ones (a multi-line paste) must not wipe the output of the earlier ones.
  if [ -z "$__ad_ran" ] && [ "$ARCTRI_BLOCKS" = 1 ]; then printf '\033[H\033[2J\033[3J'; fi
  printf '\033]133;C;aid=%s\007' "$ARCTRI_NONCE"
}

__ad_prompt() {
  local ec=$?
  if [ -n "$__ad_ran" ]; then
    printf '\033]133;D;%s;aid=%s\007' "$ec" "$ARCTRI_NONCE"
    __ad_ran=
    # keep the base64 wrapper out of history; store the command the user actually wrote
    local orig wrapped
    wrapped=$(HISTTIMEFORMAT= builtin history 1 2>/dev/null | sed -e 's/^ *[0-9]* *//')
    case "$wrapped" in
      'eval "$(printf %s '*) orig=$(__ad_original); builtin history -d -1 2>/dev/null; [ -n "$orig" ] && builtin history -s -- "$orig" ;;
    esac
    [ "$ARCTRI_BLOCKS" = 1 ] && printf '\033[H\033[2J\033[3J'
  fi
  printf '\033]6973;%s;cwd;%s\007' "$ARCTRI_NONCE" "$(printf '%s' "$PWD" | __ad_b64)"
  printf '\033]133;A;aid=%s\007\033]133;B;aid=%s\007' "$ARCTRI_NONCE" "$ARCTRI_NONCE"
  return "$ec"
}

# The arithmetic in the offset of a zero-length substring runs in the main shell (not a subshell)
# and expands to nothing, so it records that a command ran without printing anything.
# The command substitution must come first: it forks, so it sees __ad_ran as it was before this command.
PS0="${PS0}"'$(__ad_ps0 \#)${BASH:$((__ad_ran=1)):0}'
case "$(declare -p PROMPT_COMMAND 2>/dev/null)" in
  "declare -a"*) PROMPT_COMMAND=(__ad_prompt "${PROMPT_COMMAND[@]}") ;;
  *) PROMPT_COMMAND="__ad_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}" ;;
esac
# The last field says command boundaries are reported (always true here); ARCTRI_BLOCKS only decides whether
# the screen is cleared between commands.
printf '\033]6973;%s;hello;bash;%s;1\007' "$ARCTRI_NONCE" "${BASH_VERSION%%[^0-9.]*}"

# Status of agents started by hand: `claude`, `codex` and `agy` get this tab's hook / notify / settings flags, so Arctri can show what they are doing.
# A function or alias of the user's own with these names is left alone (the tab then shows an unknown status). Nothing else is changed.
if [ -n "$ARCTRI_EVENTS_DIR" ] && [ -f "$ARCTRI_HOOK_SCRIPT" ]; then
  if [ -f "$ARCTRI_CLAUDE_SETTINGS" ]; then
    case "$(type -t claude 2>/dev/null)" in
      function|alias) ;;
      *) claude() {
         # `--mcp-config=PATH` (not two words): the option takes a list, and a path with spaces must stay one argument
         local __ad_c=(--settings "$ARCTRI_CLAUDE_SETTINGS")
         [ -n "$ARCTRI_MCP_CONFIG" ] && __ad_c+=(--mcp-config="$ARCTRI_MCP_CONFIG")
         # the /arctri:... commands (a plugin shipped with Arctri)
         [ -n "$ARCTRI_PLUGIN_DIR" ] && __ad_c+=(--plugin-dir="$ARCTRI_PLUGIN_DIR")
         command claude "${__ad_c[@]}" "$@"
       } ;;
    esac
  fi
  case "$(type -t codex 2>/dev/null)" in
    function|alias) ;;
    *) codex() {
         local __ad_args
         __ad_args=(-c "notify=[\"sh\",\"$ARCTRI_HOOK_SCRIPT\",\"codex\"]")
         [ -n "$ARCTRI_NO_ALT_SCREEN" ] && __ad_args+=(-c 'tui.alternate_screen="never"')
         [ -n "$ARCTRI_MCP_URL" ] && __ad_args+=(-c "mcp_servers.arctri.url=\"$ARCTRI_MCP_URL\"" -c 'mcp_servers.arctri.bearer_token_env_var="ARCTRI_MCP_TOKEN"')
         command codex "${__ad_args[@]}" "$@"
       } ;;
  esac
  if [ -f "$ARCTRI_AGY_SETTINGS" ]; then
    case "$(type -t agy 2>/dev/null)" in
      function|alias) ;;
      *) agy() {
         local __ad_a __ad_has=""
         for __ad_a in "$@"; do
           case "$__ad_a" in --settings|--settings=*) __ad_has=1; break ;; esac
         done
         if [ -z "$__ad_has" ]; then
           command agy --settings "$ARCTRI_AGY_SETTINGS" "$@"
         else
           command agy "$@"
         fi
       } ;;
    esac
  fi
fi
