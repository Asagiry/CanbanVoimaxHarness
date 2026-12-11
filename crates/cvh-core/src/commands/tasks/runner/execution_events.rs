use crate::events::AppEvent;
use crate::service::CoreContext;
use chrono::Utc;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::agent::AgentEvent;
use crate::commands::tasks::storage::try_load_tasks_from_disk;

enum EventDbJob {
    AppendDialog {
        root: PathBuf,
        task_id: String,
        item: crate::db::ActivityItem,
    },
    UpdateToolResult {
        root: PathBuf,
        task_id: String,
        tool_id: String,
        tool_name: String,
        result: String,
        success: bool,
        duration_ms: Option<f64>,
        batch: Option<serde_json::Value>,
    },
    RecordTelemetry {
        root: PathBuf,
        record: crate::db::TelemetryRecord,
    },
}

fn spawn_event_db_worker() -> (
    tokio::sync::mpsc::UnboundedSender<EventDbJob>,
    tokio::task::JoinHandle<()>,
) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<EventDbJob>();
    let handle = tokio::spawn(async move {
        while let Some(job) = rx.recv().await {
            let res = tokio::task::spawn_blocking(move || match job {
                EventDbJob::AppendDialog {
                    root,
                    task_id,
                    item,
                } => {
                    if let Err(e) =
                        crate::db::append_dialog_items(&root, &task_id, std::slice::from_ref(&item))
                    {
                        eprintln!("CVH [WARN]: Failed to append dialog item: {}", e);
                    }
                }
                EventDbJob::UpdateToolResult {
                    root,
                    task_id,
                    tool_id,
                    tool_name,
                    result,
                    success,
                    duration_ms,
                    batch,
                } => {
                    let status_str = if success { "success" } else { "failed" };
                    let mut tool_obj =
                        crate::db::db_get_dialog_tool_json(&root, &task_id, &tool_id)
                            .unwrap_or_else(|| {
                                serde_json::json!({
                                    "id": &tool_id,
                                    "toolName": &tool_name,
                                    "name": &tool_name,
                                    "timestamp": chrono::Utc::now().to_rfc3339(),
                                })
                            });
                    if let Some(obj) = tool_obj.as_object_mut() {
                        obj.insert("status".to_string(), serde_json::json!(status_str));
                        obj.insert("stdout".to_string(), serde_json::json!(&result));
                        obj.insert("result".to_string(), serde_json::json!(&result));
                        obj.insert(
                            "durationMs".to_string(),
                            serde_json::json!(duration_ms.unwrap_or(0.0)),
                        );
                        if !success {
                            obj.insert("stderr".to_string(), serde_json::json!(&result));
                        }
                        if let Some(ref b) = batch {
                            obj.insert("batch".to_string(), b.clone());
                        }
                    }
                    let tool_json_str = serde_json::to_string(&tool_obj).unwrap_or_default();
                    if let Err(e) = crate::db::db_update_dialog_tool_result(
                        &root,
                        &task_id,
                        &tool_id,
                        &tool_json_str,
                        duration_ms,
                    ) {
                        eprintln!("CVH [WARN]: Failed to update dialog tool result: {}", e);
                    }
                }
                EventDbJob::RecordTelemetry { root, record } => {
                    if let Err(e) = crate::db::db_record_telemetry(&root, &record) {
                        eprintln!("CVH [WARN]: Failed to record telemetry: {}", e);
                    }
                }
            })
            .await;
            if let Err(e) = res {
                eprintln!("CVH [WARN]: Event DB worker blocking task panicked: {}", e);
            }
        }
    });
    (tx, handle)
}

