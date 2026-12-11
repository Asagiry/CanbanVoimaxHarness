use std::{path::PathBuf, sync::Arc, time::Duration};

use cvh_core::{AppEvent, CvhService};
use gpui::{Context, Entity, Render, Subscription, Window, div, prelude::*, px};
use gpui_component::{
    Selectable, Sizable,
    button::{Button, ButtonVariants},
};
use tokio::{
    runtime::Handle,
    sync::{Mutex, broadcast::error::RecvError},
};

use crate::{
    backend::{apply_board_intent, board_snapshot},
    board::{BoardIntent, BoardView},
    drawer::{DrawerIntent, DrawerView, SessionKey},
    panels::{CortexPanel, DiffPanel, DiffTarget, HooksPanel, PanelContext, SettingsPanel},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Board,
    Diff,
    TaskDiff,
    Cortex,
    Hooks,
    Settings,
}

pub(crate) struct WorkspaceView {
    core: Arc<CvhService>,
    runtime: Handle,
    board: Entity<BoardView>,
    drawer: Entity<DrawerView>,
    drawer_visible: bool,
    drawer_pending: bool,
    drawer_error: Option<String>,
    tab: Tab,
    panel_context: PanelContext,
    diff: Option<Entity<DiffPanel>>,
    cortex: Option<Entity<CortexPanel>>,
    hooks: Entity<HooksPanel>,
    settings: Option<Entity<SettingsPanel>>,
    command_pending: bool,
    revision: u64,
    reload_pending: bool,
    reload_requested: bool,
    _board_subscription: Subscription,
    _drawer_subscription: Subscription,
    _drawer_observer: Subscription,
    _events: gpui::Task<()>,
}

