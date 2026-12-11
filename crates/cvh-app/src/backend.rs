use std::{path::PathBuf, sync::Arc};

use anyhow::anyhow;
use cvh_core::{
    CvhService,
    data::{BoardDef, Task},
};
use tokio::sync::Mutex;

use crate::{
    board::BoardIntent,
    shell::{BoardSummary, OpenProject, ProjectBackend, ProjectEntry, ProjectFuture},
};

pub(crate) struct BoardSnapshot {
    pub(crate) boards: Vec<BoardDef>,
    pub(crate) active_board_id: String,
    pub(crate) tasks: Vec<Task>,
}

pub(crate) struct NativeBackend(pub(crate) Arc<CvhService>, pub(crate) Arc<Mutex<()>>);

impl ProjectBackend for NativeBackend {
    fn list(&self) -> ProjectFuture<Vec<ProjectEntry>> {
        let core = self.0.clone();
        Box::pin(async move {
            Ok(core
                .list_projects()
                .await
                .map_err(|error| anyhow!(error))?
                .into_iter()
                .map(|entry| ProjectEntry {
                    name: entry.name,
                    path: PathBuf::from(entry.path),
                })
                .collect())
        })
    }

    fn open(&self, path: PathBuf) -> ProjectFuture<OpenProject> {
        let core = self.0.clone();
        let gate = self.1.clone();
        Box::pin(async move {
            let _guard = gate.lock().await;
            open_project(&core, path)
                .await
                .map_err(|error| anyhow!(error))
        })
    }
}

async fn open_project(core: &CvhService, path: PathBuf) -> Result<OpenProject, String> {
    let path = path
        .into_os_string()
        .into_string()
        .map_err(|_| "The project path is not valid Unicode".to_string())?;
    core.open_project(path).await?;
    let entry = core.get_active_project().await?;
    let boards = board_snapshot(core).await.ok().map(|snapshot| {
        let default_board = snapshot.boards.first().map(|board| board.id.as_str());
        snapshot
            .boards
            .iter()
            .map(|board| BoardSummary {
                name: board.name.clone(),
                task_count: snapshot
                    .tasks
                    .iter()
                    .filter(|task| {
                        task.board_id.as_deref().or(default_board) == Some(board.id.as_str())
                    })
                    .count(),
            })
            .collect()
    });

    Ok(OpenProject {
        project: ProjectEntry {
            name: entry.name,
            path: PathBuf::from(entry.path),
        },
        boards,
    })
}

pub(crate) async fn board_snapshot(core: &CvhService) -> Result<BoardSnapshot, String> {
    Ok(BoardSnapshot {
        boards: core.list_boards().await?,
        active_board_id: core.get_active_board_id().await?,
        tasks: core.list_tasks().await?,
    })
}

pub(crate) async fn apply_board_intent(
    core: &CvhService,
    intent: BoardIntent,
) -> Result<BoardSnapshot, String> {
    match intent {
        BoardIntent::Refresh | BoardIntent::OpenTask(_) => {}
        BoardIntent::SelectBoard(id) => core.set_active_board(id).await?,
        BoardIntent::CreateBoard { name, template } => {
            let board = core.create_board(name, template).await?;
            core.set_active_board(board.id).await?;
        }
        BoardIntent::SaveBoard(board) => core.save_board(board).await?,
        BoardIntent::DeleteBoard(id) => core.delete_board(id).await?,
        BoardIntent::CreateTask(task) => {
            core.create_task(
                task.title,
                task.description,
                task.stage_id,
                Some(task.board_id),
                None,
                None,
                None,
                None,
                None,
                task.base_branch,
            )
            .await?;
        }
        BoardIntent::CreateSubtask(id) => {
            core.create_subtask(id, None, None).await?;
        }
        BoardIntent::RunTask(id) => {
            core.run_agent(id, None, None, None).await?;
        }
        BoardIntent::StopTask(id) => core.abort_agent(id).await?,
        BoardIntent::DeleteTask(id) => core.delete_task(id).await?,
        BoardIntent::MoveTask {
            task_id,
            stage_id,
            skip_hooks,
        } => {
            core.move_task_stage(task_id, stage_id, None, None, None, Some(skip_hooks))
                .await?;
        }
        BoardIntent::ReorderTask(drop) => {
            core.reorder_task(drop.task_id, drop.target_stage_id, drop.new_index)
                .await?;
        }
    }
    board_snapshot(core).await
}