pub fn build_agent_event_sink_with_worker(
    app: CoreContext,
    tid: String,
    root: PathBuf,
    model: String,
) -> (
    impl Fn(AgentEvent) + Send + Sync + 'static,
    tokio::task::JoinHandle<()>,
) {
    let (db_tx, db_worker) = spawn_event_db_worker();
    let active_stream_id = std::sync::Mutex::new(None::<String>);
    let sink = move |event: AgentEvent| match event {
        AgentEvent::StreamStart { id } => {
            *active_stream_id.lock().unwrap_or_else(|p| p.into_inner()) = Some(id.clone());
            app.publish(AppEvent::AgentStreamStart(
                crate::events::AgentStreamStartEvent {
                    task_id: tid.to_string(),
                    stream_id: id.to_string(),
                },
            ));
        }
        AgentEvent::StreamRetry { id, delay_secs } => {
            app.publish(AppEvent::AgentStreamRetry(
                crate::events::AgentStreamRetryEvent {
                    task_id: tid.to_string(),
                    stream_id: id.to_string(),
                    delay_secs,
                },
            ));
            *active_stream_id.lock().unwrap_or_else(|p| p.into_inner()) = None;
        }
        AgentEvent::Token(text) | AgentEvent::Output(text) => {
            let payload = crate::events::AgentOutputEvent {
                task_id: tid.to_string(),
                stream_id: active_stream_id
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone(),
                output: text.to_string(),
                content: text.to_string(),
                token: text.to_string(),
            };
            app.publish(AppEvent::AgentOutput(payload));
        }
        AgentEvent::Thought(thought) => {
            app.publish(AppEvent::AgentThought(crate::events::AgentThoughtEvent {
                task_id: tid.to_string(),
                stream_id: active_stream_id
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone(),
                thought: thought.to_string(),
                delta: thought.to_string(),
            }));
        }
        AgentEvent::ToolQueued {
            id,
            name,
            arguments,
            batch,
        } => {
            app.publish(AppEvent::AgentToolCall(crate::events::AgentToolCallEvent {
                task_id: tid.to_string(),
                id: id.to_string(),
                name: name.to_string(),
                arguments: arguments.to_string(),
                batch: batch.clone(),
                status: Some("queued".to_string()),
            }));
        }
        AgentEvent::ToolCall {
            id,
            name,
            arguments,
            batch,
        } => {
            app.publish(AppEvent::AgentToolCall(crate::events::AgentToolCallEvent {
                task_id: tid.to_string(),
                id: id.to_string(),
                name: name.to_string(),
                arguments: arguments.to_string(),
                batch: batch.clone(),
                status: Some("running".to_string()),
            }));

            let parsed_args = if arguments.trim().is_empty() {
                serde_json::json!({})
            } else {
                serde_json::from_str::<serde_json::Value>(&arguments)
                    .unwrap_or_else(|_| serde_json::json!({ "raw": &arguments }))
            };
            let mut tool_obj = serde_json::json!({
                "id": &id,
                "toolName": &name,
                "name": &name,
                "arguments": &arguments,
                "params": parsed_args,
                "status": "running",
                "timestamp": chrono::Utc::now().to_rfc3339(),
                "durationMs": 0,
            });
            if let Some(ref b) = batch {
                tool_obj["batch"] = b.clone();
            }
            let tool_item = crate::db::ActivityItem {
                id: id.clone(),
                item_type: "tool".to_string(),
                timestamp: chrono::Utc::now().to_rfc3339(),
                content: None,
                tool: Some(tool_obj),
                duration_ms: None,
                images: None,
            };
            let _ = db_tx.send(EventDbJob::AppendDialog {
                root: root.clone(),
                task_id: tid.clone(),
                item: tool_item,
            });
        }
        AgentEvent::ToolResult {
            id,
            name,
            result,
            success,
            duration_ms,
            batch,
        } => {
            let sanitized_result = if result.len() > 65536 {
                let half = 32768;
                let head_end = result
                    .char_indices()
                    .map(|(i, _)| i)
                    .take_while(|&i| i <= half)
                    .last()
                    .unwrap_or(0);
                let tail_start = result
                    .char_indices()
                    .map(|(i, _)| i)
                    .find(|&i| i >= result.len() - half)
                    .unwrap_or(result.len());
                format!("{}\n\n... [IPC payload truncated ({} bytes total). Full output in SQLite] ...\n\n{}", &result[..head_end], result.len(), &result[tail_start..])
            } else {
                result.clone()
            };
            app.publish(AppEvent::AgentToolResult(
                crate::events::AgentToolResultEvent {
                    task_id: tid.to_string(),
                    id: id.to_string(),
                    name: name.to_string(),
                    result: sanitized_result.to_string(),
                    success,
                    duration_ms: duration_ms.clone(),
                    batch: batch.clone(),
                },
            ));

            let _ = db_tx.send(EventDbJob::UpdateToolResult {
                root: root.clone(),
                task_id: tid.clone(),
                tool_id: id,
                tool_name: name,
                result,
                success,
                duration_ms,
                batch,
            });
        }
        AgentEvent::TurnStart { turn } => {
            app.publish(AppEvent::AgentTurnStart(
                crate::events::AgentTurnStartEvent {
                    task_id: tid.to_string(),
                    turn,
                },
            ));
        }
        AgentEvent::Telemetry {
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_creation_tokens,
            cache_hit_rate,
            duration_ms,
            tps,
            ttft_ms,
            system_tokens,
            tool_tokens,
        } => {
            app.publish(AppEvent::AgentTelemetry(
                crate::events::AgentTelemetryEvent {
                    task_id: tid.to_string(),
                    input_tokens,
                    output_tokens,
                    cache_read_tokens,
                    cache_creation_tokens,
                    cache_hit_rate,
                    duration_ms: Some(duration_ms),
                    tps: Some(tps),
                    ttft_ms: Some(ttft_ms),
                    system_tokens,
                    tool_tokens: tool_tokens as u64,
                },
            ));

            let telem_record = crate::db::TelemetryRecord {
                id: uuid::Uuid::new_v4().to_string(),
                task_id: tid.clone(),
                model: Some(model.clone()),
                input_tokens: input_tokens as i64,
                output_tokens: output_tokens as i64,
                cached_tokens: cache_read_tokens as i64,
                tps: tps as f64,
                ttft_ms,
                duration_ms,
                created_at: chrono::Utc::now().timestamp_millis(),
            };
            let _ = db_tx.send(EventDbJob::RecordTelemetry {
                root: root.clone(),
                record: telem_record,
            });
        }
        AgentEvent::Compacted {
            saved_chars,
            estimated_saved_tokens,
            evaporated_count,
            tokens_before,
            tokens_after,
        } => {
            app.publish(AppEvent::AgentCompacted(
                crate::events::CompactionEvent::Stats(crate::events::CompactionStatsEvent {
                    task_id: tid.to_string(),
                    saved_chars,
                    estimated_saved_tokens,
                    evaporated_count,
                    tokens_before,
                    tokens_after,
                }),
            ));
        }
        AgentEvent::Finished { final_response } => {
            let resp_id = format!("resp-{}", uuid::Uuid::new_v4());
            app.publish(AppEvent::AgentFinished(crate::events::AgentFinishedEvent {
                task_id: tid.to_string(),
                status: "finished".to_string(),
                response: final_response.to_string(),
                id: resp_id.to_string(),
            }));
            if !final_response.trim().is_empty() {
                let resp_item = crate::db::ActivityItem {
                    id: resp_id,
                    item_type: "output".to_string(),
                    timestamp: chrono::Utc::now().to_rfc3339(),
                    content: Some(final_response.clone()),
                    tool: None,
                    duration_ms: None,
                    images: None,
                };
                let _ = db_tx.send(EventDbJob::AppendDialog {
                    root: root.clone(),
                    task_id: tid.clone(),
                    item: resp_item,
                });
            }
        }
        AgentEvent::TaskUpdated { task_id, todos } => {
            app.publish(AppEvent::TaskUpdated(crate::events::TaskUpdatedEvent {
                task_id: Some(task_id.to_string()),
                task: None,
                todos: Some(todos.clone()),
                project_path: None,
            }));
            app.publish(AppEvent::TasksUpdated(crate::events::TasksUpdatedEvent {
                task_id: Some(task_id.to_string()),
                tasks: None,
                project_path: None,
            }));
        }
        AgentEvent::Aborted => {
            app.publish(AppEvent::AgentAborted(crate::events::AgentAbortedEvent {
                task_id: tid.to_string(),
            }));
            app.publish(AppEvent::AgentStatus(crate::events::AgentStatusEvent {
                task_id: tid.to_string(),
                status: "aborted".to_string(),
                error: None,
                project_path: None,
            }));
        }
        AgentEvent::Error(err) => {
            eprintln!("CVH [agent]: {}", err);
        }
    };
    (sink, db_worker)
}

