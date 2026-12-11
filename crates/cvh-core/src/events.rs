//! Live, bounded, fan-out event stream for the application host.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::sync::broadcast;

/// The originating project, even if the user switched before delivery.
#[derive(Clone, Debug)]
pub struct ProjectEvent {
    pub root: Arc<PathBuf>,
    pub event: AppEvent,
}

impl ProjectEvent {
    pub fn belongs_to(&self, root: &Path) -> bool {
        use crate::commands::AppState;
        self.root.as_path() == root
            || AppState::normalize_root_key(&self.root) == AppState::normalize_root_key(root)
    }
}

/// Each subscriber receives every new event until it falls behind the buffer.
/// A lagged subscriber should reload the affected state via the service.
#[derive(Clone)]
pub struct EventBus {
    sender: broadcast::Sender<ProjectEvent>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(2048)
    }
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity);
        Self { sender }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ProjectEvent> {
        self.sender.subscribe()
    }

    pub(crate) fn publish(&self, root: Arc<PathBuf>, event: AppEvent) {
        // Having no listeners must not make a backend operation fail.
        let _ = self.sender.send(ProjectEvent { root, event });
    }
}

use crate::data::{
    ActivityItem, AgentPersonaInfo, AgentSessionSummary, BoardDef, CompactionReport,
    PipelineConfig, Task, TodoItem,
};
use serde_json::Value;

/// Notifications from project commands and running agents. All transport is
/// in-process; JSON fields only represent already-dynamic domain data.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum AppEvent {
    /// Ask the host to restore and focus its main application window.
    FocusMainWindow,
    AgentAborted(AgentAbortedEvent),
    AgentAutorun(AgentAutorunEvent),
    AgentCompacted(CompactionEvent),
    AgentError(AgentErrorEvent),
    AgentFinished(AgentFinishedEvent),
    AgentOutput(AgentOutputEvent),
    AgentPersonasUpdated(Vec<AgentPersonaInfo>),
    AgentQuestion(AgentQuestionEvent),
    AgentSessionStatus(AgentSessionSummary),
    AgentStatus(AgentStatusEvent),
    AgentSteer(AgentSteerEvent),
    AgentStreamRetry(AgentStreamRetryEvent),
    AgentStreamStart(AgentStreamStartEvent),
    AgentTelemetry(AgentTelemetryEvent),
    AgentThought(AgentThoughtEvent),
    AgentToolCall(AgentToolCallEvent),
    AgentToolResult(AgentToolResultEvent),
    AgentTurnStart(AgentTurnStartEvent),
    BoardsUpdated(BoardsUpdatedEvent),
    CortexRulesUpdated(CortexRulesUpdatedEvent),
    DialogUpdated(DialogUpdatedEvent),
    HookFinish(HookFinishEvent),
    HookOutput(HookOutputEvent),
    HookStart(HookStartEvent),
    PipelineUpdated(PipelineUpdatedEvent),
    ProjectChanged(ProjectChangedEvent),
    ProjectSwitched(ProjectChangedEvent),
    SubagentAborted(SubagentAbortedEvent),
    SubagentActivity(SubagentActivityEvent),
    SubagentError(SubagentErrorEvent),
    SubagentFinished(SubagentFinishedEvent),
    SubagentSpawned(SubagentSpawnedEvent),
    SubagentStatus(SubagentStatusEvent),
    TaskActivity(TaskActivityEvent),
    TaskAdvanced(TaskAdvancedEvent),
    TaskCreated(TaskCreatedEvent),
    TaskDeleted(TaskDeletedEvent),
    TaskDialog(TaskActivityEvent),
    TaskMoved(TaskMovedEvent),
    TaskUpdated(TaskUpdatedEvent),
    TasksUpdated(TasksUpdatedEvent),
}

/// The two existing compaction producers report either aggregate stats or an explicit compaction report.
#[derive(Debug, Clone)]
pub enum CompactionEvent {
    Stats(CompactionStatsEvent),
    Report(CompactionReport),
}

#[derive(Debug, Clone)]
pub struct AgentAbortedEvent {
    pub task_id: String,
}

