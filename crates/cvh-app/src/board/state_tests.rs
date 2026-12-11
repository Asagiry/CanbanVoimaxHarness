use super::*;

fn board(id: &str, stages: &[&str]) -> BoardDef {
    let mut board = BoardDef {
        id: id.into(),
        name: id.into(),
        stages: Vec::new(),
    };
    board.stages.resize_with(stages.len(), Default::default);
    for (stage, &id) in board.stages.iter_mut().zip(stages) {
        stage.id = id.into();
        stage.title = id.into();
        stage.is_intake = (id == "backlog").then_some(true);
        stage.terminal = (id == "ready").then_some(true);
    }
    board
}

fn task(id: &str, board: Option<&str>, stage: &str, position: f64) -> Task {
    Task {
        id: id.into(),
        title: id.into(),
        board_id: board.map(str::to_owned),
        stage_id: stage.into(),
        position: Some(position),
        parent_id: id.split_once('.').map(|(parent, _)| parent.to_owned()),
        ..Default::default()
    }
}

fn ids<'a>(columns: &[Column<'a>], stage_index: usize) -> Vec<&'a str> {
    columns[stage_index]
        .cards
        .iter()
        .map(|task| task.id.as_str())
        .collect()
}

#[test]
fn current_board_recovers_orphans_without_leaking_other_boards() {
    let mut state = BoardState::default();
    state.replace_snapshot(
        vec![
            board("a", &["backlog", "dev", "ready"]),
            board("b", &["backlog", "ready"]),
        ],
        "a",
        vec![
            task("orphan", None, "old-stage", 0.),
            task("missing-board", Some("gone"), "dev", 1.),
            task("belongs-elsewhere", Some("b"), "backlog", 2.),
            task("drifted", Some("b"), "DEV", 3.),
            task("here", Some("a"), "dev", 4.),
        ],
    );
    let columns = state.columns();
    assert_eq!(ids(&columns, 0), ["orphan"]);
    assert_eq!(ids(&columns, 1), ["missing-board", "drifted", "here"]);
    assert_eq!(state.root_count(), 4);
}

#[test]
fn search_matches_unicode_title_id_branch_and_description_without_changing_root_count() {
    let mut state = BoardState::default();
    let mut title = task("one", None, "dev", 2.);
    title.title = "ПанЕЛЬ".into();
    let mut branch = task("two", None, "dev", 1.);
    branch.branch = Some("feat/ПАНЕЛЬ".into());
    let mut description = task("three", None, "dev", 3.);
    description.description = "Исправить панель".into();
    state.replace_snapshot(
        vec![board("a", &["dev"])],
        "unknown",
        vec![title, branch, description, task("CVH-1", None, "dev", 4.)],
    );
    state.set_search("панель");
    assert_eq!(ids(&state.columns(), 0), ["two", "one", "three"]);
    assert_eq!(state.root_count(), 4);
    state.set_search("cvh");
    assert_eq!(ids(&state.columns(), 0), ["CVH-1"]);
    state.set_search("");
    assert_eq!(ids(&state.columns(), 0).len(), 4);
}

#[test]
fn done_is_completion_sorted_and_collapses_family_cards() {
    let mut state = BoardState::default();
    let mut older = task("older", Some("a"), "ready", 0.);
    older.completed_at = Some(20);
    let mut newest = task("newest", Some("a"), "ready", 10.);
    newest.stage_entered_at = Some(30);
    state.replace_snapshot(
        vec![board("a", &["dev", "ready"])],
        "a",
        vec![
            older,
            newest,
            task("older.1", None, "dev", 1.),
            task("newest.1", None, "ready", 2.),
            task("unfinished.1", None, "dev", 3.),
        ],
    );
    let columns = state.columns();
    assert_eq!(ids(&columns, 1), ["newest", "older"]);
    assert_eq!(ids(&columns, 0), ["unfinished.1"]);
    assert_eq!(state.subtasks("older").count(), 1);
    assert!(same_family("CVH-001", "cvh-001.2"));
    assert!(!same_family("CVH-001", "CVH-002"));
    assert!(state.plan_drop("newest", "ready", None, 10).is_none());
    assert_eq!(
        state
            .plan_drop("unfinished.1", "ready", None, 10)
            .unwrap()
            .new_index,
        3,
    );
}