async fn finalize_task_on_stop(
    root_task: &Path,
    tid: &str,
    new_status: &str,
    unlock_parent: bool,
    app: &CoreContext,
    project_path_str: &str,
) {
    let mut tasks = match try_load_tasks_from_disk(root_task).await {
        Ok(t) => t,
        Err(e) => {
            eprintln!(
                "CVH [run_agent]: Failed to reload tasks on completion for {}: {}",
                tid, e
            );
            return;
        }
    };
    let Some(task_idx) = tasks.iter().position(|t| t.id == tid) else {
        return;
    };
    let mut changed = false;
    if new_status != "idle" || tasks[task_idx].status.as_deref() != Some("done") {
        tasks[task_idx].status = Some(new_status.to_string());
        tasks[task_idx].updated_at = Utc::now().timestamp_millis();
        let root_b = root_task.to_path_buf();
        let task_b = tasks[task_idx].clone();
        if let Ok(Err(e)) =
            tokio::task::spawn_blocking(move || crate::db::db_upsert_task(&root_b, &task_b)).await
        {
            eprintln!(
                "CVH [run_agent]: Failed to upsert task {} on completion: {}",
                tid, e
            );
        }
        changed = true;
    }
    if unlock_parent {
        let parent_id = tasks[task_idx].parent_id.clone();
        if let Some(parent_idx) = tasks.iter().position(|t| {
            t.waiting_for_subtask_id
                .as_deref()
                .map(|s| s.eq_ignore_ascii_case(tid))
                .unwrap_or(false)
                || parent_id
                    .as_deref()
                    .map(|pid| t.id.eq_ignore_ascii_case(pid) && t.waiting_for_subtask_id.is_some())
                    .unwrap_or(false)
        }) {
            tasks[parent_idx].waiting_for_subtask_id = None;
            if tasks[parent_idx].status.as_deref() == Some("waiting_subtask") {
                tasks[parent_idx].status = Some("idle".to_string());
            }
            tasks[parent_idx].updated_at = Utc::now().timestamp_millis();
            let root_b = root_task.to_path_buf();
            let parent_b = tasks[parent_idx].clone();
            if let Ok(Err(e)) =
                tokio::task::spawn_blocking(move || crate::db::db_upsert_task(&root_b, &parent_b))
                    .await
            {
                eprintln!(
                    "CVH [run_agent]: Failed to upsert parent task on completion: {}",
                    e
                );
            }
            app.publish(AppEvent::TaskUpdated(crate::events::TaskUpdatedEvent {
                task_id: None,
                task: Some(tasks[parent_idx].clone()),
                todos: None,
                project_path: Some(project_path_str.to_string()),
            }));
            changed = true;
        }
    }
    if !changed {
        return;
    }
    {
        let state_ref = app.state();
        if state_ref.is_same_root(root_task) {
            let mut guard = state_ref.tasks.lock().unwrap_or_else(|p| p.into_inner());
            *guard = tasks.clone();
        }
    }
    app.publish(AppEvent::TaskUpdated(crate::events::TaskUpdatedEvent {
        task_id: None,
        task: Some(tasks[task_idx].clone()),
        todos: None,
        project_path: Some(project_path_str.to_string()),
    }));
    app.publish(AppEvent::TasksUpdated(crate::events::TasksUpdatedEvent {
        task_id: None,
        tasks: Some(tasks.clone()),
        project_path: Some(project_path_str.to_string()),
    }));
    if new_status == "idle" && !unlock_parent {
        app.publish(AppEvent::AgentStatus(crate::events::AgentStatusEvent {
            task_id: tid.to_string(),
            status: "idle".to_string(),
            error: None,
            project_path: Some(project_path_str.to_string()),
        }));
    }
}

