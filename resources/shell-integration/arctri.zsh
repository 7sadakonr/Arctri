# Arctri shell integration for zsh. Sourced from the ZDOTDIR shim.
[[ -n "$ARCTRI_NONCE" ]] || return 0
[[ -z "$__AD_LOADED" ]] || return 0
__AD_LOADED=1
typeset -g __ad_ran= __ad_id=0

__ad_b64() { base64 | tr -d '\n' }

__ad_preexec() {
  __ad_ran=1
  (( __ad_id++ ))
  # $3 is the command with aliases filled in. It goes along only where it names an agent, so that an alias such as
  # `claude-work` is recognised; cut short, so that the report of a long command stays readable.
  local x=
  [[ "$3" != "$1" && ( "$3" == *claude* || "$3" == *codex* || "$3" == *agy* || "$3" == *stili* ) ]] && x=";$(printf '%s' "${3[1,4096]}" | __ad_b64)"
  printf '\033]6973;%s;cmd;%s;%s%s\007' "$ARCTRI_NONCE" "$__ad_id" "$(printf '%s' "$1" | __ad_b64)" "$x"
  # Block mode: wipe the echoed command so the output always starts at row 0 (see arctri.bash).
  [[ "$ARCTRI_BLOCKS" == 1 ]] && printf '\033[H\033[2J\033[3J'
  printf '\033]133;C;aid=%s\007' "$ARCTRI_NONCE"
}

__ad_precmd() {
  local ec=$?
  if [[ -n "$__ad_ran" ]]; then
    printf '\033]133;D;%s;aid=%s\007' "$ec" "$ARCTRI_NONCE"
    __ad_ran=
    [[ "$ARCTRI_BLOCKS" == 1 ]] && printf '\033[H\033[2J\033[3J'
  fi
  printf '\033]6973;%s;cwd;%s\007' "$ARCTRI_NONCE" "$(printf '%s' "$PWD" | __ad_b64)"
  printf '\033]133;A;aid=%s\007\033]133;B;aid=%s\007' "$ARCTRI_NONCE" "$ARCTRI_NONCE"
  return $ec
}

autoload -Uz add-zsh-hook
add-zsh-hook preexec __ad_preexec
precmd_functions=(__ad_precmd ${precmd_functions:#__ad_precmd})
printf '\033]6973;%s;hello;zsh;%s;1\007' "$ARCTRI_NONCE" "$ZSH_VERSION"

# Status of agents started by hand: `claude`, `codex` and `agy` get this tab's hook / notify / settings flags, so Arctri can show what they are doing.
# A function or alias of the user's own with these names is left alone (the tab then shows an unknown status). Nothing else is changed.
if [[ -n "$ARCTRI_EVENTS_DIR" && -f "$ARCTRI_HOOK_SCRIPT" ]]; then
  if [[ -f "$ARCTRI_CLAUDE_SETTINGS" ]]; then
    case "$(whence -w claude 2>/dev/null)" in
      *": function"|*": alias") ;;
      *) claude() {
         # `--mcp-config=PATH` (not two words): the option takes a list, and a path with spaces must stay one argument
         local -a __ad_c
         __ad_c=(--settings "$ARCTRI_CLAUDE_SETTINGS")
         [[ -n "$ARCTRI_MCP_CONFIG" ]] && __ad_c+=(--mcp-config="$ARCTRI_MCP_CONFIG")
         # the /arctri:... commands (a plugin shipped with Arctri)
         [[ -n "$ARCTRI_PLUGIN_DIR" ]] && __ad_c+=(--plugin-dir="$ARCTRI_PLUGIN_DIR")
         command claude "${__ad_c[@]}" "$@"
       } ;;
    esac
  fi
  case "$(whence -w codex 2>/dev/null)" in
    *": function"|*": alias") ;;
    *) codex() {
         local -a __ad_args
         __ad_args=(-c "notify=[\"sh\",\"$ARCTRI_HOOK_SCRIPT\",\"codex\"]")
         [[ -n "$ARCTRI_NO_ALT_SCREEN" ]] && __ad_args+=(-c 'tui.alternate_screen="never"')
         [[ -n "$ARCTRI_MCP_URL" ]] && __ad_args+=(-c "mcp_servers.arctri.url=\"$ARCTRI_MCP_URL\"" -c 'mcp_servers.arctri.bearer_token_env_var="ARCTRI_MCP_TOKEN"')
         command codex "${__ad_args[@]}" "$@"
       } ;;
  esac
  if [[ -f "$ARCTRI_AGY_SETTINGS" ]]; then
    case "$(whence -w agy 2>/dev/null)" in
      *": function"|*": alias") ;;
      *) agy() {
         local __ad_a __ad_has=
         for __ad_a in "$@"; do
           case "$__ad_a" in --settings|--settings=*) __ad_has=1; break ;; esac
         done
         if [[ -z "$__ad_has" ]]; then
           command agy --settings "$ARCTRI_AGY_SETTINGS" "$@"
         else
           command agy "$@"
         fi
       } ;;
    esac
  fi
fi
