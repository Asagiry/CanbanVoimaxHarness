//! Child Subtask Stage Advancement Logic (Case A: § 2.2 & § 2.7)

use crate::events::AppEvent;

use crate::service::CoreContext;
use chrono::Utc;
use std::path::Path;

use super::move_stage::internal_move_task_stage;
use super::transition_hooks::{
    auto_complete_task_todos, format_handover_steer_prompt, format_stage_summary_activity,
    sync_single_task_in_app_state, upsert_single_task,
};
use crate::agent::Task;
use crate::commands::dialogs::append_task_dialog_activity;
use crate::commands::tasks::healing::{stage_id_matches, task_id_matches};
use crate::commands::tasks::lifecycle::internal_create_subtask_with_hook_states;
use crate::commands::tasks::storage::load_tasks_from_disk;
use crate::commands::tasks::timing::freeze_stage_duration;
use crate::config::PipelineStage;

#[allow(clippy::too_many_arguments)]
pub async fn handle_child_subtask_advance(
    root: &Path,
    current_task: &Task,
    target_col: &PipelineStage,
    source_col: Option<&PipelineStage>,
    is_terminal: bool,
    summary: &str,
    effective_verdict: Option<&str>,
    app_handle: Option<&CoreContext>,
    tasks: &mut Vec<Task>,
    parent_id: &str,
) -> Result<String, String> {
    let subtask_id = current_task.id.clone();

    let parent_task = tasks
        .iter()
        .find(|t| task_id_matches(&t.id, parent_id))
        .cloned()
        .ok_or_else(|| format!("Parent task {} not found", parent_id))?;

    if is_terminal {
        // 1. Mark this subtask as done
        if let Some(sub) = tasks
            .iter_mut()
            .find(|t| task_id_matches(&t.id, &subtask_id))
        {
            sub.status = Some("done".to_string());
            if sub.verdict.is_none() && effective_verdict.is_some() {
                sub.verdict = effective_verdict.map(|s| s.to_string());
            }
            if sub.completed_at.is_none() {
                sub.completed_at = Some(Utc::now().timestamp_millis());
            }
            sub.updated_at = Utc::now().timestamp_millis();
            auto_complete_task_todos(root, sub, app_handle);
            let _ = upsert_single_task(root, sub);
            sync_single_task_in_app_state(root, sub, app_handle);
        }
        if let Some(app) = app_handle {
            let project_path_str = root.to_string_lossy().to_string();
            if let Some(sub) = tasks.iter().find(|t| task_id_matches(&t.id, &subtask_id)) {
                app.publish(AppEvent::TaskUpdated(crate::events::TaskUpdatedEvent {
                    task_id: None,
                    task: Some(sub.clone()),
                    todos: None,
                    project_path: Some(project_path_str.to_string()),
                }));
            }
        }

        let sub_summary_content = format_stage_summary_activity(
            &current_task.stage_id,
            Some(&current_task.title),
            summary,
        );
        let _ = append_task_dialog_activity(
            root,
            &subtask_id,
            "summary",
            &sub_summary_content,
            app_handle,
        )
        .await;

        let updated_parent = internal_move_task_stage(
            root,
            parent_id,
            &target_col.id,
            Some("APPROVED".to_string()),
            Some("done".to_string()),
            Some(summary.to_string()),
            app_handle,
            true,
            None,
        )
        .await?;

        let mut final_tasks = load_tasks_from_disk(root).await;
        for t in final_tasks.iter_mut() {
            if task_id_matches(&t.id, parent_id) {
                t.waiting_for_subtask_id = None;
                t.status = Some("done".to_string());
                if t.completed_at.is_none() {
                    t.completed_at = Some(Utc::now().timestamp_millis());
                }
                t.stage_id = target_col.id.clone();
                if t.stage_entered_at.is_none() {
                    t.stage_entered_at = Some(Utc::now().timestamp_millis());
                }
                t.updated_at = Utc::now().timestamp_millis();
                auto_complete_task_todos(root, t, app_handle);
                let _ = upsert_single_task(root, t);
                sync_single_task_in_app_state(root, t, app_handle);
            }
            if t.parent_id.as_deref() == Some(parent_id) {
                t.status = Some("done".to_string());
                t.collapsed = Some(true);
                if t.completed_at.is_none() {
                    t.completed_at = Some(Utc::now().timestamp_millis());
                }
                t.updated_at = Utc::now().timestamp_millis();
                auto_complete_task_todos(root, t, app_handle);
                let _ = upsert_single_task(root, t);
                sync_single_task_in_app_state(root, t, app_handle);
            }
        }
        if let Some(app) = app_handle {
            let project_path_str = root.to_string_lossy().to_string();
            if let Some(parent) = final_tasks
                .iter()
                .find(|t| task_id_matches(&t.id, parent_id))
            {
                app.publish(AppEvent::TaskUpdated(crate::events::TaskUpdatedEvent {
                    task_id: None,
                    task: Some(parent.clone()),
                    todos: None,
                    project_path: Some(project_path_str.to_string()),
                }));
            }
            app.publish(AppEvent::TasksUpdated(crate::events::TasksUpdatedEvent {
                task_id: None,
                tasks: Some(final_tasks.clone()),
                project_path: Some(project_path_str.to_string()),
            }));
            app.publish(AppEvent::TaskAdvanced(crate::events::TaskAdvancedEvent {
                task_id: parent_id.to_string(),
                source_task_id: subtask_id.to_string(),
                target_task_id: parent_id.to_string(),
                source_stage_id: source_col
                    .as_ref()
                    .map(|c| c.id.as_str())
                    .unwrap_or(current_task.stage_id.as_str())
                    .to_string(),
                source_stage_title: source_col
                    .as_ref()
                    .map(|c| c.title.as_str())
                    .unwrap_or(current_task.stage_id.as_str())
                    .to_string(),
                target_stage_id: target_col.id.to_string(),
                target_stage_title: target_col.title.to_string(),
                is_terminal: true,
                summary: summary.to_string(),
                project_path: Some(project_path_str.to_string()),
            }));
        }

        return Ok(format!(
            "УСПЕШНО: Задача {} завершена в терминальной колонке '{}' ({}), статус: {}",
            parent_id,
            target_col.id,
            target_col.title,
            updated_parent.status.as_deref().unwrap_or("done")
        ));
    }

    let existing_target_sub = tasks
        .iter()
        .filter(|t| {
            t.parent_id
                .as_deref()
                .is_some_and(|p| task_id_matches(p, parent_id))
                && stage_id_matches(&t.stage_id, &target_col.id)
                && !task_id_matches(&t.id, &subtask_id)
                && t.collapsed != Some(true)
        })
        .max_by_key(|t| (t.subtask_index.unwrap_or(0), t.created_at))
        .cloned();

    if let Some(existing_sub) = existing_target_sub {
        let target_has_autorun = target_col.persona.is_some() || target_col.auto_run == Some(true);
        let next_status = if target_has_autorun {
            "running"
        } else {
            "idle"
        };

        // 1. Mark current subtask as done
        if let Some(sub) = tasks
            .iter_mut()
            .find(|t| task_id_matches(&t.id, &subtask_id))
        {
            sub.status = Some("done".to_string());
            if sub.completed_at.is_none() {
                sub.completed_at = Some(Utc::now().timestamp_millis());
            }
            sub.updated_at = Utc::now().timestamp_millis();
            auto_complete_task_todos(root, sub, app_handle);
            let _ = upsert_single_task(root, sub);
            sync_single_task_in_app_state(root, sub, app_handle);
        }

        // 2. Update parent task waiting_for_subtask_id
        if let Some(parent) = tasks.iter_mut().find(|t| task_id_matches(&t.id, parent_id)) {
            parent.waiting_for_subtask_id = Some(existing_sub.id.clone());
            parent.status = Some("done".to_string());
            freeze_stage_duration(parent, Utc::now().timestamp_millis());
            parent.updated_at = Utc::now().timestamp_millis();
            let _ = upsert_single_task(root, parent);
            sync_single_task_in_app_state(root, parent, app_handle);
        }

        // 3. Reactivate existing target subtask
        if let Some(target_sub) = tasks
            .iter_mut()
            .find(|t| task_id_matches(&t.id, &existing_sub.id))
        {
            target_sub.status = Some(next_status.to_string());
            target_sub.verdict = None;
            target_sub.completed_at = None;
            target_sub.handover_summary = Some(summary.to_string());
            target_sub.updated_at = Utc::now().timestamp_millis();
            let _ = upsert_single_task(root, target_sub);
            sync_single_task_in_app_state(root, target_sub, app_handle);
        }

        let sub_summary_content = format_stage_summary_activity(
            &current_task.stage_id,
            Some(&current_task.title),
            summary,
        );
        let _ = append_task_dialog_activity(
            root,
            &subtask_id,
            "summary",
            &sub_summary_content,
            app_handle,
        )
        .await;

        let handover_prompt = format_handover_steer_prompt(summary);
        if !target_has_autorun {
            let _ = append_task_dialog_activity(
                root,
                &existing_sub.id,
                "steer",
                &handover_prompt,
                app_handle,
            )
            .await;
        }

        if let Some(app) = app_handle {
            let project_path_str = root.to_string_lossy().to_string();
            if let Some(sub) = tasks.iter().find(|t| task_id_matches(&t.id, &subtask_id)) {
                app.publish(AppEvent::TaskUpdated(crate::events::TaskUpdatedEvent {
                    task_id: None,
                    task: Some(sub.clone()),
                    todos: None,
                    project_path: Some(project_path_str.to_string()),
                }));
            }
            if let Some(parent) = tasks.iter().find(|t| task_id_matches(&t.id, parent_id)) {
                app.publish(AppEvent::TaskUpdated(crate::events::TaskUpdatedEvent {
                    task_id: None,
                    task: Some(parent.clone()),
                    todos: None,
                    project_path: Some(project_path_str.to_string()),
                }));
            }
            if let Some(target_sub) = tasks
                .iter()
                .find(|t| task_id_matches(&t.id, &existing_sub.id))
            {
                app.publish(AppEvent::TaskUpdated(crate::events::TaskUpdatedEvent {
                    task_id: None,
                    task: Some(target_sub.clone()),
                    todos: None,
                    project_path: Some(project_path_str.to_string()),
                }));
            }
            app.publish(AppEvent::TasksUpdated(crate::events::TasksUpdatedEvent {
                task_id: None,
                tasks: Some(tasks.clone()),
                project_path: Some(project_path_str.to_string()),
            }));
            app.publish(AppEvent::TaskAdvanced(crate::events::TaskAdvancedEvent {
                task_id: parent_id.to_string(),
                source_task_id: subtask_id.to_string(),
                target_task_id: existing_sub.id.to_string(),
                source_stage_id: source_col
                    .as_ref()
                    .map(|c| c.id.as_str())
                    .unwrap_or(current_task.stage_id.as_str())
                    .to_string(),
                source_stage_title: source_col
                    .as_ref()
                    .map(|c| c.title.as_str())
                    .unwrap_or(current_task.stage_id.as_str())
                    .to_string(),
                target_stage_id: target_col.id.to_string(),
                target_stage_title: target_col.title.to_string(),
                is_terminal: false,
                summary: summary.to_string(),
                project_path: Some(project_path_str.to_string()),
            }));

            if target_has_autorun {
                app.publish(AppEvent::AgentAutorun(crate::events::AgentAutorunEvent {
                    task_id: existing_sub.id.to_string(),
                    prompt: Some(handover_prompt.to_string()),
                    project_path: Some(project_path_str.to_string()),
                }));
            }
        }

        Ok(format!(
            "УСПЕШНО: Возобновлена существующая подзадача {} ({}) для задачи {}",
            existing_sub.id, target_col.title, parent_id
        ))
    } else {
        // 1. Mark this subtask as done
        if let Some(sub) = tasks
            .iter_mut()
            .find(|t| task_id_matches(&t.id, &subtask_id))
        {
            sub.status = Some("done".to_string());
            if sub.completed_at.is_none() {
                sub.completed_at = Some(Utc::now().timestamp_millis());
            }
            sub.updated_at = Utc::now().timestamp_millis();
            auto_complete_task_todos(root, sub, app_handle);
            let _ = upsert_single_task(root, sub);
            sync_single_task_in_app_state(root, sub, app_handle);
        }
        if let Some(app) = app_handle {
            let project_path_str = root.to_string_lossy().to_string();
            if let Some(sub) = tasks.iter().find(|t| task_id_matches(&t.id, &subtask_id)) {
                app.publish(AppEvent::TaskUpdated(crate::events::TaskUpdatedEvent {
                    task_id: None,
                    task: Some(sub.clone()),
                    todos: None,
                    project_path: Some(project_path_str.to_string()),
                }));
            }
        }

        let sub_summary_content = format_stage_summary_activity(
            &current_task.stage_id,
            Some(&current_task.title),
            summary,
        );
        let _ = append_task_dialog_activity(
            root,
            &subtask_id,
            "summary",
            &sub_summary_content,
            app_handle,
        )
        .await;

        let next_subtask = internal_create_subtask_with_hook_states(
            root,
            parent_id,
            Some(&target_col.id),
            Some(&format!("{} ({})", parent_task.title, target_col.title)),
            Some(summary),
            app_handle,
            current_task.hook_states.clone(),
        )
        .await?;

        let next_subtask_id = next_subtask.id.clone();

        if let Some(app) = app_handle {
            app.publish(AppEvent::TaskAdvanced(crate::events::TaskAdvancedEvent {
                task_id: parent_id.to_string(),
                source_task_id: subtask_id.to_string(),
                target_task_id: next_subtask_id.to_string(),
                source_stage_id: source_col
                    .as_ref()
                    .map(|c| c.id.as_str())
                    .unwrap_or(current_task.stage_id.as_str())
                    .to_string(),
                source_stage_title: source_col
                    .as_ref()
                    .map(|c| c.title.as_str())
                    .unwrap_or(current_task.stage_id.as_str())
                    .to_string(),
                target_stage_id: target_col.id.to_string(),
                target_stage_title: target_col.title.to_string(),
                is_terminal: false,
                summary: summary.to_string(),
                project_path: None,
            }));
        }

        Ok(format!(
            "УСПЕШНО: Создана подзадача {} ({}) для задачи {}",
            next_subtask_id, target_col.title, parent_id
        ))
    }
}
