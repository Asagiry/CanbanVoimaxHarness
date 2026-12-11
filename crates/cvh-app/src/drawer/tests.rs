use super::DrawerEvent as AgentEvent;
use super::*;
use cvh_core::{
    AppEvent,
    data::ActivityItem,
    events::{AgentFinishedEvent, AgentOutputEvent, AgentStatusEvent},
};
use serde_json::json;

fn root() -> PathBuf {
    PathBuf::from("project-a")
}

fn task(id: &str) -> SessionKey {
    SessionKey::Task(id.into())
}

fn child(parent: &str, id: &str) -> SessionKey {
    SessionKey::Subagent {
        task_id: parent.into(),
        subagent_id: id.into(),
    }
}

fn row(id: &str, kind: &str, content: &str) -> ActivityItem {
    ActivityItem {
        id: id.into(),
        item_type: kind.into(),
        content: Some(content.into()),
        ..ActivityItem::default()
    }
}

fn start(state: &mut DrawerState, session: SessionKey, id: &str) {
    state.apply_agent_event(&root(), session, AgentEvent::StreamStart { id: id.into() });
}

fn output(stream: Option<&str>, text: &str) -> AppEvent {
    AppEvent::AgentOutput(AgentOutputEvent {
        task_id: "1".into(),
        stream_id: stream.map(str::to_owned),
        output: text.into(),
        content: String::new(),
        token: String::new(),
    })
}

#[test]
fn snapshot_merges_live_rows_and_lets_newer_empty_history_clear_persisted_rows() {
    let mut state = DrawerState::new(root());
    let load = state.open_task("1");
    state.apply_activity(&root(), task("1"), row("new", "user", "same text"));
    assert!(state.complete_history(load, Ok(vec![row("old", "user", "same text")])));
    let conversation = state.active_conversation().unwrap();
    assert_eq!(
        conversation
            .rows()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["old", "new"]
    );

    let load = state.request_active().unwrap();
    assert!(state.complete_history(load, Ok(vec![])));
    assert_eq!(
        state.active_conversation().unwrap().row(0).unwrap().id,
        "new"
    );
}

#[test]
fn stream_retry_rolls_back_only_that_attempt_and_rejects_stale_chunks_and_snapshot() {
    let mut state = DrawerState::new(root());
    let req = state.open_task("1");
    start(&mut state, task("1"), "good");
    state.apply_agent_event(&root(), task("1"), AgentEvent::Output("previous".into()));
    start(&mut state, task("1"), "retry");
    state.apply_agent_event(
        &root(),
        task("1"),
        AgentEvent::Thought("partial thought".into()),
    );
    state.apply_agent_event(
        &root(),
        task("1"),
        AgentEvent::Output("partial output".into()),
    );
    state.apply_agent_event(
        &root(),
        task("1"),
        AgentEvent::StreamRetry {
            id: "retry".into(),
            delay_secs: 3,
        },
    );
    let waiting = state
        .active_conversation()
        .unwrap()
        .connection_wait()
        .unwrap();
    assert_eq!(waiting.delay_secs, 3);
    assert!(state.complete_history(
        req,
        Ok(vec![row("retry:output", "output", "partial output")])
    ));

    start(&mut state, task("1"), "ok");
    assert!(!state.apply_app_event(&root(), &output(Some("retry"), "late")));
    state.apply_agent_event(&root(), task("1"), AgentEvent::Output("hello".into()));
    state.apply_agent_event(&root(), task("1"), AgentEvent::Output(" world".into()));
    assert!(state.apply_app_event(
        &root(),
        &AppEvent::AgentFinished(AgentFinishedEvent {
            task_id: "1".into(),
            id: "resp-final".into(),
            response: "hello world".into(),
            status: "finished".into(),
        })
    ));
    let conversation = state.active_conversation().unwrap();
    assert!(conversation.connection_wait().is_none());
    assert!(!conversation.is_running());
    assert_eq!(conversation.len(), 2);
    assert_eq!(conversation.row(0).unwrap().content, "previous");
    assert_eq!(conversation.row(1).unwrap().content, "hello world");
    assert!(conversation.row(1).unwrap().is_final);
    assert_eq!(conversation.row(1).unwrap().id, "resp-final");
}