#[derive(Debug, Clone)]
pub struct AgentAutorunEvent {
    pub task_id: String,
    pub prompt: Option<String>,
    pub project_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AgentErrorEvent {
    pub task_id: String,
    pub error: String,
    pub project_path: String,
}

#[derive(Debug, Clone)]
pub struct AgentFinishedEvent {
    pub task_id: String,
    pub status: String,
    pub response: String,
    pub id: String,
}

#[derive(Debug, Clone)]
pub struct AgentOutputEvent {
    pub task_id: String,
    pub stream_id: Option<String>,
    pub output: String,
    pub content: String,
    pub token: String,
}

#[derive(Debug, Clone)]
pub struct AgentQuestionEvent {
    pub task_id: String,
    pub parent_task_id: String,
    pub question_id: String,
    pub text: String,
    pub options: Option<Value>,
    pub multiple: bool,
}

#[derive(Debug, Clone)]
pub struct AgentStatusEvent {
    pub task_id: String,
    pub status: String,
    pub error: Option<String>,
    pub project_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AgentSteerEvent {
    pub task_id: String,
    pub content: String,
    pub r#type: String,
    pub images: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct AgentStreamRetryEvent {
    pub task_id: String,
    pub stream_id: String,
    pub delay_secs: u64,
}

#[derive(Debug, Clone)]
pub struct AgentStreamStartEvent {
    pub task_id: String,
    pub stream_id: String,
}

#[derive(Debug, Clone)]
pub struct AgentTelemetryEvent {
    pub task_id: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_hit_rate: f32,
    pub duration_ms: Option<f64>,
    pub tps: Option<f32>,
    pub ttft_ms: Option<f64>,
    pub system_tokens: u64,
    pub tool_tokens: u64,
}

#[derive(Debug, Clone)]
pub struct AgentThoughtEvent {
    pub task_id: String,
    pub stream_id: Option<String>,
    pub thought: String,
    pub delta: String,
}

#[derive(Debug, Clone)]
pub struct AgentToolCallEvent {
    pub task_id: String,
    pub id: String,
    pub name: String,
    pub arguments: String,
    pub batch: Option<Value>,
    pub status: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AgentToolResultEvent {
    pub task_id: String,
    pub id: String,
    pub name: String,
    pub result: String,
    pub success: bool,
    pub duration_ms: Option<f64>,
    pub batch: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct AgentTurnStartEvent {
    pub task_id: String,
    pub turn: usize,
}

#[derive(Debug, Clone)]
pub struct BoardsUpdatedEvent {
    pub boards: Vec<BoardDef>,
    pub active_board_id: String,
}

#[derive(Debug, Clone)]
pub struct CompactionStatsEvent {
    pub task_id: String,
    pub saved_chars: usize,
    pub estimated_saved_tokens: usize,
    pub evaporated_count: usize,
    pub tokens_before: usize,
    pub tokens_after: usize,
}

#[derive(Debug, Clone)]
pub struct CortexRulesUpdatedEvent {
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct DialogUpdatedEvent {
    pub task_id: String,
    pub deleted_item_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct HookFinishEvent {
    pub task_id: String,
    pub stage_id: String,
    pub hook_type: String,
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub error: Option<String>,
    pub hook_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct HookOutputEvent {
    pub task_id: String,
    pub stage_id: Option<String>,
    pub hook_type: String,
    pub hook_name: String,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone)]
pub struct HookStartEvent {
    pub task_id: String,
    pub stage_id: String,
    pub hook_type: String,
    pub hook_name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PipelineUpdatedEvent {
    pub pipeline: PipelineConfig,
}

#[derive(Debug, Clone)]
pub struct ProjectChangedEvent {
    pub root_path: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct SubagentAbortedEvent {
    pub parent_task_id: Option<String>,
    pub subagent_id: Option<String>,
    pub duration_ms: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct SubagentActivityEvent {
    pub parent_task_id: Option<String>,
    pub subagent_id: String,
    pub activity: ActivityItem,
}

#[derive(Debug, Clone)]
pub struct SubagentErrorEvent {
    pub parent_task_id: String,
    pub subagent_id: String,
    pub error: String,
    pub duration_ms: f64,
}

#[derive(Debug, Clone)]
pub struct SubagentFinishedEvent {
    pub parent_task_id: String,
    pub subagent_id: String,
    pub response: String,
    pub duration_ms: f64,
}

#[derive(Debug, Clone)]
pub struct SubagentSpawnedEvent {
    pub parent_task_id: String,
    pub subagent_id: String,
    pub tool_call_id: Option<String>,
    pub title: String,
    pub persona: String,
    pub role: String,
    pub prompt: String,
    pub tools: Vec<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct SubagentStatusEvent {
    pub parent_task_id: Option<String>,
    pub subagent_id: String,
    pub status: String,
    pub error: Option<String>,
    pub duration_ms: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct TaskActivityEvent {
    pub task_id: String,
    pub item: ActivityItem,
}

#[derive(Debug, Clone)]
pub struct TaskAdvancedEvent {
    pub task_id: String,
    pub source_task_id: String,
    pub target_task_id: String,
    pub source_stage_id: String,
    pub source_stage_title: String,
    pub target_stage_id: String,
    pub target_stage_title: String,
    pub is_terminal: bool,
    pub summary: String,
    pub project_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TaskCreatedEvent {
    pub task: Task,
    pub project_path: String,
}

#[derive(Debug, Clone)]
pub struct TaskDeletedEvent {
    pub task_id: String,
    pub deleted_ids: Vec<String>,
    pub project_path: String,
}

#[derive(Debug, Clone)]
pub struct TaskMovedEvent {
    pub task_id: Option<String>,
    pub from_stage: Option<String>,
    pub to_stage: Option<String>,
    pub stage_id: Option<String>,
    pub status: Option<String>,
    pub rejected: Option<bool>,
    pub reason: Option<String>,
    pub verdict: Option<String>,
    pub waiting_for_subtask_id: Option<String>,
    pub task: Task,
    pub project_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TaskUpdatedEvent {
    pub task_id: Option<String>,
    pub task: Option<Task>,
    pub todos: Option<Vec<TodoItem>>,
    pub project_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TasksUpdatedEvent {
    pub task_id: Option<String>,
    pub tasks: Option<Vec<Task>>,
    pub project_path: Option<String>,
}
