#[cfg(windows)]
use super::process::CREATE_NO_WINDOW;
use super::process::{
    build_windows_cmd_raw_arg, kill_process_tree, quote_windows_path,
    resolve_powershell_executable, ProcessTreeGuard, MAX_PIPE_CAPTURE_BYTES,
};
use crate::events::AppEvent;
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::Mutex;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct HookContext {
    pub task_id: String,
    pub task_title: String,
    pub worktree_path: String,
    pub branch: String,
    #[serde(default)]
    pub verdict: Option<String>,
    #[serde(default)]
    pub stage_id: Option<String>,
    #[serde(default)]
    pub board_id: Option<String>,
    #[serde(default)]
    pub extra_env: HashMap<String, String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct HookExecutionResult {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Executes a hook script (.bat, .cmd, .ps1, .sh) with environment variables injected.
pub async fn execute_hook(
    script_path: impl AsRef<Path>,
    working_dir: impl AsRef<Path>,
    context: &HookContext,
    timeout: Option<Duration>,
) -> Result<HookExecutionResult> {
    execute_hook_streaming(script_path, working_dir, context, timeout, None, "", "").await
}

/// Executes a hook script and optionally streams `hook:output` events while it runs.
pub async fn execute_hook_streaming(
    script_path: impl AsRef<Path>,
    working_dir: impl AsRef<Path>,
    context: &HookContext,
    timeout: Option<Duration>,
    app_handle: Option<&crate::service::CoreContext>,
    hook_type: &str,
    hook_name: &str,
) -> Result<HookExecutionResult> {
    let script = script_path.as_ref();
    let cwd = working_dir.as_ref();

    if !script.exists() {
        bail!("Hook script does not exist at {:?}", script);
    }

    let extension = script
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();

    let mut cmd = match extension.as_str() {
        "bat" | "cmd" => {
            #[cfg(target_os = "windows")]
            {
                let mut c = Command::new("cmd.exe");
                let quoted_script = quote_windows_path(script);
                let call_cmd = format!("call {}", quoted_script);
                c.raw_arg("/D");
                c.raw_arg("/S");
                c.raw_arg("/C");
                c.raw_arg(build_windows_cmd_raw_arg(&call_cmd)?);
                c
            }
            #[cfg(not(target_os = "windows"))]
            {
                let mut c = Command::new("sh");
                c.arg(script);
                c
            }
        }
        "ps1" => {
            let exe = resolve_powershell_executable();
            let mut c = Command::new(exe);
            c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(script);
            c
        }
        "py" => {
            let mut c = Command::new("python");
            c.arg(script);
            c
        }
        "sh" => {
            let mut c = Command::new("sh");
            c.arg(script);
            c
        }
        _ => {
            // Default direct invocation
            Command::new(script)
        }
    };

    cmd.current_dir(cwd);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    // Inject CVH environment variables
    cmd.env("CVH_TASK_ID", &context.task_id);
    cmd.env("CVH_TASK_TITLE", &context.task_title);
    cmd.env("CVH_WORKTREE_PATH", &context.worktree_path);
    cmd.env("CVH_BRANCH", &context.branch);
    if let Some(v) = &context.verdict {
        cmd.env("CVH_VERDICT", v);
    }
    if let Some(stage) = &context.stage_id {
        cmd.env("CVH_STAGE_ID", stage);
    }
    if let Some(board) = &context.board_id {
        cmd.env("CVH_BOARD_ID", board);
    }
    for (k, v) in &context.extra_env {
        cmd.env(k, v);
    }

    // Inject shared CARGO_TARGET_DIR to avoid cold compilations in worktrees
    if !context.extra_env.contains_key("CARGO_TARGET_DIR") {
        if let Ok(existing) = std::env::var("CARGO_TARGET_DIR") {
            if !existing.trim().is_empty() {
                cmd.env("CARGO_TARGET_DIR", existing);
            }
        } else {
            let abs_script = if script.is_absolute() {
                script.to_path_buf()
            } else {
                std::env::current_dir()
                    .unwrap_or_else(|_| PathBuf::from("."))
                    .join(script)
            };
            let mut resolved_target = None;
            for ancestor in abs_script.ancestors() {
                if ancestor.file_name().and_then(|n| n.to_str()) == Some(".cvh") {
                    if let Some(repo_root) = ancestor.parent() {
                        resolved_target = Some(repo_root.join("src-tauri").join("target"));
                        break;
                    }
                }
            }
            if resolved_target.is_none() {
                let abs_cwd = if cwd.is_absolute() {
                    cwd.to_path_buf()
                } else {
                    std::env::current_dir()
                        .unwrap_or_else(|_| PathBuf::from("."))
                        .join(cwd)
                };
                for ancestor in abs_cwd.ancestors() {
                    if ancestor.file_name().and_then(|n| n.to_str()) == Some("worktrees") {
                        if let Some(repo_root) = ancestor.parent() {
                            resolved_target = Some(repo_root.join("src-tauri").join("target"));
                            break;
                        }
                    }
                }
            }
            if let Some(target) = resolved_target {
                cmd.env("CARGO_TARGET_DIR", target);
            }
        }
    }

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to spawn hook script {:?}", script))?;
    let pid = child.id();
    let mut tree_guard = ProcessTreeGuard::new(pid);

    let stdout_pipe = child.stdout.take().context("Failed to open child stdout")?;
    let stderr_pipe = child.stderr.take().context("Failed to open child stderr")?;

    let timeout_duration = timeout.unwrap_or(Duration::from_secs(180));

    let shared_logs: Arc<Mutex<(String, String)>> =
        Arc::new(Mutex::new((String::new(), String::new())));
    let last_emit: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));

    async fn drain_pipe_streaming<R: tokio::io::AsyncRead + Unpin>(
        mut pipe: R,
        is_stderr: bool,
        shared_logs: Arc<Mutex<(String, String)>>,
        last_emit: Arc<Mutex<Option<Instant>>>,
        app_handle: Option<&crate::service::CoreContext>,
        task_id: &str,
        stage_id: Option<&str>,
        hook_type: &str,
        hook_name: &str,
    ) {
        let mut buf = [0u8; 4096];
        let mut raw_total = Vec::new();
        let mut truncated = false;
        loop {
            match pipe.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let remaining = MAX_PIPE_CAPTURE_BYTES.saturating_sub(raw_total.len());
                    if remaining > 0 {
                        let take = n.min(remaining);
                        raw_total.extend_from_slice(&buf[..take]);
                        if take < n {
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                    let mut text = crate::agent::decode_output_bytes(&raw_total);
                    if truncated {
                        text.push_str("\n... [Output truncated: exceeded 4 MiB capture limit]");
                    }
                    let (out_snap, err_snap) = {
                        let mut guard = shared_logs.lock().await;
                        if is_stderr {
                            guard.1 = text;
                        } else {
                            guard.0 = text;
                        }
                        (guard.0.clone(), guard.1.clone())
                    };
                    if let Some(app) = app_handle {
                        let should_emit = {
                            let mut ts = last_emit.lock().await;
                            let now = Instant::now();
                            if ts
                                .map(|t| now.duration_since(t) >= Duration::from_millis(150))
                                .unwrap_or(true)
                            {
                                *ts = Some(now);
                                true
                            } else {
                                false
                            }
                        };
                        if should_emit {
                            app.publish(AppEvent::HookOutput(crate::events::HookOutputEvent {
                                task_id: task_id.to_string(),
                                stage_id: stage_id.map(str::to_owned),
                                hook_type: hook_type.to_string(),
                                hook_name: hook_name.to_string(),
                                stdout: out_snap.to_string(),
                                stderr: err_snap.to_string(),
                            }));
                        }
                    }
                }
                Err(_) => break,
            }
        }
        if let Some(app) = app_handle {
            let guard = shared_logs.lock().await;
            if !guard.0.is_empty() || !guard.1.is_empty() {
                app.publish(AppEvent::HookOutput(crate::events::HookOutputEvent {
                    task_id: task_id.to_string(),
                    stage_id: stage_id.map(str::to_owned),
                    hook_type: hook_type.to_string(),
                    hook_name: hook_name.to_string(),
                    stdout: guard.0.to_string(),
                    stderr: guard.1.to_string(),
                }));
            }
        }
    }

    let stage_ref = context.stage_id.as_deref();
    let run_task = async {
        let stdout_drain = drain_pipe_streaming(
            stdout_pipe,
            false,
            Arc::clone(&shared_logs),
            Arc::clone(&last_emit),
            app_handle,
            &context.task_id,
            stage_ref,
            hook_type,
            hook_name,
        );
        let stderr_drain = drain_pipe_streaming(
            stderr_pipe,
            true,
            Arc::clone(&shared_logs),
            Arc::clone(&last_emit),
            app_handle,
            &context.task_id,
            stage_ref,
            hook_type,
            hook_name,
        );

        tokio::join!(stdout_drain, stderr_drain);
        let status = child.wait().await?;
        tree_guard.disarm();
        let (stdout_str, stderr_str) = {
            let guard = shared_logs.lock().await;
            (guard.0.clone(), guard.1.clone())
        };
        Ok::<HookExecutionResult, anyhow::Error>(HookExecutionResult {
            success: status.success(),
            exit_code: status.code(),
            stdout: stdout_str,
            stderr: stderr_str,
        })
    };

    tokio::select! {
        res = run_task => res,
        _ = tokio::time::sleep(timeout_duration) => {
            if let Some(p) = pid {
                kill_process_tree(p).await;
                tree_guard.disarm();
            }
            let _ = child.kill().await;
            bail!("Hook script {:?} timed out after {:?}", script, timeout_duration)
        }
    }
}
