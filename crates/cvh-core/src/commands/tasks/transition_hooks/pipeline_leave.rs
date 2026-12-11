use crate::events::AppEvent;

use super::helpers::{build_task_hook_context, upsert_single_task};
use super::pipeline::TaskTransitionPipeline;
use crate::agent::Task;
use crate::commands::git::apply_worktree_from_hook_stdout;
use crate::commands::healing::task_id_matches;
use crate::commands::tasks::lifecycle::{normalize_hook_type, record_task_hook_result};
use crate::hooks::execute_hook_streaming;

impl<'a> TaskTransitionPipeline<'a> {
    /// Step: Execute source column `on_finish` / `on_leave` / `on_exit` hook.
    pub async fn run_on_leave(&self, task: &mut Task) -> Result<(), String> {
        let sc = match self.source_col {
            Some(c) => c,
            None => return Ok(()),
        };
        let (hook_key, hook_cfg) = if let Some(cfg) = sc.hooks.get("on_finish") {
            ("on_finish", cfg)
        } else if let Some(cfg) = sc.hooks.get("on_leave") {
            ("on_leave", cfg)
        } else if let Some(cfg) = sc.hooks.get("on_exit") {
            ("on_exit", cfg)
        } else {
            return Ok(());
        };

        let emit_hook_type = normalize_hook_type(hook_key);
        let hook_rel = hook_cfg.script();
        let hook_desc = hook_cfg.description();
        let hook_path =
            crate::config::resolve_hook_path(self.root, sc.persona.as_deref(), hook_rel);
        if let Some(app) = self.app_handle {
            app.publish(AppEvent::HookStart(crate::events::HookStartEvent {
                task_id: task.id.to_string(),
                stage_id: sc.id.to_string(),
                hook_type: emit_hook_type.to_string(),
                hook_name: hook_rel.to_string(),
                description: hook_desc.map(str::to_owned),
            }));
        }

        let hook_started_at = chrono::Utc::now().timestamp_millis();
        let ctx = build_task_hook_context(
            task,
            Some(sc.id.clone()),
            self.verdict.clone().or_else(|| task.verdict.clone()),
        );

        let hook_res = execute_hook_streaming(
            &hook_path,
            self.root,
            &ctx,
            None,
            self.app_handle,
            emit_hook_type,
            hook_rel,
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
                        &sc.id,
                        hook_key,
                        hook_rel,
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
                            stage_id: sc.id.to_string(),
                            hook_type: emit_hook_type.to_string(),
                            success: false,
                            exit_code: res.exit_code,
                            stdout: res.stdout.to_string(),
                            stderr: res.stderr.to_string(),
                            error: Some(err_details.to_string()),
                            hook_name: None,
                        }));
                    }

                    // on_finish is best-effort (GUIDE.md § 3.2): failure does NOT block transition
                    if hook_key == "on_finish" {
                        crate::logger::cvh_log(
                            Some(self.root),
                            "WARN",
                            "HOOK",
                            &format!("Best-effort on_finish hook '{}' failed for task '{}' (code {:?}): {}", hook_rel, task.id, res.exit_code, err_details),
                        );
                        apply_worktree_from_hook_stdout(task, &res.stdout);
                        let _ = upsert_single_task(self.root, task);
                        return Ok(());
                    }

                    let steer_content = format!(
                        "### [ОТКЛОНЕНО ХУКОМ / HOOK REJECTED: {}]\n\nХук на выходе из колонки '{}' завершился с ошибкой (код {:?}).\n\n**Лог ошибки:**\n```\n{}\n```\n\nИсправь указанную ошибку.",
                        hook_rel, sc.id, res.exit_code, err_details
                    );
                    let err_msg = format!(
                        "Хук {} '{}' отклонил переход (Exit code: {:?}):\n{}",
                        hook_key, hook_rel, res.exit_code, err_details
                    );
                    return self
                        .handle_rejection(task, &steer_content, err_msg, &err_details)
                        .await;
                }

                record_task_hook_result(
                    task,
                    &sc.id,
                    hook_key,
                    hook_rel,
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
                        stage_id: sc.id.to_string(),
                        hook_type: emit_hook_type.to_string(),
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
                    &sc.id,
                    hook_key,
                    hook_rel,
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
                        stage_id: sc.id.to_string(),
                        hook_type: emit_hook_type.to_string(),
                        success: false,
                        exit_code: None::<i32>,
                        stdout: "".to_string(),
                        stderr: err_details.to_string(),
                        error: Some(err_details.to_string()),
                        hook_name: None,
                    }));
                }

                if hook_key == "on_finish" {
                    crate::logger::cvh_log(
                        Some(self.root),
                        "WARN",
                        "HOOK",
                        &format!(
                            "Best-effort on_finish hook '{}' error for task '{}': {}",
                            hook_rel, task.id, err_details
                        ),
                    );
                    return Ok(());
                }

                let steer_content = format!(
                    "### [ОТКЛОНЕНО ХУКОМ / HOOK REJECTED: {}]\n\nОшибка запуска хука на выходе из колонки '{}': {}\n\nИсправь указанную ошибку.",
                    hook_rel, sc.id, err_details
                );
                let err_msg = format!(
                    "Хук {} '{}' ошибка исполнения: {}",
                    hook_key, hook_rel, err_details
                );
                self.handle_rejection(task, &steer_content, err_msg, &err_details)
                    .await
            }
        }
    }
}
