use crate::events::AppEvent;
use crate::service::CoreContext;
use chrono::Utc;
use std::path::Path;

use crate::commands::healing::task_id_matches;
use crate::commands::state::AppState;
use crate::commands::tasks::storage::{load_tasks_from_disk, save_tasks_to_disk};

pub use crate::agent::session_registry::is_matching_subagent_key;

/// Agent & Child Subagent Abort:
pub async fn internal_abort_agent(
    root: &Path,
    task_id: &str,
    state: &AppState,
    app_handle: Option<&CoreContext>,
) -> Result<bool, String> {
    let p_trim = task_id.trim();
    if p_trim.is_empty() {
        return Ok(false);
    }

    state.remove_agent_context(root, p_trim);

    // 1. Abort subagent and parent sessions hierarchically in session_registry
    let outcome =
        crate::agent::session_registry::abort_hierarchical_sessions(p_trim, state).await?;

    // 2. Emit session status updates for any aborted sessions
    if let Some(app) = app_handle {
        for sid in &outcome.aborted_session_ids {
            if let Some(summary) = state.session_registry.get_session(sid) {
                app.publish(AppEvent::AgentSessionStatus(summary.clone()));
            }
        }
    }

    // 3. Mark mid-flight running tools as failed in SQLite & emit tool_result
    if let Ok(aborted_tools) =
        crate::db::mark_running_tools_as_aborted(root, p_trim, outcome.is_subagent)
    {
        if let Some(app) = app_handle {
            for (_item_id, item_task_id, tool_id, tool_name) in aborted_tools {
                app.publish(AppEvent::AgentToolResult(
                    crate::events::AgentToolResultEvent {
                        task_id: item_task_id.to_string(),
                        id: tool_id.to_string(),
                        name: tool_name.to_string(),
                        result: "Прервано пользователем".to_string(),
                        success: false,
                        duration_ms: None,
                        batch: None,
                    },
                ));
            }
        }
    }

    // 4. Update session statuses to Finished in session_registry
    for sid in &outcome.aborted_session_ids {
        state
            .session_registry
            .update_status(sid, crate::agent::session_registry::SessionStatus::Finished);
        if let Some(app) = app_handle {
            if let Some(summary) = state.session_registry.get_session(sid) {
                app.publish(AppEvent::AgentSessionStatus(summary.clone()));
            }
        }
    }

    // 5. Handle UI and task lifecycle: subagent vs parent task
    if outcome.is_subagent {
        if let Some(app) = app_handle {
            app.publish(AppEvent::SubagentStatus(
                crate::events::SubagentStatusEvent {
                    parent_task_id: None,
                    subagent_id: p_trim.to_string(),
                    status: "aborted".to_string(),
                    error: None,
                    duration_ms: None,
                },
            ));
            app.publish(AppEvent::SubagentAborted(
                crate::events::SubagentAbortedEvent {
                    parent_task_id: None,
                    subagent_id: Some(p_trim.to_string()),
                    duration_ms: None,
                },
            ));
        }
        return Ok(outcome.had_entry);
    }

    // Parent task: update task status on disk & memory to "idle"
    let mut tasks = load_tasks_from_disk(root).await;
    {
        let guard = state.tasks.lock().unwrap_or_else(|p| p.into_inner());
        for mem_t in guard.iter() {
            if let Some(disk_t) = tasks.iter_mut().find(|t| task_id_matches(&t.id, &mem_t.id)) {
                if mem_t.updated_at > disk_t.updated_at {
                    *disk_t = mem_t.clone();
                }
            } else {
                tasks.push(mem_t.clone());
            }
        }
    }
    let mut task_updated = false;
    let subtask_parent_id = tasks
        .iter()
        .find(|t| task_id_matches(&t.id, p_trim))
        .and_then(|t| t.parent_id.clone());
    if let Some(parent) = tasks.iter_mut().find(|t| {
        t.waiting_for_subtask_id
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case(p_trim))
            .unwrap_or(false)
            || subtask_parent_id
                .as_deref()
                .map(|pid| t.id.eq_ignore_ascii_case(pid) && t.waiting_for_subtask_id.is_some())
                .unwrap_or(false)
    }) {
        parent.waiting_for_subtask_id = None;
        if parent.status.as_deref() == Some("waiting_subtask") {
            parent.status = Some("idle".to_string());
        }
        parent.updated_at = Utc::now().timestamp_millis();
        let _ = crate::db::db_upsert_task(root, parent);
        task_updated = true;
    }
    if let Some(t) = tasks.iter_mut().find(|t| task_id_matches(&t.id, p_trim)) {
        if t.status.as_deref() != Some("idle") {
            t.status = Some("idle".to_string());
            t.updated_at = Utc::now().timestamp_millis();
            let _ = crate::db::db_upsert_task(root, t);
            task_updated = true;
        }
    }

    if task_updated {
        {
            let mut guard = state.tasks.lock().unwrap_or_else(|p| p.into_inner());
            *guard = tasks.clone();
        }
        let _ = save_tasks_to_disk(root, &tasks).await;
        if let Some(app) = app_handle {
            app.publish(AppEvent::TasksUpdated(crate::events::TasksUpdatedEvent {
                task_id: None,
                tasks: Some(tasks.clone()),
                project_path: None,
            }));
        }
    }

    if let Some(app) = app_handle {
        app.publish(AppEvent::AgentStatus(crate::events::AgentStatusEvent {
            task_id: p_trim.to_string(),
            status: "idle".to_string(),
            error: None,
            project_path: None,
        }));
        app.publish(AppEvent::SubagentAborted(
            crate::events::SubagentAbortedEvent {
                parent_task_id: Some(p_trim.to_string()),
                subagent_id: None,
                duration_ms: None,
            },
        ));
    }

    Ok(outcome.had_entry || task_updated)
}

pub async fn abort_agent(
    task_id: String,
    state: &AppState,
    app_handle: CoreContext,
) -> Result<(), String> {
    let root = state.get_root();
    let p_trim = task_id.trim();
    state.remove_agent_context(&root, p_trim);
    let is_sub =
        crate::agent::session_registry::is_subagent_task_id(p_trim, Some(&state.active_agents))
            .await;
    let _ = internal_abort_agent(&root, &task_id, &state, Some(&app_handle)).await?;
    if !is_sub {
        app_handle.publish(AppEvent::AgentStatus(crate::events::AgentStatusEvent {
            task_id: task_id.to_string(),
            status: "idle".to_string(),
            error: None,
            project_path: None,
        }));
    }
    Ok(())
}

pub async fn get_active_sessions(
    state: &AppState,
) -> Result<Vec<crate::agent::session_registry::AgentSessionSummary>, String> {
    Ok(state.session_registry.get_active_sessions())
}