pub async fn handle_agent_run_completion(
    result: anyhow::Result<String>,
    tid: String,
    root_task: PathBuf,
    app: CoreContext,
    abort_flag_task: Arc<AtomicBool>,
    session_id_task: String,
) {
    let project_path_str = root_task.to_string_lossy().to_string();

    match &result {
        Ok(final_response) => {
            crate::logger::cvh_log_with_details(
                Some(&root_task),
                "INFO",
                "RUN_AGENT",
                &format!(
                    "run_agent: agent loop finished successfully for task '{}'",
                    tid
                ),
                Some(&format!(
                    "Final response length: {} chars",
                    final_response.len()
                )),
            );
            app.publish(AppEvent::AgentStatus(crate::events::AgentStatusEvent {
                task_id: tid.to_string(),
                status: "finished".to_string(),
                error: None,
                project_path: Some(project_path_str.to_string()),
            }));
            {
                let state_ref = app.state();
                state_ref.remove_agent_context(&root_task, &tid);
            }
            finalize_task_on_stop(&root_task, &tid, "idle", false, &app, &project_path_str).await;
        }
        Err(err) => {
            let is_aborted = abort_flag_task.load(Ordering::SeqCst);
            let err_str = err.to_string();
            {
                let state_ref = app.state();
                state_ref.remove_agent_context(&root_task, &tid);
            }
            if is_aborted {
                crate::logger::cvh_log(
                    Some(&root_task),
                    "INFO",
                    "RUN_AGENT",
                    &format!("run_agent: agent loop ABORTED by user for task '{}'", tid),
                );
                eprintln!(
                    "CVH [run_agent]: Agent execution aborted by user for task {}",
                    tid
                );
                app.publish(AppEvent::AgentStatus(crate::events::AgentStatusEvent {
                    task_id: tid.to_string(),
                    status: "idle".to_string(),
                    error: None,
                    project_path: Some(project_path_str.to_string()),
                }));
                finalize_task_on_stop(&root_task, &tid, "idle", true, &app, &project_path_str)
                    .await;
            } else {
                eprintln!(
                    "CVH [run_agent]: Agent execution failed for task {}: {}",
                    tid, err_str
                );
                app.publish(AppEvent::AgentStatus(crate::events::AgentStatusEvent {
                    task_id: tid.to_string(),
                    status: "error".to_string(),
                    error: Some(err_str.to_string()),
                    project_path: Some(project_path_str.to_string()),
                }));
                app.publish(AppEvent::AgentError(crate::events::AgentErrorEvent {
                    task_id: tid.to_string(),
                    error: err_str.to_string(),
                    project_path: project_path_str.to_string(),
                }));
                finalize_task_on_stop(&root_task, &tid, "error", true, &app, &project_path_str)
                    .await;
            }
        }
    }

    {
        let state_ref = app.state();
        state_ref.session_registry.update_status(
            &session_id_task,
            crate::agent::session_registry::SessionStatus::Finished,
        );
        if let Some(summary) = state_ref.session_registry.get_session(&session_id_task) {
            app.publish(AppEvent::AgentSessionStatus(summary.clone()));
        }
        state_ref.remove_active_agent_if_same(&root_task, &tid, &abort_flag_task);
        state_ref.remove_agent_context(&root_task, &tid);
        crate::logger::cvh_log(
            Some(&root_task),
            "INFO",
            "RUN_AGENT",
            &format!(
                "run_agent: active agent handle and context removed for task '{}'",
                tid
            ),
        );
    }
}