#[test]
fn snapshot_ahead_of_queued_deltas_does_not_double_unicode_text() {
    let mut state = DrawerState::new(root());
    let request = state.open_task("1");
    start(&mut state, task("1"), "stream");
    state.apply_agent_event(&root(), task("1"), AgentEvent::Output("one ".into()));
    state.complete_history(request, Ok(vec![row("stream:output", "output", "one два")]));
    state.apply_agent_event(&root(), task("1"), AgentEvent::Output("два".into()));
    state.apply_agent_event(&root(), task("1"), AgentEvent::Output(" three".into()));
    assert_eq!(
        state.active_conversation().unwrap().row(0).unwrap().content,
        "one два three"
    );
}

#[test]
fn persisted_tool_and_live_events_use_call_identity_and_keep_full_sqlite_result() {
    let mut state = DrawerState::new(root());
    let request = state.open_task("1");
    state.apply_agent_event(
        &root(),
        task("1"),
        AgentEvent::ToolResult {
            id: "call".into(),
            name: "read_file".into(),
            result: "truncated".into(),
            success: true,
            duration_ms: Some(12.),
            batch: None,
        },
    );
    state.apply_agent_event(
        &root(),
        task("1"),
        AgentEvent::ToolQueued {
            id: "call".into(),
            name: "read_file".into(),
            arguments: r#"{"path":"a"}"#.into(),
            batch: Some(json!({"index": 1, "total": 2})),
        },
    );
    let mut persisted = row("sqlite-row", "tool", "");
    persisted.tool = Some(
        json!({"id": "call", "name": "read_file", "status": "success",
                                 "result": "full result", "duration_ms": 13}),
    );
    state.complete_history(request, Ok(vec![persisted]));
    let conversation = state.active_conversation().unwrap();
    assert_eq!(conversation.len(), 1);
    let tool = conversation.row(0).unwrap().tool.as_ref().unwrap();
    assert_eq!(tool.status, ToolStatus::Success);
    assert_eq!(tool.duration_ms, Some(13.));
    assert_eq!(tool.result.as_deref(), Some("full result"));
    assert_eq!(tool.arguments.as_ref().unwrap()["path"], "a");
    assert_eq!(tool.batch, Some(Batch { index: 1, total: 2 }));
}

#[test]
fn only_the_active_subagent_controls_its_run_status_and_draft() {
    let mut state = DrawerState::new(root());
    state.open_task("parent");
    start(&mut state, task("parent"), "main");
    state.set_active_draft(Draft {
        text: "parent draft".into(),
        images: Vec::new(),
    });
    let requested = state.open_subagent("call").unwrap();
    state.set_active_draft(Draft {
        text: "child draft".into(),
        images: Vec::new(),
    });
    state.register_subagent("parent", "call", "real");
    assert_eq!(state.active_session(), Some(&child("parent", "real")));
    assert_eq!(
        state.canonical(child("other", "call")),
        child("other", "call")
    );
    assert!(!state.active_is_running());
    assert!(state.complete_history(
        requested,
        Ok(vec![
            row("p", "prompt", "hidden"),
            row("o", "output", "answer")
        ])
    ));
    assert_eq!(state.active_conversation().unwrap().len(), 1);

    start(&mut state, child("parent", "call"), "child");
    assert!(state.active_is_running());
    state.apply_agent_event(&root(), child("parent", "call"), AgentEvent::Aborted);
    assert!(!state.active_is_running());
    assert_eq!(state.active_draft().unwrap().text, "child draft");
    state.back();
    assert_eq!(state.active_session(), Some(&task("parent")));
    assert!(state.active_is_running());
    assert_eq!(state.active_draft().unwrap().text, "parent draft");
    state.back();
    assert_eq!(state.active_session(), None);
}

#[test]
fn resolving_an_alias_does_not_resurrect_an_obsolete_snapshot() {
    let mut state = DrawerState::new(root());
    state.open_task("parent");
    let old = state.open_subagent("call").unwrap();
    let newer = state.open_subagent("real").unwrap();
    assert!(state.complete_history(newer, Ok(vec![row("new", "output", "newer")])));
    state.register_subagent("parent", "call", "real");
    assert!(!state.complete_history(old, Ok(vec![row("old", "output", "stale")])));
    assert_eq!(
        state.active_conversation().unwrap().row(0).unwrap().id,
        "new"
    );
}

