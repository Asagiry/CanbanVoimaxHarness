use crate::events::AppEvent;

use super::helpers::{build_task_hook_context, upsert_single_task};
use super::pipeline::TaskTransitionPipeline;
use crate::agent::Task;
use crate::commands::git::apply_worktree_from_hook_stdout;
use crate::commands::healing::task_id_matches;
use crate::commands::tasks::lifecycle::record_task_hook_result;
use crate::hooks::execute_hook_streaming;

impl<'a> TaskTransitionPipeline<'a> {
    /// Step: Execute target column `on_enter` custom hook script if configured.
    pub async fn run_on_enter(&self, task: &mut Task) -> Result<(), String> {
        let hook_cfg = match self.target_col.hooks.get("on_enter").cloned() {
            Some(cfg) => cfg,
            None => return Ok(()),
        };

        let hook_rel = hook_cfg.script().to_string();
        let hook_desc = hook_cfg.description().map(str::to_string);
        let hook_path = crate::config::resolve_hook_path(
            self.root,
            self.target_col.persona.as_deref(),
            &hook_rel,
        );
        if let Some(app) = self.app_handle {
            app.publish(AppEvent::HookStart(crate::events::HookStartEvent {
                task_id: task.id.to_string(),
                stage_id: self.target_col.id.to_string(),
                hook_type: "on_enter".to_string(),
                hook_name: hook_rel.to_string(),
                description: hook_desc.clone(),
            }));
        }

        let hook_started_at = chrono::Utc::now().timestamp_millis();
        let ctx = build_task_hook_context(
            task,
            Some(self.target_col.id.clone()),
            self.verdict.clone().or_else(|| task.verdict.clone()),
        );

        let hook_res = execute_hook_streaming(
            &hook_path,
            self.root,
            &ctx,
            None,
            self.app_handle,
            "on_enter",
            &hook_rel,
        )
        .await;
        let duration_ms = (chrono::Utc::now().timestamp_millis() - hook_started_at).max(0) as u64;

        match hook_res {
            Ok(res) => {
                if !res.success {
                    let err_details = if !res.stderr.trim().is_empty() {
                        res.stderr.trim().to_string()
                    } else if !res.stdout.trim().is_empty() {
                        res.stdout.trim().to_string()
                    } else {
                        format!("Exit code {:?}", res.exit_code)
                    };

                    record_task_hook_result(
                        task,
                        &self.target_col.id,
                        "on_enter",
                        &hook_rel,
                        hook_started_at,
                        duration_ms,
                        false,
                        res.exit_code,
                        &res.stdout,
                        &res.stderr,
                        Some(&err_details),
                    );

                    if let Some(app) = self.app_handle {
                        app.publish(AppEvent::HookFinish(crate::events::HookFinishEvent {
                            task_id: task.id.to_string(),
                            stage_id: self.target_col.id.to_string(),
                            hook_type: "on_enter".to_string(),
                            success: false,
                            exit_code: res.exit_code,
                            stdout: res.stdout.to_string(),
                            stderr: res.stderr.to_string(),
                            error: Some(err_details.to_string()),
                            hook_name: None,
                        }));
                    }

                    let steer_content = format!(
                        "### [ОТКЛОНЕНО ХУКОМ / HOOK REJECTED: {}]\n\nХук на входе в колонку '{}' завершился с ошибкой (код {:?}).\n\n**Лог ошибки:**\n```\n{}\n```\n\nИсправь указанную ошибку.",
                        hook_rel, self.target_col.id, res.exit_code, err_details
                    );
                    let err_msg = format!(
                        "Хук on_enter '{}' целевой колонки '{}' отклонил переход (Exit code: {:?}):\n{}",
                        hook_rel, self.target_col.id, res.exit_code, err_details
                    );
                    return self
                        .handle_rejection(task, &steer_content, err_msg, &err_details)
                        .await;
                }

                record_task_hook_result(
                    task,
                    &self.target_col.id,
                    "on_enter",
                    &hook_rel,
                    hook_started_at,
                    duration_ms,
                    true,
                    res.exit_code,
                    &res.stdout,
                    &res.stderr,
                    None,
                );

                if let Some(app) = self.app_handle {
                    app.publish(AppEvent::HookFinish(crate::events::HookFinishEvent {
                        task_id: task.id.to_string(),
                        stage_id: self.target_col.id.to_string(),
                        hook_type: "on_enter".to_string(),
                        success: true,
                        exit_code: res.exit_code,
                        stdout: res.stdout.to_string(),
                        stderr: res.stderr.to_string(),
                        error: None,
                        hook_name: None,
                    }));
                }

                apply_worktree_from_hook_stdout(task, &res.stdout);
                let _ = upsert_single_task(self.root, task);
                if let Some(app) = self.app_handle {
                    {
                        let state_ref = app.state();
                        if state_ref.is_same_root(self.root) {
                            let mut guard =
                                state_ref.tasks.lock().unwrap_or_else(|p| p.into_inner());
                            if let Some(t) =
                                guard.iter_mut().find(|t| task_id_matches(&t.id, &task.id))
                            {
                                t.worktree_path = task.worktree_path.clone();
                                t.branch = task.branch.clone();
                                t.hook_states = task.hook_states.clone();
                            }
                        }
                    }
                }
                Ok(())
            }
            Err(e) => {
                let err_details = e.to_string();
                record_task_hook_result(
                    task,
                    &self.target_col.id,
                    "on_enter",
                    &hook_rel,
                    hook_started_at,
                    duration_ms,
                    false,
                    None,
                    "",
                    &err_details,
                    Some(&err_details),
                );

                if let Some(app) = self.app_handle {
                    app.publish(AppEvent::HookFinish(crate::events::HookFinishEvent {
                        task_id: task.id.to_string(),
                        stage_id: self.target_col.id.to_string(),
                        hook_type: "on_enter".to_string(),
                        success: false,
                        exit_code: None::<i32>,
                        stdout: "".to_string(),
                        stderr: err_details.to_string(),
                        error: Some(err_details.to_string()),
                        hook_name: None,
                    }));
                }

                let steer_content = format!(
                    "### [ОТКЛОНЕНО ХУКОМ / HOOK REJECTED: {}]\n\nОшибка запуска хука на входе в колонку '{}': {}\n\nИсправь указанную ошибку.",
                    hook_rel, self.target_col.id, err_details
                );
                let err_msg = format!(
                    "Хук on_enter '{}' целевой колонки '{}' ошибка исполнения: {}",
                    hook_rel, self.target_col.id, err_details
                );
                self.handle_rejection(task, &steer_content, err_msg, &err_details)
                    .await
            }
        }
    }
}
