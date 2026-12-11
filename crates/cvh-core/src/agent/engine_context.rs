use crate::agent::compactor;
use crate::agent::sanitizer::{
    append_messages_from_dialog, reconstruct_messages_from_dialog, sanitize_unclosed_tool_calls,
};
use crate::agent::steering::{persist_steer_message, AgentSessionConfig};
use crate::events::AppEvent;
use crate::llm::{ChatMessage, Role};
use crate::service::CoreContext;
use anyhow::Result;

pub fn sync_context_state(
    app_handle: &Option<CoreContext>,
    repo_root: &std::path::Path,
    task_id: &str,
    turn: usize,
    messages: &mut Vec<ChatMessage>,
    local_compaction_rev: &mut u64,
) {
    if let Some(ref app) = app_handle {
        {
            let state = app.state();
            let ctx_key = crate::commands::AppState::agent_key(repo_root, task_id);
            if let Ok(map) = state.agent_contexts.lock() {
                if let Some(cs) = map.get(&ctx_key).or_else(|| map.get(task_id.trim())) {
                    if let Ok(mut guard) = cs.lock() {
                        if guard.compaction_revision > *local_compaction_rev {
                            eprintln!(
                                "CVH [agent]: Detected external compaction (rev {} > {}) for task {}, adopting {} messages",
                                guard.compaction_revision, *local_compaction_rev, task_id, guard.messages.len()
                            );
                            *local_compaction_rev = guard.compaction_revision;
                            *messages = guard.messages.clone();
                        } else {
                            guard.current_turn = turn;
                            guard.messages = messages.clone();
                        }
                    }
                }
            }
        }
    }
}

fn refresh_system_and_attachments(
    msgs: &mut Vec<ChatMessage>,
    system_prompt: &str,
    initial_user_prompt: &str,
    task_attachments: Option<&Vec<String>>,
) {
    let sys_msg = ChatMessage::system(system_prompt.to_string())
        .with_cache_control(crate::llm::CacheControl::ephemeral());
    if !msgs.is_empty() && msgs[0].role == Role::System {
        msgs[0] = sys_msg;
    } else {
        msgs.insert(0, sys_msg);
    }
    if let Some(atts) = task_attachments {
        if !atts.is_empty()
            && msgs.len() >= 2
            && msgs[1].role == Role::User
            && !msgs[1].has_images()
        {
            let text = msgs[1]
                .text_content()
                .unwrap_or(initial_user_prompt)
                .to_string();
            msgs[1] = ChatMessage::user_with_images(text, atts.clone())
                .with_cache_control(crate::llm::CacheControl::ephemeral());
        }
    }
}

