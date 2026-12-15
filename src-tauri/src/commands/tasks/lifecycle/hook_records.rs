use crate::agent::Task;

/// Normalizes hook moments to the canonical `on_enter` contract (exit/leave hooks are removed).
pub fn normalize_hook_type(_hook_type: &str) -> &'static str {
    "on_enter"
}

#[allow(clippy::too_many_arguments)]
pub fn record_task_hook_result(
    task: &mut Task,
    stage_id: &str,
    hook_type: &str,
    hook_name: &str,
    started_at: i64,
    duration_ms: u64,
    success: bool,
    exit_code: Option<i32>,
    stdout: &str,
    stderr: &str,
    error: Option<&str>,
) {
    let hook_type = normalize_hook_type(hook_type);
    let mut map: serde_json::Map<String, serde_json::Value> = task
        .hook_states
        .as_ref()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();

    map.insert(
        hook_type.to_string(),
        serde_json::json!({
            "hookName": hook_name,
            "stageId": stage_id,
            "hookType": hook_type,
            "status": if success { "success" } else { "failed" },
            "startedAt": started_at,
            "durationMs": duration_ms,
            "exitCode": exit_code,
            "stdout": stdout,
            "stderr": stderr,
            "error": error,
        }),
    );

    task.hook_states = Some(serde_json::Value::Object(map));
}
