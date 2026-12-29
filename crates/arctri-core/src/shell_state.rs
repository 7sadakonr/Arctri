//! `src/shared/shell/state-machine.ts`: the prompt/command lifecycle, driven only by integration events.
//!
//!   unknown --hello--> prompt --A--> prompt --B--> editing
//!   editing --cmd--> editing(pending) --C--> executing --D--> prompt

use crate::osc::ShellEvent;
use crate::types::{ShellKind, ShellPhase};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingCommand {
    pub text: String,
    /// The command with aliases filled in. May hold secrets from an alias: never shown or saved.
    pub expanded: Option<String>,
    /// 0 until the command runs.
    pub started_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transition {
    None,
    BlockStarted(PendingCommand),
    BlockFinished {
        command: PendingCommand,
        exit_code: Option<i64>,
        ended_at: i64,
    },
    Anomaly(&'static str),
}

pub struct ShellStateMachine {
    pub phase: ShellPhase,
    pub cwd: Option<String>,
    pub blocks_capable: bool,
    pub hello_seen: bool,
    /// The shell that said hello (a WSL profile picks its shell when it starts).
    pub hello_shell: Option<ShellKind>,
    pending: Option<PendingCommand>,
    running: Option<PendingCommand>,
}

impl Default for ShellStateMachine {
    fn default() -> Self {
        Self {
            phase: ShellPhase::Unknown,
            cwd: None,
            blocks_capable: false,
            hello_seen: false,
            hello_shell: None,
            pending: None,
            running: None,
        }
    }
}

impl ShellStateMachine {
    pub fn apply(&mut self, ev: &ShellEvent, now: i64) -> Transition {
        use ShellPhase::{Editing, Executing, Prompt, Unknown};
        match ev {
            ShellEvent::Hello { shell, blocks, .. } => {
                self.hello_seen = true;
                self.hello_shell = Some(*shell);
                self.blocks_capable = *blocks;
                if self.phase == Unknown {
                    self.phase = Prompt;
                }
                Transition::None
            }
            ShellEvent::Cwd { path } => {
                self.cwd = Some(path.clone());
                Transition::None
            }
            ShellEvent::PromptStart => {
                if self.phase == Executing {
                    if let Some(command) = self.running.take() {
                        self.phase = Prompt;
                        return Transition::BlockFinished {
                            command,
                            exit_code: None,
                            ended_at: now,
                        };
                    }
                }
                self.pending = None;
                self.phase = Prompt;
                Transition::None
            }
            ShellEvent::InputStart => {
                if self.phase == Executing {
                    return Transition::Anomaly("B while executing");
                }
                self.phase = Editing;
                Transition::None
            }
            ShellEvent::CommandLine { text, expanded, .. } => {
                let mut next = PendingCommand {
                    text: text.clone(),
                    expanded: expanded.clone(),
                    started_at: 0,
                };
                if self.phase == Executing {
                    // Several commands from one input buffer (bash with a multi-line paste) belong to one block.
                    if self.running.is_none() {
                        return Transition::Anomaly("cmd while executing");
                    }
                    next.expanded = None;
                }
                self.pending = Some(next);
                Transition::None
            }
            ShellEvent::Executed => {
                if self.phase == Executing {
                    if let (Some(running), Some(more)) = (&mut self.running, &self.pending) {
                        if !more.text.is_empty() {
                            if !running.text.is_empty() {
                                running.text.push('\n');
                            }
                            running.text.push_str(&more.text);
                        }
                        self.pending = None;
                        return Transition::None;
                    }
                    return Transition::Anomaly("C while executing");
                }
                if self.phase == Unknown {
                    return Transition::Anomaly("C before hello");
                }
                let mut command = self.pending.take().unwrap_or_default();
                command.started_at = now;
                self.running = Some(command.clone());
                self.phase = Executing;
                Transition::BlockStarted(command)
            }
            ShellEvent::Finished { exit_code } => {
                if self.phase != Executing {
                    return Transition::Anomaly("D without C");
                }
                let Some(command) = self.running.take() else {
                    return Transition::Anomaly("D without C");
                };
                self.phase = Prompt;
                Transition::BlockFinished {
                    command,
                    exit_code: *exit_code,
                    ended_at: now,
                }
            }
        }
    }

    /// Picks up where an earlier run of the app left the shell.
    pub fn resume(&mut self, phase: ShellPhase, now: i64, command: &str) {
        if phase == ShellPhase::Unknown {
            return;
        }
        self.hello_seen = true;
        self.blocks_capable = true;
        self.phase = phase;
        if phase == ShellPhase::Executing {
            self.running = Some(PendingCommand {
                text: command.to_string(),
                expanded: None,
                started_at: now,
            });
        }
    }

    /// The PTY exited. A running command is reported as finished without a status.
    pub fn closed(&mut self, now: i64) -> Transition {
        self.phase = ShellPhase::Unknown;
        match self.running.take() {
            Some(command) => Transition::BlockFinished {
                command,
                exit_code: None,
                ended_at: now,
            },
            None => Transition::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello() -> ShellEvent {
        ShellEvent::Hello {
            shell: ShellKind::Bash,
            version: "5".into(),
            blocks: true,
        }
    }
    fn cmd(text: &str) -> ShellEvent {
        ShellEvent::CommandLine {
            command_id: 1,
            text: text.into(),
            expanded: None,
        }
    }

    #[test]
    fn follows_a_command_from_prompt_to_exit_status() {
        let mut sm = ShellStateMachine::default();
        sm.apply(&hello(), 1);
        sm.apply(&ShellEvent::PromptStart, 2);
        sm.apply(&ShellEvent::InputStart, 3);
        assert_eq!(sm.phase, ShellPhase::Editing);
        sm.apply(&cmd("ls"), 4);
        assert!(matches!(
            sm.apply(&ShellEvent::Executed, 5),
            Transition::BlockStarted(c) if c.text == "ls" && c.started_at == 5
        ));
        let done = sm.apply(&ShellEvent::Finished { exit_code: Some(2) }, 9);
        assert!(matches!(
            done,
            Transition::BlockFinished {
                exit_code: Some(2),
                ended_at: 9,
                ..
            }
        ));
        assert_eq!(sm.phase, ShellPhase::Prompt);
    }

    #[test]
    fn joins_commands_of_one_input_buffer_and_names_anomalies() {
        let mut sm = ShellStateMachine::default();
        assert!(matches!(
            sm.apply(&ShellEvent::Executed, 0),
            Transition::Anomaly(_)
        ));
        sm.apply(&hello(), 1);
        sm.apply(&cmd("a"), 1);
        sm.apply(&ShellEvent::Executed, 1);
        sm.apply(&cmd("b"), 2);
        assert_eq!(sm.apply(&ShellEvent::Executed, 2), Transition::None);
        match sm.closed(3) {
            Transition::BlockFinished { command, .. } => assert_eq!(command.text, "a\nb"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            sm.apply(&ShellEvent::Finished { exit_code: None }, 4),
            Transition::Anomaly(_)
        ));
    }

    #[test]
    fn a_new_prompt_ends_a_command_that_never_reported() {
        let mut sm = ShellStateMachine::default();
        sm.resume(ShellPhase::Executing, 1, "make");
        assert!(matches!(
            sm.apply(&ShellEvent::PromptStart, 2),
            Transition::BlockFinished {
                exit_code: None,
                ..
            }
        ));
    }
}