pub async fn resolve_initial_agent_context(
    config: &AgentSessionConfig,
    system_prompt: &str,
) -> Result<(usize, Vec<ChatMessage>, i64, u64)> {
    // Zero-Turn Memory Priming Relay Handoff (§ 2.9):
    // If task has handover_summary, inject at the beginning of the prompt.
    let mut initial_user_prompt = String::new();
    if let Some(ref handover) = config.handover_summary {
        let trimmed = handover.trim();
        if !trimmed.is_empty() {
            initial_user_prompt.push_str(&format!(
                "### [ЭСТАФЕТА ПАЙПЛАЙНА / RELAY HANDOFF]\nПредыдущий этап пайплайна передал следующее саммари:\n{}\n\n",
                trimmed
            ));
        }
    }
    initial_user_prompt.push_str(&format!(
        "# Objective: {}\n\n{}",
        config.task_title,
        config.task_description.trim()
    ));

    if let Some(ref atts) = config.task_attachments {
        if !atts.is_empty() {
            initial_user_prompt.push_str(&format!(
                "\n\n[ВЛОЖЕНИЯ К ЗАДАЧЕ / ATTACHMENTS]: Прикреплено {} изображений/скриншотов. Внимательно изучи их при выполнении задачи.",
                atts.len()
            ));
        }
    }

    if let Some(steer) = config
        .steer_prompt
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        let root_c = config.repo_root.clone();
        let tid_c = config.task_id.clone();
        let steer_s = steer.to_string();
        let already_persisted_id = tokio::task::spawn_blocking(move || {
            crate::db::load_dialog_items(&root_c, &tid_c)
                .ok()
                .and_then(|items| {
                    items
                        .into_iter()
                        .rev()
                        .find(|it| {
                            it.item_type == "steer"
                                && it.content.as_deref() == Some(steer_s.as_str())
                        })
                        .map(|it| it.id)
                })
        })
        .await
        .map_err(|e| anyhow::anyhow!("Failed to join dialog load task: {e}"))?;

        if let Some(existing_id) = already_persisted_id {
            eprintln!(
                "CVH [agent]: Steer message already persisted as '{}', reusing.",
                existing_id
            );
        } else {
            let steer_message_id = if steer.contains("[ОТЧЕТ ОБ ИСПРАВЛЕНИЯХ / HANDOVER SUMMARY]")
            {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                use std::hash::{Hash, Hasher};
                steer.hash(&mut hasher);
                Some(format!("handover:{}:{:x}", config.task_id, hasher.finish()))
            } else {
                None
            };
            let root_c = config.repo_root.clone();
            let tid_c = config.task_id.clone();
            let steer_s = steer.to_string();
            let steer_imgs = config.steer_images.clone();
            let persisted_item = tokio::task::spawn_blocking(move || {
                persist_steer_message(
                    &root_c,
                    &tid_c,
                    &steer_s,
                    steer_imgs,
                    steer_message_id.as_deref(),
                )
                .map_err(anyhow::Error::msg)
            })
            .await
            .map_err(|e| anyhow::anyhow!("Failed to join steer persist task: {e}"))??;
            if let Some(item) = persisted_item {
                if let Some(app) = config.app_handle.as_ref() {
                    let payload = crate::events::TaskActivityEvent {
                        task_id: config.task_id.to_string(),
                        item: item.clone(),
                    };
                    app.publish(AppEvent::TaskActivity(payload.clone()));
                    app.publish(AppEvent::TaskDialog(payload));
                }
            }
        }
    }
    let root_c = config.repo_root.clone();
    let tid_c = config.task_id.clone();
    let (context_cursor, saved_context, sqlite_has_compacted) =
        tokio::task::spawn_blocking(move || {
            let cursor =
                crate::db::context_dialog_cursor(&root_c, &tid_c).map_err(anyhow::Error::msg)?;
            let saved = crate::db::load_conversation_context(&root_c, &tid_c)
                .map_err(anyhow::Error::msg)?;
            let has_compacted = crate::db::load_dialog_items(&root_c, &tid_c)
                .map(|items| items.iter().any(|it| it.item_type == "compacted"))
                .unwrap_or(false);
            Ok::<_, anyhow::Error>((cursor, saved, has_compacted))
        })
        .await
        .map_err(|e| anyhow::anyhow!("Failed to join context load task: {e}"))??;

    // 1. Check if an existing in-memory context already exists for this task_id
    let ctx_key = crate::commands::AppState::agent_key(&config.repo_root, &config.task_id);
    let in_memory_context = if saved_context.is_some()
        || context_cursor > 0
        || config.steer_prompt.is_some()
    {
        None
    } else if let Some(ref app) = config.app_handle {
        {
            let state = app.state();
            state.agent_contexts.lock().ok().and_then(|map| {
                map.get(&ctx_key)
                    .or_else(|| map.get(config.task_id.trim()))
                    .and_then(|cs| {
                        let guard = cs.lock().ok()?;
                        // Discard stale in-memory context if SQLite was compacted and in-memory is not
                        let in_memory_has_compacted = guard.messages.iter().any(|m| {
                            compactor::is_compacted_summary(&m.role, m.content.as_deref().unwrap_or(""))
                        });

                        if !in_memory_has_compacted && sqlite_has_compacted {
                            eprintln!("CVH [agent]: In-memory context is stale (missing compaction found in SQLite). Rebuilding from SQLite.");
                            return None;
                        }

                        if guard.messages.len() > 2 {
                            Some((guard.current_turn, guard.messages.clone()))
                        } else {
                            None
                        }
                    })
            })
        }
    } else {
        None
    };

    // 2. Check SQLite history if in-memory context is absent or <= 2 messages
    let sqlite_context = if in_memory_context.is_none() {
        if let Some(mut saved) = saved_context {
            let root_c = config.repo_root.clone();
            let tid_c = config.task_id.clone();
            let saved_cursor = saved.dialog_cursor;
            let pending = tokio::task::spawn_blocking(move || {
                crate::db::load_dialog_items_between(&root_c, &tid_c, saved_cursor, context_cursor)
                    .map_err(anyhow::Error::msg)
            })
            .await
            .map_err(|e| anyhow::anyhow!("Failed to join dialog load task: {e}"))??;
            let pending: Vec<_> = pending
                .into_iter()
                .filter(|item| crate::agent::sanitizer::is_dialog_item_replayable(item))
                .collect();
            append_messages_from_dialog(&mut saved.messages, &initial_user_prompt, &pending);
            Some((saved.turn, saved.messages))
        } else {
            let root_c = config.repo_root.clone();
            let tid_c = config.task_id.clone();
            let items_opt = tokio::task::spawn_blocking(move || {
                crate::db::load_dialog_items_between(&root_c, &tid_c, 0, context_cursor).ok()
            })
            .await
            .map_err(|e| anyhow::anyhow!("Failed to join dialog load task: {e}"))?;
            if let Some(dialog_items) = items_opt {
                let reconstructed = reconstruct_messages_from_dialog(
                    system_prompt,
                    &initial_user_prompt,
                    &dialog_items,
                );
                if reconstructed.len() > 2 {
                    Some((0, reconstructed))
                } else {
                    None
                }
            } else {
                None
            }
        }
    } else {
        None
    };

    // 3. Adopt existing messages or initialize fresh 2-message array
    let (starting_turn, mut messages) =
        if let Some((cur_turn, mut msgs)) = in_memory_context {
            eprintln!(
            "CVH [agent]: Adopting existing in-memory context ({} messages, turn {}) for task {}",
            msgs.len(), cur_turn, config.task_id
        );
            refresh_system_and_attachments(
                &mut msgs,
                system_prompt,
                &initial_user_prompt,
                config.task_attachments.as_ref(),
            );
            (cur_turn, msgs)
        } else if let Some((cur_turn, mut msgs)) = sqlite_context {
            eprintln!(
            "CVH [agent]: Adopting reconstructed SQLite dialogue context ({} messages) for task {}",
            msgs.len(), config.task_id
        );
            refresh_system_and_attachments(
                &mut msgs,
                system_prompt,
                &initial_user_prompt,
                config.task_attachments.as_ref(),
            );
            (cur_turn, msgs)
        } else {
            let initial_user_msg = if let Some(ref atts) = config.task_attachments {
                if !atts.is_empty() {
                    ChatMessage::user_with_images(initial_user_prompt, atts.clone())
                } else {
                    ChatMessage::user(initial_user_prompt)
                }
            } else {
                ChatMessage::user(initial_user_prompt)
            };
            (
                0,
                vec![
                    ChatMessage::system(system_prompt.to_string())
                        .with_cache_control(crate::llm::CacheControl::ephemeral()),
                    initial_user_msg.with_cache_control(crate::llm::CacheControl::ephemeral()),
                ],
            )
        };

    // 4. Sanitize any unclosed tool calls (e.g. from an aborted turn mid-tool execution)
    sanitize_unclosed_tool_calls(&mut messages);

    // 5b. Guard against Gemini HTTP 400 "Requests ending with a model turn are not supported"
    // when resuming a task without a steer prompt.
    if messages
        .last()
        .map(|m| m.role == Role::Assistant)
        .unwrap_or(false)
    {
        let stage_name =
            if let Ok(pipe) = crate::config::load_pipeline_config(&config.repo_root).await {
                pipe.stages
                    .into_iter()
                    .find(|c| c.id == config.stage_id)
                    .map(|c| c.title)
                    .unwrap_or_else(|| config.stage_id.clone())
            } else {
                config.stage_id.clone()
            };

        let resume_msg = format!(
            "### [ВОЗОБНОВЛЕНИЕ ЗАДАЧИ / TASK RESUMED]\nЗадача на этапе '{}' (роль: {}). Продолжай автономное выполнение задачи. Используй доступные инструменты.",
            stage_name, config.role
        );
        messages.push(ChatMessage::user(resume_msg));
    }

    // 6. Synchronize active context state with AppState
    let mut local_compaction_rev: u64 = 0;
    if let Some(ref app) = config.app_handle {
        {
            let state = app.state();
            if let Ok(mut map) = state.agent_contexts.lock() {
                let initial_rev = map
                    .get(&ctx_key)
                    .or_else(|| map.get(config.task_id.trim()))
                    .and_then(|cs| cs.lock().ok().map(|g| g.compaction_revision))
                    .unwrap_or(0);
                local_compaction_rev = initial_rev;
                map.insert(
                    ctx_key,
                    std::sync::Arc::new(std::sync::Mutex::new(compactor::AgentContextState {
                        current_turn: starting_turn,
                        messages: messages.clone(),
                        compaction_revision: initial_rev,
                    })),
                );
            }
        }
    }

    Ok((
        starting_turn,
        messages,
        context_cursor,
        local_compaction_rev,
    ))
}

