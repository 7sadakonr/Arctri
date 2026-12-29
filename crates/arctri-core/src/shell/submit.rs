//! `src/main/shell/submit.ts`: the bytes written to the PTY to run a command as if typed.

use crate::types::ShellKind;
use crate::util::b64_encode;
use std::time::Duration;

const BP_START: &str = "\x1b[200~";
const BP_END: &str = "\x1b[201~";

/// Keystrokes that clear whatever is typed on the shell's own input line.
pub fn clear_line_input(shell: ShellKind) -> &'static str {
    if shell.is_powershell() {
        "\x1b"
    } else {
        "\x15"
    }
}

/// One-line form of a multi-line command that the shell decodes and runs in its current scope. The integration
/// scripts recognise these two shapes, report the original text and keep the wrapper out of the history.
/// Pasting the lines would not do: bash runs each as its own command, and PowerShell gets no bracketed paste through
/// ConPTY. zsh keeps the whole buffer as one command, so a bracketed paste is exact there.
pub fn wrap_multiline(shell: ShellKind, text: &str) -> Option<String> {
    let b = b64_encode(text.as_bytes());
    match shell {
        ShellKind::Pwsh | ShellKind::Powershell => Some(format!(". (__ad_sb '{b}')")),
        ShellKind::Bash => Some(format!("eval \"$(printf %s '{b}' | base64 -d)\"")),
        _ => None,
    }
}

pub fn encode_submit(shell: ShellKind, command: &str) -> String {
    let text = command.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.trim_end_matches('\n');
    let clear = clear_line_input(shell);
    if !text.contains('\n') {
        return format!("{clear}{text}\r");
    }
    match wrap_multiline(shell, text) {
        Some(wrapped) => format!("{clear}{wrapped}\r"),
        None => format!("{clear}{BP_START}{text}{BP_END}\r"),
    }
}

/// PSReadLine clears a line with a lone ESC, and ESC immediately followed by a character is read as Alt+<char>. For
/// PowerShell the clear is therefore written first and the command a moment later.
pub fn submit_steps(shell: ShellKind, command: &str) -> Vec<(String, Duration)> {
    let full = encode_submit(shell, command);
    if shell.is_powershell() {
        let clear = clear_line_input(shell);
        return vec![
            (clear.to_string(), Duration::ZERO),
            (full[clear.len()..].to_string(), Duration::from_millis(40)),
        ];
    }
    vec![(full, Duration::ZERO)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ShellKind::{Bash, Powershell, Pwsh, Zsh};

    #[test]
    fn types_commands_the_way_each_shell_needs() {
        assert_eq!(encode_submit(Bash, "ls -la"), "\x15ls -la\r");
        assert_eq!(encode_submit(Pwsh, "dir"), "\x1bdir\r");
        assert_eq!(
            encode_submit(Zsh, "echo a\r\necho b\n\n"),
            "\x15\x1b[200~echo a\necho b\x1b[201~\r"
        );
        let text = "echo \"ไทย it's\"\necho b";
        let b = b64_encode(text.as_bytes());
        assert_eq!(
            encode_submit(Bash, &format!("{text}\n")),
            format!("\x15eval \"$(printf %s '{b}' | base64 -d)\"\r")
        );
        assert_eq!(
            encode_submit(Powershell, text),
            format!("\x1b. (__ad_sb '{b}')\r")
        );
        assert_eq!(wrap_multiline(Zsh, text), None);
        let steps = submit_steps(Pwsh, "echo hi");
        assert_eq!(steps[0].0, "\x1b");
        assert_eq!(steps[1], ("echo hi\r".into(), Duration::from_millis(40)));
    }
}
