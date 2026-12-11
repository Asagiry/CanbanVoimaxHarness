use std::{cmp::Reverse, collections::HashSet};

use cvh_core::data::{BoardDef, Task};

/// A drag/drop request in the index space of the Rust `reorder_task` command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskDrop {
    pub task_id: String,
    pub target_stage_id: String,
    pub new_index: usize,
}

#[derive(Default)]
pub struct BoardState {
    boards: Vec<BoardDef>,
    tasks: Vec<Task>,
    active_board_id: Option<String>,
    query: String,
}

pub(super) struct Column<'a> {
    pub stage_index: usize,
    pub cards: Vec<&'a Task>,
}

impl BoardState {
    pub fn replace_snapshot(
        &mut self,
        boards: Vec<BoardDef>,
        active_board_id: &str,
        mut tasks: Vec<Task>,
    ) {
        self.active_board_id = boards
            .iter()
            .find(|b| b.id == active_board_id)
            .or_else(|| boards.first())
            .map(|b| b.id.clone());
        self.boards = boards;
        tasks.sort_by(|a, b| {
            position(a)
                .partial_cmp(&position(b))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.created_at.cmp(&b.created_at))
        });
        self.tasks = tasks;
    }

    pub fn set_search(&mut self, query: impl Into<String>) {
        self.query = query.into();
    }

    pub(super) fn boards(&self) -> &[BoardDef] {
        &self.boards
    }

    pub(super) fn active_board(&self) -> Option<&BoardDef> {
        let id = self.active_board_id.as_deref()?;
        self.boards.iter().find(|b| b.id == id)
    }

    pub(super) fn task(&self, id: &str) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub(super) fn subtasks<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Task> + 'a {
        self.tasks
            .iter()
            .filter(move |t| t.parent_id.as_deref() == Some(id))
    }

    pub(super) fn root_count(&self) -> usize {
        self.active_board().map_or(0, |board| {
            self.tasks
                .iter()
                .filter(|task| parent(task).is_none() && self.belongs_on(task, board))
                .count()
        })
    }

    fn belongs_on(&self, task: &Task, active: &BoardDef) -> bool {
        let Some(owner) = task
            .board_id
            .as_deref()
            .and_then(|id| self.boards.iter().find(|b| b.id == id))
        else {
            return true;
        };
        owner.id == active.id
            || (stage_for(owner, &task.stage_id).is_none()
                && stage_for(active, &task.stage_id).is_some())
    }

    pub(super) fn columns(&self) -> Vec<Column<'_>> {
        let Some(board) = self.active_board() else {
            return Vec::new();
        };
        let intake = board
            .stages
            .iter()
            .position(|s| s.is_intake == Some(true))
            .unwrap_or(0);
        let done_ids: HashSet<_> = self
            .tasks
            .iter()
            .filter(|t| {
                matches!(t.stage_id.as_str(), "ready" | "done")
                    || stage_for(board, &t.stage_id).is_some_and(|idx| is_done(board, idx))
            })
            .map(|t| t.id.as_str())
            .collect();
        let query = self.query.to_lowercase();
        let mut columns: Vec<_> = board
            .stages
            .iter()
            .enumerate()
            .map(|(stage_index, _)| Column {
                stage_index,
                cards: Vec::new(),
            })
            .collect();
        for task in &self.tasks {
            if !self.belongs_on(task, board) || !matches_query(task, &query) {
                continue;
            }
            let index = stage_for(board, &task.stage_id).unwrap_or(intake);
            let Some(column) = columns.get_mut(index) else {
                continue;
            };
            if parent(task)
                .is_some_and(|id| is_done(board, column.stage_index) || done_ids.contains(id))
            {
                continue;
            }
            column.cards.push(task);
        }
        for column in &mut columns {
            if is_done(board, column.stage_index) {
                column
                    .cards
                    .sort_by_key(|t| Reverse((completion_time(t), t.created_at)));
            }
        }
        columns
    }

    /// `visible_limit` is the number of real cards rendered in the target (pagination
    /// is independent of search). A bottom drop follows the last rendered card.
    /// Hidden cards, even on another board with a shared stage ID, still occupy
    /// slots in the backend's project-wide sort.
    pub(super) fn plan_drop(
        &self,
        task_id: &str,
        target_id: &str,
        before_id: Option<&str>,
        visible_limit: usize,
    ) -> Option<TaskDrop> {
        let board = self.active_board()?;
        let columns = self.columns();
        let source = columns
            .iter()
            .find(|c| c.cards.iter().any(|t| t.id == task_id))?;
        let target = columns
            .iter()
            .find(|c| board.stages[c.stage_index].id == target_id)?;
        let same_column = source.stage_index == target.stage_index;
        let terminal = is_done(board, target.stage_index);
        if before_id == Some(task_id) || (same_column && terminal) {
            return None;
        }
        let backend: Vec<_> = self
            .tasks
            .iter()
            .filter(|t| t.id != task_id && stage_id_matches(&t.stage_id, target_id))
            .collect();
        let target_cards: Vec<_> = target.cards.iter().take(visible_limit).collect();
        let old_index = target_cards.iter().position(|t| t.id == task_id);
        let visible_others: Vec<_> = target_cards
            .iter()
            .copied()
            .filter(|t| t.id != task_id)
            .collect();
        let visible_index = match before_id {
            Some(id) => visible_others.iter().position(|t| t.id == id)?,
            None => visible_others.len(),
        };
        if same_column && old_index == Some(visible_index) {
            return None;
        }
        let backend_index = |id: &str| backend.iter().position(|t| t.id == id);
        // A lost-stage card is displayed in intake but does not have an intake
        // position on disk. Look to its next actual sibling, then its predecessor.
        let index = if terminal {
            // Done is completion-sorted; manual positioning is meaningless here.
            backend.len()
        } else {
            visible_others[visible_index..]
                .iter()
                .find_map(|t| backend_index(&t.id))
                .or_else(|| {
                    visible_others[..visible_index]
                        .iter()
                        .rev()
                        .find_map(|t| backend_index(&t.id).map(|i| i + 1))
                })
                .unwrap_or(backend.len())
        };
        Some(TaskDrop {
            task_id: task_id.to_owned(),
            target_stage_id: target_id.to_owned(),
            new_index: index,
        })
    }

    pub(super) fn reordered_board(&self, source_id: &str, target_id: &str) -> Option<BoardDef> {
        let mut board = self.active_board()?.clone();
        let source = board.stages.iter().position(|s| s.id == source_id)?;
        let target = board.stages.iter().position(|s| s.id == target_id)?;
        let tail_start = board
            .stages
            .iter()
            .position(|s| s.terminal == Some(true))
            .or_else(|| board.stages.iter().position(|s| s.id == "ready"))
            .unwrap_or(board.stages.len().saturating_sub(1));
        if target == 0 || source >= tail_start || is_pinned(&board, source) {
            return None;
        }
        let target = target.min(tail_start.saturating_sub(1));
        if source == target {
            return None;
        }
        let stage = board.stages.remove(source);
        board.stages.insert(target, stage);
        Some(board)
    }
}