pub async fn maybe_compact_turn_context<F>(
    config: &AgentSessionConfig,
    messages: &mut Vec<ChatMessage>,
    context_cursor: &mut i64,
    local_compaction_rev: &mut u64,
    completion_nudges: &mut usize,
    event_sink: &F,
) -> Result<()>
where
    F: Fn(crate::agent::types::AgentEvent),
{
    let context_window = config.context_window.unwrap_or(128_000) as usize;
    let compaction_threshold = context_window;
    let current_tokens = compactor::estimate_tokens(messages);

    if current_tokens >= compaction_threshold {
        let target_window = (context_window * 3) / 4;
        let condense_end = messages.len().saturating_sub(4);
        let llm_summary = if condense_end > 2 {
            let summary = compactor::condense_context_with_llm(
                &config.task_id,
                &messages[1..condense_end],
                &config.model,
                &config.base_url,
                config.api_key.as_deref(),
                Some(&config.task_title),
                Some(&config.task_description),
            )
            .await;
            if summary.trim().is_empty() {
                None
            } else {
                Some(summary)
            }
        } else {
            None
        };

        let mut summary_text_opt = llm_summary.clone();
        let mut compacted_count = 0usize;
        if let Some(ref summary) = llm_summary {
            let mut next_messages = Vec::with_capacity(messages.len() - (condense_end - 1) + 1);
            next_messages.push(messages[0].clone());
            next_messages.push(crate::llm::ChatMessage::user(format!(
                "# Compacted Context Summary\n\n{}",
                summary
            )));
            next_messages.extend_from_slice(&messages[condense_end..]);
            compacted_count = condense_end - 1;
            *messages = next_messages;
        }
        if compactor::estimate_tokens(messages) > target_window {
            let fallback_res =
                compactor::compact_conversation_to_target(messages, target_window, None);
            compacted_count += fallback_res.evaporated_tools_count;
            if summary_text_opt.is_none() && !fallback_res.preserved_state_summary.is_empty() {
                summary_text_opt = Some(fallback_res.preserved_state_summary);
            }
        }
        if compactor::estimate_tokens(messages) < current_tokens {
            let tokens_after = compactor::estimate_tokens(messages);
            let saved_tokens = current_tokens.saturating_sub(tokens_after);
            let stdout_msg = format!(
                "Контекст успешно сжат. Сохранено {} токенов. Контекст сокращен с {} до {} токенов.",
                saved_tokens, current_tokens, tokens_after
            );
            let tool_item_id = format!(
                "compact_context-{}-{}",
                config.task_id,
                chrono::Utc::now().timestamp_millis()
            );
            let tool_act_item = crate::db::ActivityItem {
                id: tool_item_id.clone(),
                item_type: "tool".to_string(),
                timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                content: None,
                tool: Some(serde_json::json!({
                    "id": &tool_item_id,
                    "toolName": "compact_context",
                    "timestamp": chrono::Local::now().format("%H:%M:%S").to_string(),
                    "durationMs": 0,
                    "status": "success",
                    "params": { "taskId": &config.task_id },
                    "stdout": &stdout_msg,
                })),
                duration_ms: Some(0.0),
                images: None,
            };

            let summary_text = summary_text_opt.unwrap_or_else(|| {
                "Dynamic context compaction: older turns condensed to preserve context window."
                    .to_string()
            });
            let compacted_item = crate::db::ActivityItem {
                id: format!(
                    "compacted-{}-{}",
                    config.task_id,
                    chrono::Utc::now().timestamp_millis()
                ),
                item_type: "compacted".to_string(),
                timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                content: Some(summary_text),
                tool: Some(serde_json::json!({
                    "compactedCount": compacted_count,
                    "savedTokens": saved_tokens,
                    "tokensBefore": current_tokens,
                    "tokensAfter": tokens_after,
                    "autoCompacted": true,
                    "contextWindow": context_window,
                })),
                duration_ms: None,
                images: None,
            };

            let root_c = config.repo_root.clone();
            let tid_c = config.task_id.clone();
            let existing_items = tokio::task::spawn_blocking(move || {
                crate::db::load_dialog_items(&root_c, &tid_c).unwrap_or_default()
            })
            .await
            .map_err(|e| anyhow::anyhow!("Failed to join dialog load task: {e}"))?;
            let archive_count = compactor::find_archive_split_index(&existing_items, messages);
            let ids_to_archive: Vec<String> = existing_items[..archive_count]
                .iter()
                .map(|it| it.id.clone())
                .collect();

            let root_p = config.repo_root.clone();
            let tid_p = config.task_id.clone();
            let compacted_p = compacted_item.clone();
            let tool_p = tool_act_item.clone();
            if let Err(e) = tokio::task::spawn_blocking(move || {
                crate::db::persist_compacted_dialog(
                    &root_p,
                    &tid_p,
                    &compacted_p,
                    Some(&tool_p),
                    &ids_to_archive,
                )
            })
            .await
            .map_err(|e| anyhow::anyhow!("Failed to join compaction persist task: {e}"))?
            {
                eprintln!("CVH [compactor]: Failed to persist compacted dialog: {}", e);
            }

            if crate::agent::steering::drain_pending_steers(config, messages, context_cursor, false)
                .await?
                .1
            {
                *completion_nudges = 0;
            }
            *local_compaction_rev += 1;

            if let Some(ref app) = config.app_handle {
                app.publish(AppEvent::AgentToolCall(crate::events::AgentToolCallEvent {
                    task_id: config.task_id.to_string(),
                    id: tool_item_id.to_string(),
                    name: "compact_context".to_string(),
                    arguments: serde_json::json!({ "taskId": &config.task_id }).to_string(),
                    batch: None,
                    status: None,
                }));
                app.publish(AppEvent::AgentToolResult(
                    crate::events::AgentToolResultEvent {
                        task_id: config.task_id.to_string(),
                        id: tool_item_id.to_string(),
                        name: "compact_context".to_string(),
                        result: stdout_msg.to_string(),
                        success: true,
                        duration_ms: None,
                        batch: None,
                    },
                ));
                app.publish(AppEvent::DialogUpdated(crate::events::DialogUpdatedEvent {
                    task_id: config.task_id.to_string(),
                    deleted_item_id: None,
                }));

                let ctx_key =
                    crate::commands::AppState::agent_key(&config.repo_root, &config.task_id);
                {
                    let state = app.state();
                    if let Ok(map) = state.agent_contexts.lock() {
                        if let Some(cs) =
                            map.get(&ctx_key).or_else(|| map.get(config.task_id.trim()))
                        {
                            if let Ok(mut guard) = cs.lock() {
                                guard.compaction_revision = *local_compaction_rev;
                                guard.messages = messages.clone();
                            }
                        }
                    }
                }
            }

            event_sink(crate::agent::types::AgentEvent::Compacted {
                saved_chars: saved_tokens * 4,
                estimated_saved_tokens: saved_tokens,
                evaporated_count: compacted_count,
                tokens_before: current_tokens,
                tokens_after,
            });
        }
    }

    Ok(())
}
