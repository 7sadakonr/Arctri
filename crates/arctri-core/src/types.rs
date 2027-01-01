//! `src/shared/types`: the JSON shapes the window and the core share.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum EnvRef {
    Windows,
    Wsl {
        distro: String,
    },
    /// The machine the app runs on when it is not Windows (macOS): plain POSIX paths and shells.
    Local,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "env", rename_all = "lowercase")]
pub enum EnvPath {
    Windows { path: String },
    Wsl { distro: String, path: String },
    Local { path: String },
}

impl EnvPath {
    pub fn path(&self) -> &str {
        match self {
            EnvPath::Windows { path } | EnvPath::Wsl { path, .. } | EnvPath::Local { path } => path,
        }
    }

    pub fn env(&self) -> EnvRef {
        match self {
            EnvPath::Windows { .. } => EnvRef::Windows,
            EnvPath::Wsl { distro, .. } => EnvRef::Wsl {
                distro: distro.clone(),
            },
            EnvPath::Local { .. } => EnvRef::Local,
        }
    }

    /// A path of the same environment.
    pub fn of(env: &EnvRef, path: impl Into<String>) -> Self {
        let path = path.into();
        match env {
            EnvRef::Windows => EnvPath::Windows { path },
            EnvRef::Wsl { distro } => EnvPath::Wsl {
                distro: distro.clone(),
                path,
            },
            EnvRef::Local => EnvPath::Local { path },
        }
    }

    /// `windows`, `wsl` or `local`.
    pub fn kind_name(&self) -> &'static str {
        match self {
            EnvPath::Windows { .. } => "windows",
            EnvPath::Wsl { .. } => "wsl",
            EnvPath::Local { .. } => "local",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellKind {
    Pwsh,
    Powershell,
    Cmd,
    Bash,
    Zsh,
    Other,
}

impl ShellKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ShellKind::Pwsh => "pwsh",
            ShellKind::Powershell => "powershell",
            ShellKind::Cmd => "cmd",
            ShellKind::Bash => "bash",
            ShellKind::Zsh => "zsh",
            ShellKind::Other => "other",
        }
    }
    pub fn is_powershell(self) -> bool {
        matches!(self, ShellKind::Pwsh | ShellKind::Powershell)
    }
}

/// The part of a history or setting key that identifies the environment and shell.
pub fn env_key_of(env: &EnvRef, shell: ShellKind) -> String {
    format!("{}:{}", env_setting_key(env), shell.as_str())
}

/// `windows`, `local`, `wsl:<distro>`.
pub fn env_setting_key(env: &EnvRef) -> String {
    match env {
        EnvRef::Windows => "windows".into(),
        EnvRef::Local => "local".into(),
        EnvRef::Wsl { distro } => format!("wsl:{distro}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Integration {
    Blocks,
    CwdOnly,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellProfile {
    pub id: String,
    pub label: String,
    pub env: EnvRef,
    pub shell: ShellKind,
    /// The program that is spawned.
    pub executable: String,
    /// Arguments for shells that are started as a plain program.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// WSL only: the distribution's own login shell is used.
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub auto_shell: bool,
    pub integration: Integration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AgentId {
    #[serde(rename = "claude-code")]
    ClaudeCode,
    #[serde(rename = "codex")]
    Codex,
    #[serde(rename = "antigravity")]
    Antigravity,
}

impl AgentId {
    pub fn as_str(self) -> &'static str {
        match self {
            AgentId::ClaudeCode => "claude-code",
            AgentId::Codex => "codex",
            AgentId::Antigravity => "antigravity",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionKind {
    Shell,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Presentation {
    Blocks,
    Classic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellPhase {
    Unknown,
    Prompt,
    Editing,
    Executing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IntegrationStatus {
    Pending,
    Active,
    Unavailable,
    Degraded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionState {
    Starting,
    Running,
    Exited,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TitleSource {
    User,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Right,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub beside: String,
    pub edge: Edge,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchOptions {
    /// `last` or `picker`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra_args: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSpec {
    pub adapter_id: AgentId,
    pub options: LaunchOptions,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSpec {
    pub profile_id: String,
    pub kind: SessionKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<EnvPath>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presentation: Option<Presentation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<Placement>,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExitInfo {
    pub code: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViaAlias {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningAgent {
    pub agent_id: AgentId,
    pub started_at: i64,
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via_alias: Option<ViaAlias>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: String,
    pub title: String,
    pub title_source: TitleSource,
    pub profile_id: String,
    pub env: EnvRef,
    pub shell: ShellKind,
    pub kind: SessionKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<AgentId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<Placement>,
    pub presentation: Presentation,
    pub integration: IntegrationStatus,
    pub phase: ShellPhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<EnvPath>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_branch: Option<String>,
    pub pid: u32,
    pub state: SessionState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit: Option<ExitInfo>,
    /// Per-session secret that authenticates shell-integration sequences.
    pub nonce: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub running_agent: Option<RunningAgent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_topic: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_activity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unsafe_launch: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_caps: Option<serde_json::Value>,
    pub created_at: i64,
}

impl SessionInfo {
    /// The agent in this tab: the tab's own, or the one typed into its shell.
    pub fn agent_in_tab(&self) -> Option<AgentId> {
        if self.kind == SessionKind::Agent {
            self.agent_id
        } else {
            self.running_agent.as_ref().map(|r| r.agent_id)
        }
    }
    pub fn has_agent(&self) -> bool {
        self.kind == SessionKind::Agent || self.running_agent.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpaceKind {
    Project,
    Worktree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpaceState {
    Creating,
    Ready,
    Merged,
    Discarded,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CreatedBy {
    User,
    Agent,
}

/// A project folder (`project`) or a git worktree + branch made from one (`worktree`). See GLOSSARY.md.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub id: String,
    pub kind: SpaceKind,
    /// The repository's top folder; Spaces of one repository share it.
    pub repo_root: EnvPath,
    pub name: String,
    /// Empty for a folder that is not a git repository.
    pub branch: String,
    pub base_branch: String,
    /// Worktree folder.
    pub path: EnvPath,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    pub created_by: CreatedBy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creator_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<AgentId>,
    pub session_ids: Vec<String>,
    pub state: SpaceState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Worktree Spaces: a small number, free within the repository, that gives the Space its own port.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<u32>,
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub custom_name: bool,
    pub created_at: i64,
}

impl EnvRef {
    pub fn kind_name(&self) -> &'static str {
        match self {
            EnvRef::Windows => "windows",
            EnvRef::Wsl { .. } => "wsl",
            EnvRef::Local => "local",
        }
    }
}

/// How an environment is named to a person.
pub fn env_label(env: &EnvRef) -> String {
    match env {
        EnvRef::Windows => "Windows".into(),
        EnvRef::Local => "macOS".into(),
        EnvRef::Wsl { distro } => distro.clone(),
    }
}
