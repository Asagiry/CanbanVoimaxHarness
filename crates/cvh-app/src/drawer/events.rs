use super::{DrawerState, SessionKey};
use cvh_core::{
    AppEvent,
    data::ActivityItem,
    events::{CompactionEvent, ProjectEvent},
};
use serde_json::{Value, json};
use std::path::Path;

/// Only the episode data the console projects. Not an execution API.
#[derive(Clone, Debug)]
pub enum DrawerEvent {
    StreamStart {
        id: String,
    },
    StreamRetry {
        id: String,
        delay_secs: u64,
    },
    Output(String),
    Thought(String),
    ToolQueued {
        id: String,
        name: String,
        arguments: String,
        batch: Option<Value>,
    },
    ToolCall {
        id: String,
        name: String,
        arguments: String,
        batch: Option<Value>,
    },
    ToolResult {
        id: String,
        name: String,
        result: String,
        success: bool,
        duration_ms: Option<f64>,
        batch: Option<Value>,
    },
    TurnStart {
        turn: usize,
    },
    Telemetry(super::Telemetry),
    Compacted {
        saved_chars: usize,
        estimated_saved_tokens: usize,
        evaporated_count: usize,
        tokens_before: usize,
        tokens_after: usize,
    },
    Aborted,
    Error(String),
}

impl DrawerState {
    pub fn apply_project_event(&mut self, event: &ProjectEvent) -> bool {
        if !event.belongs_to(&self.project) {
            return false;
        }
        let project = self.project.clone();
        self.apply_app_event(&project, &event.event)
    }

    fn session_for_envelope(&self, id: &str, parent: Option<&str>) -> Option<SessionKey> {
        if id.is_empty() {
            return None;
        }
        let child = |task_id: &str, subagent_id: &str| {
            self.canonical(SessionKey::Subagent {
                task_id: task_id.into(),
                subagent_id: subagent_id.into(),
            })
        };
        if let Some((task_id, subagent_id)) = id.split_once(":sub:") {
            return Some(child(task_id, subagent_id));
        }
        if let Some(task_id) = parent.filter(|parent| !parent.is_empty() && *parent != id) {
            return Some(child(task_id, id));
        }
        if let Some((task_id, _)) = id.split_once(".sub-") {
            return Some(child(task_id, id));
        }
        let mut known = self
            .sessions
            .keys()
            .chain(self.aliases.keys())
            .filter(
                |key| matches!(key, SessionKey::Subagent { subagent_id, .. } if subagent_id == id),
            )
            .map(|key| self.canonical(key.clone()));
        if let Some(first) = known.next() {
            return known.all(|key| key == first).then_some(first);
        }
        Some(SessionKey::Task(id.into()))
    }

    fn apply_output_delta(
        &mut self,
        project: &Path,
        task: &str,
        stream: Option<&str>,
        event: DrawerEvent,
    ) -> bool {
        let Some(session) = self.session_for_envelope(task, None) else {
            return false;
        };
        if let Some(stream) = stream {
            if self
                .conversation(&session)
                .and_then(|conversation| conversation.stream_id())
                != Some(stream)
            {
                return false;
            }
        }
        self.apply_agent_event(project, session, event);
        true
    }