#[test]
fn stale_history_cannot_reopen_a_session_or_cross_a_project_generation() {
    let mut state = DrawerState::new(root());
    let old = state.open_task("1");
    let fresh = state.open_task("1");
    assert!(!state.complete_history(old, Ok(vec![row("stale", "user", "")])));
    state.close();
    assert!(state.complete_history(fresh, Ok(vec![])));
    assert_eq!(state.active_session(), None);
    let stale = state.open_task("1");
    state.reset_project(PathBuf::from("project-b"));
    state.reset_project(root());
    assert!(!state.complete_history(stale, Ok(vec![])));
    assert!(!state.apply_app_event(&PathBuf::from("project-b"), &output(None, "late"),));
    assert!(!state.apply_app_event(
        &root(),
        &AppEvent::AgentStatus(AgentStatusEvent {
            task_id: "1".into(),
            status: "running".into(),
            error: None,
            project_path: Some("project-b".into()),
        })
    ));
    assert!(state.conversation(&task("1")).is_none());
}

#[test]
fn stale_stream_twin_hidden_but_repeat_submissions_and_runtime_errors_are_kept() {
    let mut state = DrawerState::new(root());
    let request = state.open_task("1");
    state.complete_history(
        request,
        Ok(vec![
            row("user-a", "user", "repeat"),
            row("user-b", "user", "repeat"),
            row("s:output", "output", " finished "),
            row("resp-x", "output", "finished"),
            row("error", "assistant", " [LLM Error: test]"),
        ]),
    );
    let conversation = state.active_conversation().unwrap();
    assert_eq!(conversation.len(), 4);
    assert_eq!(conversation.row(2).unwrap().id, "resp-x");
    assert_eq!(conversation.row(3).unwrap().kind, ActivityKind::Error);
}

#[test]
fn remount_reads_ordered_sqlite_history_without_crossing_subagent_parent() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        use std::time::{SystemTime, UNIX_EPOCH};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .find(|ancestor| ancestor.join("crates/cvh-core").is_dir())
            .unwrap()
            .join("target")
            .join(format!("cvh-drawer-{}-{nonce}", std::process::id()));
        std::fs::create_dir_all(root.join(".cvh")).unwrap();
        // Mark this isolated target fixture as a project even when the test
        // executable itself is placed directly in target/.
        std::fs::create_dir(root.join(".git")).unwrap();
        let core = CvhService::new(root.clone());
        let project = PathBuf::from(core.get_active_project().await.unwrap().path);
        assert_eq!(
            project.canonicalize().unwrap(),
            root.canonicalize().unwrap()
        );
        core.save_task_activity(
            "P".into(),
            vec![
                row("a", "user", "question"),
                row("resp-b", "output", "answer"),
            ],
        )
        .await
        .unwrap();
        core.save_task_activity(
            "P:sub:P.sub-call".into(),
            vec![row("child", "output", "first subagent")],
        )
        .await
        .unwrap();
        core.save_task_activity(
            "Q:sub:Q.sub-call".into(),
            vec![row("other", "output", "unrelated subagent")],
        )
        .await
        .unwrap();
        let mut drawer = DrawerState::new(project);
        let request = drawer.open_task("P");
        let rows = request.read(&core).await;
        assert!(drawer.complete_history(request, rows));
        assert_eq!(
            drawer
                .active_conversation()
                .unwrap()
                .rows()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "resp-b"]
        );
        assert_eq!(
            drawer
                .open_subagent("call")
                .unwrap()
                .read(&core)
                .await
                .unwrap()[0]
                .id,
            "child"
        );
        drawer.open_task("R");
        assert!(
            drawer
                .open_subagent("call")
                .unwrap()
                .read(&core)
                .await
                .unwrap()
                .is_empty()
        );
        core.shutdown().await;
        let _ = std::fs::remove_dir_all(root);
    });
}
