//! Headless CanbanVoimaxHarness backend. Hosts call [`CvhService`] directly.
mod agent;
mod commands;
mod config;
mod db;
mod domain;
mod error;
pub mod events;
mod git;
mod hooks;
mod llm;
mod logger;
mod service;

pub use error::AppError;
pub use events::{AppEvent, EventBus};
pub use service::CvhService;

/// Domain and command data used by hosts. Internal backend modules stay private.
pub mod data {
    pub use crate::agent::{
        compactor::CompactionReport,
        session_registry::{AgentSessionSummary, SessionStatus},
        CustomToolConfig, Task, TaskStatus, TodoItem,
    };
    pub use crate::commands::{
        AgentPersonaInfo, CortexDiskFile, DiffFile, GitImageDiff, SubagentDialogKeyInfo,
        SubagentSummary, TaskGitDiff,
    };
    pub use crate::config::{
        BoardDef, HookConfig, LlmSettings, PipelineConfig, PipelineStage, ProjectConfig,
        ProjectEntry, Provider, ProviderConfig, ProviderModel, ProviderProtocol, ToolPermissions,
        ToolPolicyConfig,
    };
    pub use crate::db::{ActivityItem, TelemetrySummary};
    pub use crate::git::cvh_save::CvhGitStatus;
}