    /// Apply an event from the project-scoped subscription. Explicit envelope
    /// paths must agree; do not pass the currently visible project for
    /// events queued by an older project's subscription.
    pub fn apply_app_event(&mut self, project: &Path, event: &AppEvent) -> bool {
        use AppEvent::*;
        if project != self.project {
            return false;
        }
        let (id, parent) = match event {
            AgentAborted(e) => (&e.task_id, None),
            AgentCompacted(CompactionEvent::Stats(e)) => (&e.task_id, None),
            AgentCompacted(CompactionEvent::Report(e)) => (&e.task_id, None),
            AgentError(e) if Path::new(&e.project_path) == project => (&e.task_id, None),
            AgentFinished(e) => (&e.task_id, None),
            AgentQuestion(e) => (&e.task_id, Some(e.parent_task_id.as_str())),
            AgentStatus(e) if project_matches(project, e.project_path.as_deref()) => {
                (&e.task_id, None)
            }
            AgentStreamRetry(e) => (&e.task_id, None),
            AgentStreamStart(e) => (&e.task_id, None),
            AgentTelemetry(e) => (&e.task_id, None),
            AgentToolCall(e) => (&e.task_id, None),
            AgentToolResult(e) => (&e.task_id, None),
            AgentTurnStart(e) => (&e.task_id, None),
            DialogUpdated(e) => (&e.task_id, None),
            SubagentAborted(e) => {
                let Some(id) = &e.subagent_id else {
                    return false;
                };
                (id, e.parent_task_id.as_deref())
            }
            SubagentActivity(e) => (&e.subagent_id, e.parent_task_id.as_deref()),
            SubagentError(e) => (&e.subagent_id, Some(e.parent_task_id.as_str())),
            SubagentFinished(e) => (&e.subagent_id, Some(e.parent_task_id.as_str())),
            SubagentSpawned(e) => (&e.subagent_id, Some(e.parent_task_id.as_str())),
            SubagentStatus(e) => (&e.subagent_id, e.parent_task_id.as_deref()),
            TaskActivity(e) | TaskDialog(e) => (&e.task_id, None),
            AgentOutput(e) => {
                let text = [&e.output, &e.content, &e.token]
                    .into_iter()
                    .find(|text| !text.is_empty());
                return text.is_some_and(|text| {
                    self.apply_output_delta(
                        project,
                        &e.task_id,
                        e.stream_id.as_deref(),
                        DrawerEvent::Output(text.clone()),
                    )
                });
            }
            AgentThought(e) => {
                let text = if e.thought.is_empty() {
                    &e.delta
                } else {
                    &e.thought
                };
                return !text.is_empty()
                    && self.apply_output_delta(
                        project,
                        &e.task_id,
                        e.stream_id.as_deref(),
                        DrawerEvent::Thought(text.clone()),
                    );
            }
            _ => return false,
        };
        let Some(session) = self.session_for_envelope(id, parent) else {
            return false;
        };
        let typed = match event {
            AgentStreamStart(e) => Some(DrawerEvent::StreamStart {
                id: e.stream_id.clone(),
            }),
            AgentStreamRetry(e) => Some(DrawerEvent::StreamRetry {
                id: e.stream_id.clone(),
                delay_secs: e.delay_secs,
            }),
            AgentTurnStart(e) => Some(DrawerEvent::TurnStart { turn: e.turn }),
            AgentToolCall(e) if e.status.as_deref() == Some("queued") => {
                Some(DrawerEvent::ToolQueued {
                    id: e.id.clone(),
                    name: e.name.clone(),
                    arguments: e.arguments.clone(),
                    batch: e.batch.clone(),
                })
            }
            AgentToolCall(e) => Some(DrawerEvent::ToolCall {
                id: e.id.clone(),
                name: e.name.clone(),
                arguments: e.arguments.clone(),
                batch: e.batch.clone(),
            }),
            AgentToolResult(e) => Some(DrawerEvent::ToolResult {
                id: e.id.clone(),
                name: e.name.clone(),
                result: e.result.clone(),
                success: e.success,
                duration_ms: e.duration_ms,
                batch: e.batch.clone(),
            }),
            AgentTelemetry(e) => Some(DrawerEvent::Telemetry(super::Telemetry {
                input_tokens: e.input_tokens,
                output_tokens: e.output_tokens,
                cache_read_tokens: e.cache_read_tokens,
                cache_creation_tokens: e.cache_creation_tokens,
                cache_hit_rate: e.cache_hit_rate,
                duration_ms: e.duration_ms.unwrap_or_default(),
                tps: e.tps.unwrap_or_default(),
                ttft_ms: e.ttft_ms.unwrap_or_default(),
                system_tokens: e.system_tokens,
                tool_tokens: e.tool_tokens,
            })),
            AgentCompacted(CompactionEvent::Stats(e)) => Some(DrawerEvent::Compacted {
                saved_chars: e.saved_chars,
                estimated_saved_tokens: e.estimated_saved_tokens,
                evaporated_count: e.evaporated_count,
                tokens_before: e.tokens_before,
                tokens_after: e.tokens_after,
            }),
            AgentCompacted(CompactionEvent::Report(e)) => Some(DrawerEvent::Compacted {
                saved_chars: 0,
                estimated_saved_tokens: e.saved_tokens,
                evaporated_count: e.evaporated_count,
                tokens_before: e.tokens_before,
                tokens_after: e.tokens_after,
            }),
            AgentAborted(_) | SubagentAborted(_) => Some(DrawerEvent::Aborted),
            AgentError(e) => Some(DrawerEvent::Error(e.error.clone())),
            SubagentError(e) => Some(DrawerEvent::Error(e.error.clone())),
            AgentFinished(e) => {
                self.sessions
                    .entry(session)
                    .or_default()
                    .finish_persisted(ActivityItem {
                        id: e.id.clone(),
                        content: Some(e.response.clone()),
                        ..ActivityItem::default()
                    });
                return true;
            }
            SubagentFinished(e) => {
                self.sessions
                    .entry(session)
                    .or_default()
                    .finish_subagent(e.response.clone());
                return true;
            }
            SubagentSpawned(e) => {
                if let Some(call) = &e.tool_call_id {
                    self.register_subagent(&e.parent_task_id, call, &e.subagent_id);
                }
                self.set_session_running(project, session, true);
                return true;
            }
            AgentStatus(e) => return self.apply_status(project, session, &e.status),
            SubagentStatus(e) => return self.apply_status(project, session, &e.status),
            AgentQuestion(e) => {
                self.apply_activity(project, session, ActivityItem {
                    id: format!("q-{}", e.question_id),
                    item_type: "question".into(),
                    content: Some(e.text.clone()),
                    tool: Some(json!({"toolName": "question", "params": {
                        "questionId": e.question_id, "options": e.options, "multiple": e.multiple,
                    }})),
                    ..ActivityItem::default()
                });
                return true;
            }
            TaskActivity(e) | TaskDialog(e) => {
                self.apply_activity(project, session, e.item.clone());
                return true;
            }
            SubagentActivity(e) => {
                self.apply_activity(project, session, e.activity.clone());
                return true;
            }
            DialogUpdated(e) => {
                if let Some(id) = &e.deleted_item_id {
                    self.sessions
                        .entry(session)
                        .or_default()
                        .remove_activity(id);
                    return true;
                }
                return false;
            }
            _ => None,
        };
        if let Some(event) = typed {
            self.apply_agent_event(project, session, event);
            true
        } else {
            false
        }
    }

    fn apply_status(&mut self, project: &Path, session: SessionKey, status: &str) -> bool {
        let running = match status {
            "running" | "aborting" => true,
            "idle" | "paused" | "finished" | "aborted" | "error" | "done" | "stopped"
            | "failed" => false,
            _ => return false,
        };
        self.set_session_running(project, session, running);
        true
    }
}

fn project_matches(project: &Path, packet: Option<&str>) -> bool {
    packet.is_none_or(|path| Path::new(path) == project)
}
