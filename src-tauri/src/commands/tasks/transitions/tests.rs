//! Tests for Task Transitions & Lost Update Prevention

use super::*;
use crate::agent::Task;
use crate::commands::tasks::storage::load_tasks_from_disk;
use super::transition_hooks::upsert_single_task;

fn sample_task(id: &str, stage_id: &str, status: &str) -> Task {
    Task {
        id: id.to_string(),
        title: format!("Title {}", id),
        description: format!("Desc {}", id),
        stage_id: stage_id.to_string(),
        board_id: Some("default".to_string()),
        worktree_path: None,
        branch: None,
        base_branch: None,
        verdict: None,
        custom_flow: None,
        status: Some(status.to_string()),
        model: None,
        provider_id: None,
        reasoning_effort: None,
        parent_id: None,
        subtask_index: None,
        waiting_for_subtask_id: None,
        handover_summary: None,
        cover_image: None,
        attachments: None,
        todos: None,
        priority: None,
        tags: None,
        current_tokens: None,
        skip_worktree: Some(true),
        created_at: 1000,
        updated_at: 1000,
        stage_entered_at: Some(1000),
        completed_at: None,
        position: Some(1000.0),
        hook_states: None,
        project_path: None,
        stage_durations: None,
        total_elapsed: None,
        collapsed: None,
    }
}