impl WorkspaceView {
    pub(crate) fn new(
        core: Arc<CvhService>,
        runtime: Handle,
        project: PathBuf,
        project_gate: Arc<Mutex<()>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let board = cx.new(|cx| BoardView::new(window, cx));
        let panel_context =
            PanelContext::new(core.clone(), runtime.clone(), project.clone(), project_gate);
        let hooks = cx.new(|_| HooksPanel::new(None));
        let subscription = cx.subscribe(&board, |this, _, intent, cx| {
            this.handle_board_intent(intent.clone(), cx);
        });
        let drawer = cx.new(|cx| DrawerView::new(project.clone(), window, cx));
        let drawer_subscription = cx.subscribe(&drawer, |this, _, intent, cx| {
            this.handle_drawer_intent(intent.clone(), cx);
        });
        let drawer_observer = cx.observe(&drawer, |this, drawer, cx| {
            let visible = drawer.read(cx).state().active_session().is_some();
            if visible != this.drawer_visible {
                this.drawer_visible = visible;
                this.drawer_error = None;
                cx.notify();
            }
        });
        let mut receiver = core.events().subscribe();
        let timer = cx.background_executor().clone();
        let events = cx.spawn(async move |this, cx| {
            loop {
                let mut batch = Vec::new();
                let mut lagged = false;
                match receiver.recv().await {
                    Ok(event) if event.belongs_to(&project) => batch.push(event),
                    Ok(_) => continue,
                    Err(RecvError::Lagged(_)) => lagged = true,
                    Err(RecvError::Closed) => break,
                }
                timer.timer(Duration::from_millis(16)).await;
                for _ in 0..256 {
                    match receiver.try_recv() {
                        Ok(event) if event.belongs_to(&project) => batch.push(event),
                        Ok(_) => {}
                        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                            lagged = true;
                        }
                        Err(_) => break,
                    }
                }
                if this
                    .update(cx, |workspace, cx| {
                        if lagged || batch.iter().any(|event| affects_board(&event.event)) {
                            workspace.reload_board(cx);
                        }
                        if batch.iter().any(|event| {
                            matches!(
                                &event.event,
                                AppEvent::HookStart(_)
                                    | AppEvent::HookOutput(_)
                                    | AppEvent::HookFinish(_)
                            )
                        }) {
                            workspace.hooks.update(cx, |hooks, cx| {
                                for event in &batch {
                                    hooks.on_event(&event.event, cx);
                                }
                            });
                        }
                        let history = workspace.drawer.update(cx, |drawer, cx| {
                            drawer.update_state(cx, |state| {
                                for event in &batch {
                                    state.apply_project_event(event);
                                }
                                if lagged { state.request_active() } else { None }
                            })
                        });
                        if let Some(request) = history {
                            workspace.handle_drawer_intent(DrawerIntent::LoadHistory(request), cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let mut workspace = Self {
            core,
            runtime,
            board,
            drawer,
            drawer_visible: false,
            drawer_pending: false,
            drawer_error: None,
            tab: Tab::Board,
            panel_context,
            diff: None,
            cortex: None,
            hooks,
            settings: None,
            command_pending: false,
            revision: 0,
            reload_pending: false,
            reload_requested: false,
            _board_subscription: subscription,
            _drawer_subscription: drawer_subscription,
            _drawer_observer: drawer_observer,
            _events: events,
        };
        workspace.reload_board(cx);
        workspace
    }

    pub(crate) fn command_pending(&self) -> bool {
        self.command_pending || self.drawer_pending
    }

    fn select_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        let panel = self.panel_context.clone();
        match tab {
            Tab::Diff | Tab::TaskDiff => {
                let target = if tab == Tab::TaskDiff {
                    let Some(session) = self.drawer.read(cx).state().active_session() else {
                        return;
                    };
                    DiffTarget::Task(session.task_id().into())
                } else {
                    DiffTarget::Project
                };
                self.diff = Some(cx.new(|cx| DiffPanel::new(panel, target, cx)));
            }
            Tab::Cortex if self.cortex.is_none() => {
                self.cortex = Some(cx.new(|cx| CortexPanel::new(panel, window, cx)));
            }
            Tab::Settings if self.settings.is_none() => {
                self.settings = Some(cx.new(|cx| SettingsPanel::new(panel, window, cx)));
            }
            _ => {}
        }
        self.tab = tab;
        cx.notify();
    }

    fn reload_board(&mut self, cx: &mut Context<Self>) {
        if self.reload_pending || self.command_pending {
            self.reload_requested = true;
            return;
        }
        self.reload_pending = true;
        let revision = self.revision;
        let core = self.core.clone();
        let job = self
            .runtime
            .spawn(async move { board_snapshot(&core).await });
        cx.spawn(async move |this, cx| {
            let result = job
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            let _ = this.update(cx, |workspace, cx| {
                workspace.reload_pending = false;
                if !workspace.command_pending && workspace.revision == revision {
                    workspace.board.update(cx, |board, cx| match result {
                        Ok(snapshot) => board.replace_snapshot(
                            snapshot.boards,
                            &snapshot.active_board_id,
                            snapshot.tasks,
                            cx,
                        ),
                        Err(error) => board.set_command_status(false, Some(error), cx),
                    });
                }
                if std::mem::take(&mut workspace.reload_requested) {
                    workspace.reload_board(cx);
                }
            });
        })
        .detach();
    }

    fn handle_board_intent(&mut self, intent: BoardIntent, cx: &mut Context<Self>) {
        if let BoardIntent::OpenTask(id) = &intent {
            self.tab = Tab::Board;
            self.drawer_error = None;
            let task = self.board.read(cx).task(id).cloned();
            self.drawer.update(cx, |drawer, cx| match task {
                Some(task) => drawer.open_task_with_objective(&task, cx),
                None => drawer.open_task(id, cx),
            });
            cx.notify();
            return;
        }
        if self.command_pending() {
            return;
        }
        self.command_pending = true;
        self.revision = self.revision.wrapping_add(1);
        self.board
            .update(cx, |board, cx| board.set_command_status(true, None, cx));
        cx.emit(WorkspaceBusy);
        let core = self.core.clone();
        let job = self
            .runtime
            .spawn(async move { apply_board_intent(&core, intent).await });
        cx.spawn(async move |this, cx| {
            let result = job
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            let _ = this.update(cx, |workspace, cx| {
                workspace.command_pending = false;
                workspace.board.update(cx, |board, cx| match result {
                    Ok(snapshot) => {
                        board.replace_snapshot(
                            snapshot.boards,
                            &snapshot.active_board_id,
                            snapshot.tasks,
                            cx,
                        );
                        board.set_command_status(false, None, cx);
                    }
                    Err(error) => board.set_command_status(false, Some(error), cx),
                });
                if std::mem::take(&mut workspace.reload_requested) {
                    workspace.reload_board(cx);
                }
                cx.emit(WorkspaceBusy);
            });
        })
        .detach();
    }

    fn handle_drawer_intent(&mut self, intent: DrawerIntent, cx: &mut Context<Self>) {
        let core = self.core.clone();
        if let DrawerIntent::LoadHistory(request) = intent {
            let task = request.clone();
            let job = self.runtime.spawn(async move { task.read(&core).await });
            cx.spawn(async move |this, cx| {
                let result = job
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|result| result);
                let _ = this.update(cx, |workspace, cx| {
                    workspace.drawer.update(cx, |drawer, cx| {
                        drawer.complete_history(request, result, cx);
                    });
                });
            })
            .detach();
            return;
        }
        if self.command_pending() {
            return;
        }
        self.drawer_pending = true;
        self.drawer_error = None;
        cx.emit(WorkspaceBusy);
        cx.notify();
        let outgoing = intent.clone();
        let job = self.runtime.spawn(async move {
            match outgoing {
                DrawerIntent::LoadHistory(_) => Ok(()),
                DrawerIntent::RunTask(id) => core.run_agent(id, None, None, None).await.map(|_| ()),
                DrawerIntent::Stop(session) => {
                    core.abort_agent(session.agent_id().to_owned()).await
                }
                DrawerIntent::Answer {
                    session,
                    question_id,
                    answer,
                } => {
                    core.answer_agent_question(session.agent_id().to_owned(), question_id, answer)
                        .await
                }
                DrawerIntent::Send {
                    session: SessionKey::Task(id),
                    draft,
                } => core
                    .steer_agent(id, draft.text, Some(draft.images), None)
                    .await
                    .map(|_| ()),
                DrawerIntent::Send {
                    session:
                        SessionKey::Subagent {
                            task_id,
                            subagent_id,
                        },
                    draft,
                } => {
                    if !draft.images.is_empty() {
                        return Err(
                            "Image attachments are not supported for subagent replies".into()
                        );
                    }
                    core.retry_subagent(task_id, subagent_id, Some(draft.text), None, None)
                        .await
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            let _ = this.update(cx, |workspace, cx| {
                workspace.drawer_pending = false;
                match result {
                    Ok(()) => match intent {
                        DrawerIntent::Send { session, draft } => {
                            workspace.drawer.update(cx, |drawer, cx| {
                                drawer.update_state(cx, |state| {
                                    state.acknowledge_send(session, &draft)
                                });
                            });
                        }
                        DrawerIntent::Answer {
                            question_id,
                            answer,
                            ..
                        } => {
                            workspace.drawer.update(cx, |drawer, cx| {
                                drawer.record_answer(question_id, answer, cx)
                            });
                        }
                        _ => {}
                    },
                    Err(error) => workspace.drawer_error = Some(error),
                }
                cx.emit(WorkspaceBusy);
                cx.notify();
            });
        })
        .detach();
    }
}

pub(crate) struct WorkspaceBusy;

impl gpui::EventEmitter<WorkspaceBusy> for WorkspaceView {}

impl Render for WorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let board = || {
            div()
                .size_full()
                .min_w_0()
                .min_h_0()
                .flex()
                .child(div().flex_1().min_w_0().min_h_0().child(self.board.clone()))
                .when(self.drawer_visible, |view| {
                    view.child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(430.))
                            .max_w(gpui::relative(0.65))
                            .min_h_0()
                            .when_some(self.drawer_error.clone(), |panel, error| {
                                panel.child(div().flex_none().p_2().text_sm().child(error))
                            })
                            .child(div().flex_1().min_h_0().child(self.drawer.clone())),
                    )
                })
        };
        let panel = match self.tab {
            Tab::Board => board().into_any_element(),
            Tab::Diff | Tab::TaskDiff => self
                .diff
                .clone()
                .map(IntoElement::into_any_element)
                .unwrap_or_else(|| div().into_any_element()),
            Tab::Cortex => self
                .cortex
                .clone()
                .map(IntoElement::into_any_element)
                .unwrap_or_else(|| div().into_any_element()),
            Tab::Hooks => self.hooks.clone().into_any_element(),
            Tab::Settings => self
                .settings
                .clone()
                .map(IntoElement::into_any_element)
                .unwrap_or_else(|| div().into_any_element()),
        };
        let navigation = [
            (Tab::Board, "Board"),
            (Tab::Diff, "Project diff"),
            (Tab::TaskDiff, "Task diff"),
            (Tab::Cortex, "Cortex"),
            (Tab::Hooks, "Hooks"),
            (Tab::Settings, "Settings"),
        ];
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div().flex().items_center().gap_1().px_2().py_1().children(
                    navigation
                        .into_iter()
                        .enumerate()
                        .filter(|(_, (tab, _))| *tab != Tab::TaskDiff || self.drawer_visible)
                        .map(|(index, (tab, label))| {
                            Button::new(("workspace-tab", index))
                                .label(label)
                                .small()
                                .ghost()
                                .selected(self.tab == tab)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.select_tab(tab, window, cx)
                                }))
                        }),
                ),
            )
            .child(div().flex_1().min_w_0().min_h_0().child(panel))
    }
}

fn affects_board(event: &AppEvent) -> bool {
    matches!(
        event,
        AppEvent::AgentAborted(_)
            | AppEvent::AgentFinished(_)
            | AppEvent::AgentStatus(_)
            | AppEvent::BoardsUpdated(_)
            | AppEvent::HookFinish(_)
            | AppEvent::PipelineUpdated(_)
            | AppEvent::TaskAdvanced(_)
            | AppEvent::TaskCreated(_)
            | AppEvent::TaskDeleted(_)
            | AppEvent::TaskMoved(_)
            | AppEvent::TaskUpdated(_)
            | AppEvent::TasksUpdated(_)
    )
}