pub(super) fn is_pinned(board: &BoardDef, index: usize) -> bool {
    let Some(stage) = board.stages.get(index) else {
        return true;
    };
    index == 0
        || index + 1 == board.stages.len()
        || matches!(stage.id.as_str(), "backlog" | "ready")
        || stage.is_intake == Some(true)
        || stage.terminal == Some(true)
}

pub(super) fn is_done(board: &BoardDef, index: usize) -> bool {
    let stage = &board.stages[index];
    let title = stage.title.to_lowercase();
    stage.terminal == Some(true)
        || stage.id == "ready"
        || title.contains("done")
        || title.contains("готов")
}

fn stage_for(board: &BoardDef, id: &str) -> Option<usize> {
    board.stages.iter().position(|s| s.id == id).or_else(|| {
        board
            .stages
            .iter()
            .position(|s| s.id.eq_ignore_ascii_case(id))
    })
}

// Keep the contract of commands::tasks::healing::stage_id_matches, which is
// internal to cvh-core. Only use these aliases in backend index space.
fn stage_id_matches(a: &str, b: &str) -> bool {
    fn alias(id: &str) -> &str {
        match id {
            "dev" | "development" => "dev",
            "backlog" | "waiting" | "ожидание" => "backlog",
            "ready" | "done" | "готово" => "ready",
            _ => id,
        }
    }
    a.eq_ignore_ascii_case(b) || alias(&a.to_ascii_lowercase()) == alias(&b.to_ascii_lowercase())
}

fn parent(task: &Task) -> Option<&str> {
    task.parent_id.as_deref().filter(|id| !id.is_empty())
}

pub(super) fn same_family(a: &str, b: &str) -> bool {
    a.split('.')
        .next()
        .zip(b.split('.').next())
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
}

pub(super) fn card_model<'a>(task: &'a Task, board: &'a BoardDef, index: usize) -> Option<&'a str> {
    let stage = &board.stages[index];
    if stage.is_intake == Some(true)
        || stage.terminal == Some(true)
        || matches!(task.stage_id.as_str(), "backlog" | "ready" | "done")
    {
        return None;
    }
    let explicit = task
        .provider_id
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    if explicit
        && let Some(model) = task
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return Some(model);
    }
    stage
        .model_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(super) fn elapsed_badge(
    task: &Task,
    board: &BoardDef,
    index: usize,
    now_ms: i64,
) -> Option<i64> {
    let status = task.status.as_deref();
    if status == Some("running") {
        let start = task
            .stage_entered_at
            .filter(|ts| *ts > 0)
            .unwrap_or(task.created_at);
        return (start > 0).then(|| now_ms.saturating_sub(start).max(0) / 1000);
    }
    if status == Some("done") || is_done(board, index) {
        let finish = task
            .completed_at
            .filter(|ts| *ts > 0)
            .unwrap_or(task.updated_at);
        if task.created_at > 0 && finish > 0 {
            return Some(finish.saturating_sub(task.created_at).max(0) / 1000);
        }
        return task.total_elapsed.map(|elapsed| elapsed.max(0));
    }
    None
}

fn position(task: &Task) -> f64 {
    task.position.filter(|p| p.is_finite()).unwrap_or_default()
}

fn completion_time(task: &Task) -> i64 {
    [
        task.completed_at.unwrap_or_default(),
        task.stage_entered_at.unwrap_or_default(),
        task.updated_at,
        task.created_at,
    ]
    .into_iter()
    .find(|time| *time != 0)
    .unwrap_or_default()
}

fn matches_query(task: &Task, query: &str) -> bool {
    query.is_empty()
        || [
            task.id.as_str(),
            task.title.as_str(),
            task.branch.as_deref().unwrap_or_default(),
            task.description.as_str(),
        ]
        .into_iter()
        .any(|field| field.to_lowercase().contains(query))
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