#[tokio::test]
async fn manual_stage_waits_for_user_move_and_cannot_be_skipped() {
    let root = std::env::temp_dir().join(format!("cvh_manual_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join(".cvh")).expect("create config");
    let boards = serde_json::json!({
        "activeBoardId":"default", "boards":[{"id":"default","name":"Dev","stages":[
            {"id":"backlog","title":"Backlog","isIntake":true},
            {"id":"plan","title":"Plan","persona":"planner"},
            {"id":"dev","title":"Dev","persona":"developer"},
            {"id":"qa","title":"Manual QA","persona":null,"autoRun":false},
            {"id":"review","title":"Review","persona":"reviewer"},
            {"id":"ready","title":"Ready","terminal":true}
        ]}]
    });
    std::fs::write(root.join(".cvh/boards.json"), boards.to_string()).expect("write board");
    let id = "CVH-100";
    upsert_single_task(&root, &mut sample_task(id, "dev", "running")).expect("seed task");
    assert!(internal_advance_task_to_stage(&root, id, Some("ready"), "skip", None).await.is_err());
    internal_advance_task(&root, id, "verify build", None).await.expect("enter manual QA");
    assert!(internal_advance_task(&root, id, "retry", None).await.is_err());
    let tasks = load_tasks_from_disk(&root).await;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].stage_id, "qa");
    assert_eq!(tasks[0].status.as_deref(), Some("idle"));
    assert_eq!(tasks[0].handover_summary.as_deref(), Some("verify build"));
    assert!(tasks[0].completed_at.is_none());
    let returned = internal_move_task_stage(&root, id, "dev", None, None, None, None, false, None)
        .await.expect("user can request changes");
    assert_eq!(returned.status.as_deref(), Some("running"));
    internal_advance_task(&root, id, "fixed", None).await.expect("return to QA");
    let moved = internal_move_task_stage(&root, id, "review", None, None, None, None, false, None)
        .await.expect("user can move to review");
    assert_eq!(moved.status.as_deref(), Some("running"));

    // Review first, then human acceptance of the reviewer's card.
    let mut boards = boards;
    boards["boards"][0]["stages"].as_array_mut().expect("stages").swap(3, 4);
    #[cfg(windows)]
    let (script, check) = ("accept.ps1", r#"
        if ($env:CVH_USER_MOVE -ne 'true' -or $env:CVH_SOURCE_STAGE_ID -ne 'qa' -or
            $env:CVH_TARGET_STAGE_ID -ne 'ready' -or $env:CVH_ROOT_TASK_ID -ne 'CVH-101' -or
            $env:CVH_VERDICT -ne 'APPROVED') { exit 1 }
        Set-Content accepted.txt $env:CVH_TASK_ID
    "#);
    #[cfg(not(windows))]
    let (script, check) = ("accept.sh", r#"#!/bin/sh
        test "$CVH_USER_MOVE:$CVH_SOURCE_STAGE_ID:$CVH_TARGET_STAGE_ID:$CVH_ROOT_TASK_ID:$CVH_VERDICT" = true:qa:ready:CVH-101:APPROVED || exit 1
        echo "$CVH_TASK_ID" > accepted.txt
    "#);
    std::fs::write(root.join(script), check).expect("write acceptance hook");
    boards["boards"][0]["stages"][5]["hooks"] = serde_json::json!({
        "on_enter": {"script":script, "timeoutSeconds":30}
    });
    std::fs::write(root.join(".cvh/boards.json"), boards.to_string()).expect("update board");
    let parent = "CVH-101";
    upsert_single_task(&root, &mut sample_task(parent, "plan", "running")).expect("seed plan");
    internal_advance_task(&root, parent, "plan", None).await.expect("delegate to developer");
    internal_advance_task(&root, "CVH-101.1", "changes", None).await.expect("request review");
    let reviewer = "CVH-101.2";
    internal_advance_task(&root, reviewer, "approved", None).await.expect("handoff to QA");
    assert!(internal_advance_task(&root, reviewer, "retry", None).await.is_err());
    let tasks = load_tasks_from_disk(&root).await;
    let waiting = tasks.iter().find(|t| t.id == reviewer).expect("review card");
    assert_eq!(waiting.stage_id, "qa");
    assert_eq!(waiting.status.as_deref(), Some("idle"));
    assert_eq!(waiting.verdict.as_deref(), Some("APPROVED"));
    assert_eq!(tasks.iter().find(|t| t.id == parent).expect("plan waiting").waiting_for_subtask_id.as_deref(), Some(reviewer));
    let returned = internal_move_task_stage(&root, reviewer, "dev", None, None, None, None, false, None)
        .await.expect("manual QA found a problem");
    assert!(returned.verdict.is_none());
    internal_advance_task(&root, reviewer, "fixed", None).await.expect("review again");
    let tasks = load_tasks_from_disk(&root).await;
    let reviewer = tasks.iter().find(|t| t.stage_id == "review" && t.parent_id.as_deref() == Some(parent))
        .expect("review restarted").id.as_str();
    internal_advance_task(&root, reviewer, "approved", None).await.expect("back to QA");
    assert!(!root.join("accepted.txt").exists());
    internal_move_task_stage(&root, reviewer, "ready", None, None, None, None, false, None)
        .await.expect("user accepts child");
    assert_eq!(std::fs::read_to_string(root.join("accepted.txt")).expect("hook ran").trim(), reviewer);
    let tasks = load_tasks_from_disk(&root).await;
    let plan = tasks.iter().find(|t| t.id == parent).expect("parent retained");
    assert_eq!(plan.stage_id, "ready");
    assert!(plan.completed_at.is_some());
    assert!(plan.waiting_for_subtask_id.is_none());
}

#[tokio::test]
async fn move_task_stage_preserves_concurrent_task_updates_during_on_enter_hook() {
    let root_buf = std::env::temp_dir().join(format!("cvh_transitions_lost_update_{}", uuid::Uuid::new_v4()));
    let root = root_buf.as_path();
    std::fs::create_dir_all(root.join(".cvh")).expect("create .cvh");

    // Create an on_enter script that concurrently updates CVH-002 in SQLite while CVH-001's hook is running
    #[cfg(windows)]
    let script_name = "concurrent_update.ps1";
    #[cfg(not(windows))]
    let script_name = "concurrent_update.sh";

    let script_path = root.join(".cvh").join(script_name);
    #[cfg(windows)]
    std::fs::write(
        &script_path,
        "Start-Sleep -Milliseconds 200\r\nWrite-Output 'hook-ran'\r\n",
    )
    .expect("write hook");
    #[cfg(not(windows))]
    std::fs::write(&script_path, "#!/bin/sh\nsleep 0.2\necho 'hook-ran'\n").expect("write hook");

    let boards_json = serde_json::json!({
        "activeBoardId": "development",
        "boards": [
            {
                "id": "development",
                "name": "Dev Board",
                "stages": [
                    { "id": "backlog", "title": "Backlog", "isIntake": true },
                    { "id": "dev", "title": "Dev", "onEnterScript": format!(".cvh/{}", script_name) },
                    { "id": "ready", "title": "Ready", "terminal": true }
                ]
            }
        ]
    });
    std::fs::write(
        root.join(".cvh").join("boards.json"),
        serde_json::to_string_pretty(&boards_json).unwrap(),
    )
    .expect("write boards.json");

    let mut task1 = sample_task("CVH-001", "backlog", "idle");
    let mut task2 = sample_task("CVH-002", "dev", "running");
    upsert_single_task(root, &mut task1).expect("upsert task1");
    upsert_single_task(root, &mut task2).expect("upsert task2");

    let root_for_concurrent = root.to_path_buf();
    let concurrent_writer = async move {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        task2.status = Some("done".to_string());
        task2.stage_id = "ready".to_string();
        task2.handover_summary = Some("Concurrent completion summary".to_string());
        upsert_single_task(&root_for_concurrent, &mut task2).expect("concurrent upsert task2");
    };

    let (move_res, _) = tokio::join!(
        internal_move_task_stage(
            root,
            "CVH-001",
            "dev",
            None,
            None,
            None,
            None,
            false,
            None,
        ),
        concurrent_writer
    );

    let moved = move_res.expect("move CVH-001 to dev");

    assert_eq!(moved.stage_id, "dev");

    let final_tasks = load_tasks_from_disk(root).await;
    let t2 = final_tasks
        .iter()
        .find(|t| t.id == "CVH-002")
        .expect("CVH-002 present");
    assert_eq!(t2.stage_id, "ready");
    assert_eq!(t2.status.as_deref(), Some("done"));
    assert_eq!(
        t2.handover_summary.as_deref(),
        Some("Concurrent completion summary")
    );
}