#[test]
fn drop_indices_include_hidden_cards_and_match_backend_stage_aliases() {
    let mut state = BoardState::default();
    state.replace_snapshot(
        vec![
            board("a", &["backlog", "dev", "ready"]),
            board("b", &["development", "ready"]),
        ],
        "a",
        vec![
            task("moving-match", Some("a"), "backlog", 0.),
            task("hidden-leading", Some("a"), "dev", 1.),
            task("visible-match", Some("a"), "dev", 2.),
            task("foreign", Some("b"), "development", 3.),
            task("hidden-trailing", Some("a"), "dev", 4.),
        ],
    );
    state.set_search("match");
    assert_eq!(
        state
            .plan_drop("moving-match", "dev", Some("visible-match"), 10)
            .unwrap()
            .new_index,
        1,
    );
    assert_eq!(
        state
            .plan_drop("moving-match", "dev", None, 10)
            .unwrap()
            .new_index,
        2
    );
    state.set_search("");
    // With a one-card page the footer is after the first card, not all cards.
    assert_eq!(
        state
            .plan_drop("moving-match", "dev", None, 1)
            .unwrap()
            .new_index,
        1
    );
    assert_eq!(
        state
            .plan_drop("moving-match", "dev", None, 10)
            .unwrap()
            .new_index,
        4
    );
    assert!(
        state
            .plan_drop("visible-match", "dev", Some("visible-match"), 10)
            .is_none()
    );
    assert!(
        state
            .plan_drop("visible-match", "dev", Some("hidden-trailing"), 10)
            .is_none()
    );
    assert_eq!(
        state
            .plan_drop("hidden-trailing", "dev", Some("visible-match"), 10)
            .unwrap()
            .new_index,
        1
    );
}

#[test]
fn drop_before_lost_stage_card_anchors_to_real_intake_sibling() {
    let mut state = BoardState::default();
    state.replace_snapshot(
        vec![board("a", &["backlog", "dev", "ready"])],
        "a",
        vec![
            task("a", None, "backlog", 0.),
            task("lost", None, "removed", 1.),
            task("b", None, "backlog", 2.),
            task("move", None, "dev", 3.),
        ],
    );
    assert_eq!(
        state
            .plan_drop("move", "backlog", Some("lost"), 10)
            .unwrap()
            .new_index,
        1
    );
}

#[test]
fn column_reorder_keeps_intake_and_terminal_pinned() {
    let mut state = BoardState::default();
    state.replace_snapshot(
        vec![board("a", &["backlog", "dev", "review", "ready"])],
        "a",
        vec![],
    );
    assert!(state.reordered_board("backlog", "review").is_none());
    assert!(state.reordered_board("review", "backlog").is_none());
    assert!(state.reordered_board("ready", "dev").is_none());
    let changed = state.reordered_board("dev", "ready").unwrap();
    assert_eq!(
        changed.stages.into_iter().map(|s| s.id).collect::<Vec<_>>(),
        ["backlog", "review", "dev", "ready"]
    );
}

#[test]
fn badge_data_uses_fixed_completion_time_and_hides_non_agent_model() {
    let mut task = task("a", None, "dev", 0.);
    task.model = Some(" explicit ".into());
    task.created_at = 1_000;
    task.stage_entered_at = Some(30_000);
    task.status = Some("running".into());
    let mut board = board("a", &["dev", "ready"]);
    board.stages[0].model_override = Some("override".into());
    assert_eq!(card_model(&task, &board, 0), Some("override"));
    task.provider_id = Some("provider".into());
    assert_eq!(card_model(&task, &board, 0), Some("explicit"));
    assert_eq!(card_model(&task, &board, 1), None);
    assert_eq!(elapsed_badge(&task, &board, 0, 35_999), Some(5));
    task.status = Some("done".into());
    task.completed_at = Some(40_000);
    assert_eq!(elapsed_badge(&task, &board, 0, 100_000), Some(39));
}
