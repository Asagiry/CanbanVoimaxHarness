use std::{
    collections::HashMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use cvh_core::data::{BoardDef, Task};
use gpui::{
    App, Context, Entity, EventEmitter, MouseButton, SharedString, Stateful, Subscription, Window,
    div, prelude::*, px, rgb,
};
use gpui_component::input::{Input, InputEvent, InputState};

use super::state::{
    BoardState, Column, TaskDrop, card_model, elapsed_badge, is_done, is_pinned, same_family,
};

const PAGE_SIZE: usize = 10;

#[derive(Clone, Debug)]
pub struct NewTask {
    pub board_id: String,
    pub stage_id: String,
    pub title: String,
    pub description: String,
    pub base_branch: Option<String>,
}

/// Shell commands and navigation. A snapshot (not a locally fabricated status)
/// determines how the board looks once a command has completed.
#[derive(Clone, Debug)]
pub enum BoardIntent {
    Refresh,
    SelectBoard(String),
    CreateBoard {
        name: String,
        template: Option<String>,
    },
    SaveBoard(BoardDef),
    DeleteBoard(String),
    OpenTask(String),
    CreateTask(NewTask),
    CreateSubtask(String),
    RunTask(String),
    StopTask(String),
    DeleteTask(String),
    MoveTask {
        task_id: String,
        stage_id: String,
        skip_hooks: bool,
    },
    ReorderTask(TaskDrop),
}

pub struct BoardView {
    state: BoardState,
    search: Entity<InputState>,
    _search_subscription: Subscription,
    pages: HashMap<(String, String), usize>,
    hovered: Option<String>,
    popover: Option<Popover>,
    busy: bool,
    error: Option<String>,
    tick: Option<gpui::Task<()>>,
}

enum Popover {
    Task(String),
    Todo(String),
    Subtasks(String),
    Hooks(String),
    Confirm { title: String, intent: BoardIntent },
    Form(Form),
}

struct Field {
    label: &'static str,
    value: Entity<InputState>,
}

struct Form {
    kind: FormKind,
    fields: Vec<Field>,
    error: Option<String>,
}

enum FormKind {
    Board,
    RenameBoard(String),
    Task {
        board_id: String,
        stage_id: String,
    },
    Column {
        board_id: String,
        stage_id: Option<String>,
    },
}

#[derive(Clone)]
struct CardDrag {
    board_id: String,
    task_id: String,
}

#[derive(Clone)]
struct StageDrag {
    board_id: String,
    stage_id: String,
}

struct DragPreview(SharedString);

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(rgb(0x29293a))
            .text_color(rgb(0xf4f4f5))
            .text_sm()
            .child(self.0.clone())
    }
}

impl EventEmitter<BoardIntent> for BoardView {}

impl BoardView {
    pub(crate) fn task(&self, id: &str) -> Option<&Task> {
        self.state.task(id)
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search tasks…"));
        let subscription = cx.subscribe(&search, |this, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.state.set_search(input.read(cx).value().to_string());
                this.hovered = None;
                cx.notify();
            }
        });
        Self {
            state: BoardState::default(),
            search,
            _search_subscription: subscription,
            pages: HashMap::new(),
            hovered: None,
            popover: None,
            busy: false,
            error: None,
            tick: None,
        }
    }

    /// Replace the complete snapshot, including siblings whose ordering the
    /// backend may have changed even when a command returned just one task.
    pub fn replace_snapshot(
        &mut self,
        boards: Vec<BoardDef>,
        active_board_id: &str,
        tasks: Vec<Task>,
        cx: &mut Context<Self>,
    ) {
        let old_board = self.state.active_board().map(|board| board.id.clone());
        self.state.replace_snapshot(boards, active_board_id, tasks);
        if old_board.as_deref() != self.state.active_board().map(|b| b.id.as_str()) {
            self.popover = None;
            self.hovered = None;
        }
        cx.notify();
    }

    /// The shell may use this for command progress or errors. Snapshot event
    /// updates should not independently clear a command's busy/error state.
    pub fn set_command_status(
        &mut self,
        busy: bool,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.busy = busy;
        self.error = error;
        cx.notify();
    }

    fn dispatch(&mut self, intent: BoardIntent, cx: &mut Context<Self>) {
        if self.busy && !matches!(intent, BoardIntent::OpenTask(_)) {
            return;
        }
        self.popover = None;
        cx.emit(intent);
        cx.notify();
    }

    fn show(&mut self, popover: Popover, cx: &mut Context<Self>) {
        self.popover = Some(popover);
        cx.notify();
    }

    fn open_form(&mut self, kind: FormKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let fields = match &kind {
            FormKind::Board => vec![
                ("Board name", String::new()),
                ("Template (optional)", String::new()),
            ],
            FormKind::RenameBoard(id) => vec![(
                "Board name",
                self.state
                    .boards()
                    .iter()
                    .find(|b| &b.id == id)
                    .map(|b| b.name.clone())
                    .unwrap_or_default(),
            )],
            FormKind::Task { .. } => vec![
                ("Title", String::new()),
                ("Description", String::new()),
                ("Base branch (optional)", String::new()),
            ],
            FormKind::Column { board_id, stage_id } => {
                let stage = self
                    .state
                    .boards()
                    .iter()
                    .find(|b| &b.id == board_id)
                    .and_then(|b| b.stages.iter().find(|s| Some(&s.id) == stage_id.as_ref()));
                vec![
                    (
                        "Column title",
                        stage.map(|s| s.title.clone()).unwrap_or_default(),
                    ),
                    (
                        "Persona (optional)",
                        stage.and_then(|s| s.persona.clone()).unwrap_or_default(),
                    ),
                    (
                        "Color (#rrggbb)",
                        stage.and_then(|s| s.color.clone()).unwrap_or_default(),
                    ),
                    (
                        "Icon (optional)",
                        stage.and_then(|s| s.icon.clone()).unwrap_or_default(),
                    ),
                    (
                        "WIP limit (optional)",
                        stage
                            .and_then(|s| s.wip_limit)
                            .map(|n| n.to_string())
                            .unwrap_or_default(),
                    ),
                ]
            }
        };
        let fields = fields
            .into_iter()
            .map(|(label, initial)| Field {
                label,
                value: cx.new(|cx| {
                    let input = InputState::new(window, cx).placeholder(label);
                    if label == "Description" {
                        input.multi_line(true).rows(3).default_value(initial)
                    } else {
                        input.default_value(initial)
                    }
                }),
            })
            .collect();
        self.show(
            Popover::Form(Form {
                kind,
                fields,
                error: None,
            }),
            cx,
        );
    }

    fn submit_form(&mut self, cx: &mut Context<Self>) {
        let Some(Popover::Form(form)) = self.popover.as_mut() else {
            return;
        };
        match form.intent(&self.state, cx) {
            Ok(intent) => self.dispatch(intent, cx),
            Err(error) => {
                form.error = Some(error.to_owned());
                cx.notify();
            }
        }
    }

    fn request_card_drop(
        &mut self,
        card: &CardDrag,
        destination: &str,
        before: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if !self
            .state
            .active_board()
            .is_some_and(|b| b.id == card.board_id)
        {
            return;
        }
        let limit = self.page_limit(&card.board_id, destination);
        if let Some(drop) = self
            .state
            .plan_drop(&card.task_id, destination, before, limit)
        {
            self.dispatch(BoardIntent::ReorderTask(drop), cx);
        }
    }

    fn page_limit(&self, board: &str, stage: &str) -> usize {
        self.pages
            .get(&(board.to_owned(), stage.to_owned()))
            .copied()
            .unwrap_or(PAGE_SIZE)
    }

    fn button(
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
    ) -> Stateful<gpui::Div> {
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(0x25252c))
            .text_xs()
            .cursor_pointer()
            .hover(|el| el.bg(rgb(0x383844)))
            .child(label.into())
    }

    fn intent_button(
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        intent: BoardIntent,
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        Self::button(id, label).on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.dispatch(intent.clone(), cx);
        }))
    }

    fn render_column(
        &self,
        board: &BoardDef,
        column: Column<'_>,
        now: i64,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let index = column.stage_index;
        let stage = &board.stages[index];
        let pinned = is_pinned(board, index);
        let limit = self.page_limit(&board.id, &stage.id);
        let remaining = column.cards.len().saturating_sub(limit);
        let at_limit = stage
            .wip_limit
            .is_some_and(|w| w > 0 && column.cards.len() >= w as usize);
        let accent = color_value(stage.color.as_deref()).unwrap_or(0x64748b);
        let dest = stage.id.clone();
        let header_dest = dest.clone();
        let append_dest = dest.clone();
        let edit_board = board.id.clone();
        let edit_stage = dest.clone();
        let page_key = (board.id.clone(), dest.clone());
        let has_hook = stage.hooks.values().any(|hook| !hook.script().is_empty())
            || stage
                .on_enter_script
                .as_ref()
                .is_some_and(|s| !s.is_empty());
        let title = SharedString::from(stage.title.clone());
        div()
            .id(SharedString::from(format!("{}/{}", board.id, dest)))
            .w(px(284.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .rounded_lg()
            .border_1()
            .border_color(rgb(0x29292f))
            .bg(rgb(0x111114))
            .child(div().h(px(2.)).w_full().bg(rgb(accent)))
            .child(
                div()
                    .id("heading")
                    .px_2()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .bg(rgb(0x17171b))
                    .when(!pinned && !self.busy, |el| {
                        el.cursor_move().on_drag(
                            StageDrag {
                                board_id: board.id.clone(),
                                stage_id: stage.id.clone(),
                            },
                            move |_, _, _, cx| cx.new(|_| DragPreview(title.clone())),
                        )
                    })
                    .on_drop(cx.listener(move |this, dragged: &StageDrag, _, cx| {
                        if this
                            .state
                            .active_board()
                            .is_some_and(|b| b.id == dragged.board_id)
                            && let Some(board) =
                                this.state.reordered_board(&dragged.stage_id, &header_dest)
                        {
                            this.dispatch(BoardIntent::SaveBoard(board), cx);
                        }
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(stage.title.clone()),
                    )
                    .when(has_hook, |el| {
                        el.child(div().text_xs().text_color(rgb(accent)).child("Hook"))
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(if at_limit { 0xf87171 } else { 0xa1a1aa }))
                            .child(column.cards.len().to_string()),
                    )
                    .child(Self::button("edit", "Edit").on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.open_form(
                                FormKind::Column {
                                    board_id: edit_board.clone(),
                                    stage_id: Some(edit_stage.clone()),
                                },
                                window,
                                cx,
                            );
                        },
                    ))),
            )
            .child(
                div()
                    .id("cards")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .on_drop(cx.listener(move |this, drag: &CardDrag, _, cx| {
                        this.request_card_drop(drag, &append_dest, None, cx);
                    }))
                    .children(
                        column
                            .cards
                            .into_iter()
                            .take(limit)
                            .map(|task| self.render_card(board, index, task, now, cx)),
                    )
                    .child(
                        div()
                            .id("append")
                            .py_2()
                            .text_xs()
                            .text_center()
                            .rounded_md()
                            .text_color(rgb(0xa1a1aa))
                            .drag_over::<CardDrag>(|el, _, _, _| el.bg(rgb(0x25253c)))
                            .child("Drop at end"),
                    )
                    .when(remaining > 0, |el| {
                        el.child(
                            Self::button(
                                "more",
                                format!(
                                    "Show {} more ({remaining} remaining)",
                                    remaining.min(PAGE_SIZE)
                                ),
                            )
                            .w_full()
                            .text_center()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.pages
                                        .entry(page_key.clone())
                                        .and_modify(|n| *n += PAGE_SIZE)
                                        .or_insert(PAGE_SIZE * 2);
                                    cx.notify();
                                },
                            )),
                        )
                    }),
            )
    }

    fn render_card(
        &self,
        board: &BoardDef,
        stage_index: usize,
        task: &Task,
        now: i64,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let stage = &board.stages[stage_index];
        let terminal = is_done(board, stage_index);
        let id = task.id.clone();
        let hover_id = id.clone();
        let menu_id = id.clone();
        let button_menu_id = id.clone();
        let drop_before = id.clone();
        let drop_dest = stage.id.clone();
        let title = SharedString::from(task.title.clone());
        let status = task
            .status
            .as_deref()
            .unwrap_or(if terminal { "done" } else { "idle" });
        let elapsed = elapsed_badge(task, board, stage_index, now).map(format_elapsed);
        let parent = task.parent_id.as_deref().and_then(|id| self.state.task(id));
        let branch = task
            .branch
            .as_ref()
            .or_else(|| parent.and_then(|t| t.branch.as_ref()));
        let base = task
            .base_branch
            .as_ref()
            .or_else(|| parent.and_then(|t| t.base_branch.as_ref()));
        let branch_label = match (base, branch) {
            (Some(base), Some(branch)) if base != branch => Some(format!("{base} → {branch}")),
            (Some(branch), _) | (_, Some(branch)) => Some(branch.clone()),
            _ => None,
        };
        let todos = task.todos.as_deref().unwrap_or_default();
        let done_todos = todos
            .iter()
            .filter(|todo| todo.status == "completed")
            .count();
        let sub_count = if terminal {
            self.state.subtasks(&id).count()
        } else {
            0
        };
        let hook_count = task
            .hook_states
            .as_ref()
            .and_then(|h| h.as_object())
            .map_or(0, |h| h.len());
        let highlighted = self
            .hovered
            .as_deref()
            .is_some_and(|other| same_family(&id, other));
        div()
            .id(SharedString::from(id.clone()))
            .mb_2()
            .p_2()
            .rounded_lg()
            .border_1()
            .border_color(rgb(if highlighted { 0x6366f1 } else { 0x303039 }))
            .bg(rgb(0x1a1a1f))
            .cursor_pointer()
            .drag_over::<CardDrag>(|el, _, _, _| el.border_color(rgb(0x818cf8)))
            .on_drop(cx.listener(move |this, drag: &CardDrag, _, cx| {
                this.request_card_drop(drag, &drop_dest, Some(&drop_before), cx)
            }))
            .when(!self.busy, |el| {
                el.on_drag(
                    CardDrag {
                        board_id: board.id.clone(),
                        task_id: id.clone(),
                    },
                    move |_, _, _, cx| cx.new(|_| DragPreview(title.clone())),
                )
            })
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.hovered = Some(hover_id.clone());
                } else if this.hovered.as_ref() == Some(&hover_id) {
                    this.hovered = None;
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.show(Popover::Task(menu_id.clone()), cx);
                }),
            )
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _, _, cx| this.dispatch(BoardIntent::OpenTask(id.clone()), cx)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(0xa5b4fc))
                            .child(task.id.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(rgb(status_color(status)))
                            .child(elapsed.map_or_else(
                                || status.replace('_', " "),
                                |elapsed| format!("{} {elapsed}", status.replace('_', " ")),
                            )),
                    )
                    .child(Self::button("actions", "⋯").on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.show(Popover::Task(button_menu_id.clone()), cx);
                        },
                    ))),
            )
            .child(div().mt_1().text_sm().child(task.title.clone()))
            .when_some(branch_label, |el, branch| {
                el.child(
                    div()
                        .mt_1()
                        .text_xs()
                        .truncate()
                        .text_color(rgb(0xa1a1aa))
                        .child(branch),
                )
            })
            .when_some(card_model(task, board, stage_index), |el, model| {
                el.child(
                    div()
                        .text_xs()
                        .truncate()
                        .text_color(rgb(0xa1a1aa))
                        .child(model.to_owned()),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .mt_1()
                    .when(!todos.is_empty(), |row| {
                        row.child(
                            Self::button("todo", format!("Todo {done_todos}/{}", todos.len()))
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.show(Popover::Todo(id.clone()), cx);
                                    }
                                })),
                        )
                    })
                    .when(sub_count > 0, |row| {
                        row.child(
                            Self::button("subtasks", format!("Subtasks {sub_count}")).on_click(
                                cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.show(Popover::Subtasks(id.clone()), cx);
                                    }
                                }),
                            ),
                        )
                    })
                    .when(hook_count > 0, |row| {
                        row.child(
                            Self::button("hooks", format!("Hooks {hook_count}")).on_click(
                                cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.show(Popover::Hooks(id.clone()), cx);
                                    }
                                }),
                            ),
                        )
                    })
                    .when_some(task.waiting_for_subtask_id.clone(), |row, subtask| {
                        row.child(Self::intent_button(
                            "waiting",
                            format!("Waiting for {subtask}"),
                            BoardIntent::OpenTask(subtask),
                            cx,
                        ))
                    }),
            )
    }

    fn render_panel(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let popover = self.popover.as_ref()?;
        let content = div()
            .id("panel")
            .p_3()
            .gap_2()
            .flex()
            .flex_col()
            .max_h(px(345.))
            .overflow_y_scroll()
            .bg(rgb(0x17171b))
            .border_b_1()
            .border_color(rgb(0x303039));
        Some(
            match popover {
                Popover::Form(form) => content
                    .children(form.fields.iter().map(|field| {
                        div()
                            .max_w(px(460.))
                            .text_xs()
                            .child(field.label)
                            .child(Input::new(&field.value))
                    }))
                    .when_some(form.error.clone(), |el, error| {
                        el.child(div().text_color(rgb(0xf87171)).child(error))
                    })
                    .child(
                        Self::button("save", "Save")
                            .on_click(cx.listener(|this, _, _, cx| this.submit_form(cx))),
                    ),
                Popover::Confirm { title, intent } => content.child(title.clone()).child(
                    Self::intent_button("confirm", "Confirm", intent.clone(), cx),
                ),
                Popover::Task(id) => {
                    let task = self.state.task(id)?;
                    let board = self.state.active_board()?;
                    let intent = BoardIntent::DeleteTask(id.clone());
                    let title = format!("Delete {} — {}?", id, task.title);
                    content
                        .child(format!("{} — {}", id, task.title))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .child(Self::intent_button(
                                    "open",
                                    "Open task",
                                    BoardIntent::OpenTask(id.clone()),
                                    cx,
                                ))
                                .when(task.status.as_deref() == Some("running"), |el| {
                                    el.child(Self::intent_button(
                                        "stop",
                                        "Stop agent",
                                        BoardIntent::StopTask(id.clone()),
                                        cx,
                                    ))
                                })
                                .when(task.status.as_deref() != Some("running"), |el| {
                                    el.child(Self::intent_button(
                                        "run",
                                        "Run agent",
                                        BoardIntent::RunTask(id.clone()),
                                        cx,
                                    ))
                                })
                                .child(Self::intent_button(
                                    "subtask",
                                    "Create subtask",
                                    BoardIntent::CreateSubtask(id.clone()),
                                    cx,
                                ))
                                .child(Self::button("delete", "Delete task").on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.show(
                                            Popover::Confirm {
                                                title: title.clone(),
                                                intent: intent.clone(),
                                            },
                                            cx,
                                        );
                                    }),
                                )),
                        )
                        .child(
                            div().flex().flex_wrap().gap_1().children(
                                board
                                    .stages
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, s)| !s.id.eq_ignore_ascii_case(&task.stage_id))
                                    .flat_map(|(i, s)| {
                                        let button = |skip_hooks| {
                                            Self::intent_button(
                                                SharedString::from(format!(
                                                    "move-{}-{skip_hooks}",
                                                    s.id
                                                )),
                                                format!(
                                                    "Move to {}{}",
                                                    s.title,
                                                    if skip_hooks { " (skip hooks)" } else { "" }
                                                ),
                                                BoardIntent::MoveTask {
                                                    task_id: id.clone(),
                                                    stage_id: s.id.clone(),
                                                    skip_hooks,
                                                },
                                                cx,
                                            )
                                        };
                                        std::iter::once(button(false))
                                            .chain(is_done(board, i).then(|| button(true)))
                                    }),
                            ),
                        )
                }
                Popover::Todo(id) => content.child(format!("{id} checklist")).children(
                    self.state
                        .task(id)?
                        .todos
                        .as_deref()
                        .unwrap_or_default()
                        .iter()
                        .map(|todo| {
                            div().text_sm().child(format!(
                                "[{}] {}",
                                todo.status.replace('_', " "),
                                todo.content
                            ))
                        }),
                ),
                Popover::Subtasks(id) => {
                    content
                        .child(format!("{id} subtasks"))
                        .children(self.state.subtasks(id).map(|task| {
                            Self::intent_button(
                                SharedString::from(task.id.clone()),
                                format!("{} — {}", task.id, task.title),
                                BoardIntent::OpenTask(task.id.clone()),
                                cx,
                            )
                        }))
                }
                Popover::Hooks(id) => content.child(format!("{id} hooks")).children(
                    self.state
                        .task(id)?
                        .hook_states
                        .as_ref()?
                        .as_object()?
                        .iter()
                        .map(|(hook, state)| {
                            let status = state
                                .get("status")
                                .and_then(|s| s.as_str())
                                .unwrap_or("recorded");
                            div().text_sm().child(format!("{hook}: {status}"))
                        }),
                ),
            }
            .child(Self::button("dismiss", "Close").on_click(cx.listener(
                |this, _, _, cx| {
                    this.popover = None;
                    cx.notify();
                },
            ))),
        )
    }
}

impl Render for BoardView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let columns = self.state.columns();
        let running = columns
            .iter()
            .flat_map(|c| c.cards.iter())
            .any(|t| t.status.as_deref() == Some("running"));
        if running && self.tick.is_none() {
            let timer = cx.background_executor().timer(Duration::from_secs(1));
            self.tick = Some(cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    this.tick = None;
                    cx.notify();
                });
            }));
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_millis()).ok())
            .unwrap_or_default();
        let active = self.state.active_board();
        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(rgb(0x0d0d10))
            .text_color(rgb(0xf4f4f5))
            .child(
                div()
                    .id("board-tabs")
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .flex_shrink_0()
                    .overflow_x_scroll()
                    .children(self.state.boards().iter().map(|board| {
                        let selected = active.is_some_and(|b| b.id == board.id);
                        Self::intent_button(
                            SharedString::from(board.id.clone()),
                            board.name.clone(),
                            BoardIntent::SelectBoard(board.id.clone()),
                            cx,
                        )
                        .when(selected, |el| {
                            el.bg(rgb(0x373460)).font_weight(gpui::FontWeight::SEMIBOLD)
                        })
                    }))
                    .child(
                        Self::button("create-board", "+ Board").on_click(cx.listener(
                            |this, _, window, cx| this.open_form(FormKind::Board, window, cx),
                        )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .pb_2()
                    .child(
                        div()
                            .w(px(240.))
                            .child(Input::new(&self.search).cleanable(true)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .child(format!("{} tasks", self.state.root_count())),
                    )
                    .when_some(active, |row, board| {
                        let board_id = board.id.clone();
                        let rename_id = board_id.clone();
                        let column_id = board_id.clone();
                        let intake = board
                            .stages
                            .iter()
                            .find(|s| s.is_intake == Some(true))
                            .or_else(|| board.stages.first());
                        row.child(Self::button("rename-board", "Rename").on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_form(FormKind::RenameBoard(rename_id.clone()), window, cx)
                            },
                        )))
                        .child(Self::button("add-column", "+ Column").on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_form(
                                    FormKind::Column {
                                        board_id: column_id.clone(),
                                        stage_id: None,
                                    },
                                    window,
                                    cx,
                                )
                            },
                        )))
                        .when_some(intake, |el, stage| {
                            let stage_id = stage.id.clone();
                            let task_board = board_id.clone();
                            el.child(Self::button("create-task", "+ Task").on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.open_form(
                                        FormKind::Task {
                                            board_id: task_board.clone(),
                                            stage_id: stage_id.clone(),
                                        },
                                        window,
                                        cx,
                                    )
                                },
                            )))
                        })
                        .when(self.state.boards().len() > 1, |el| {
                            let title = format!("Delete board \"{}\"?", board.name);
                            el.child(Self::button("delete-board", "Delete board").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.show(
                                        Popover::Confirm {
                                            title: title.clone(),
                                            intent: BoardIntent::DeleteBoard(board_id.clone()),
                                        },
                                        cx,
                                    );
                                }),
                            ))
                        })
                    })
                    .child(Self::intent_button(
                        "refresh",
                        "Refresh",
                        BoardIntent::Refresh,
                        cx,
                    ))
                    .when(self.busy, |el| {
                        el.child(div().text_xs().child("Saving / loading…"))
                    }),
            )
            .when_some(self.error.clone(), |el, error| {
                el.child(div().p_2().text_sm().text_color(rgb(0xf87171)).child(error))
            })
            .children(self.render_panel(cx))
            .child(
                div()
                    .id("board-columns")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_3()
                    .p_3()
                    .overflow_x_scroll()
                    .when_some(active, |el, board| {
                        el.children(
                            columns
                                .into_iter()
                                .map(|col| self.render_column(board, col, now, cx)),
                        )
                    })
                    .when(active.is_none() && !self.busy, |el| {
                        el.child(div().text_sm().child("No board loaded."))
                    }),
            )
    }
}

impl Form {
    fn intent(&self, state: &BoardState, cx: &App) -> Result<BoardIntent, &'static str> {
        let value = |idx: usize| {
            self.fields
                .get(idx)
                .map(|field| field.value.read(cx).value().trim().to_owned())
                .filter(|s| !s.is_empty())
        };
        let name = value(0).ok_or("A name or title is required.")?;
        let find_board = |id: &str| {
            state
                .boards()
                .iter()
                .find(|b| b.id == id)
                .cloned()
                .ok_or("Board no longer exists.")
        };
        Ok(match &self.kind {
            FormKind::Board => BoardIntent::CreateBoard {
                name,
                template: value(1),
            },
            FormKind::RenameBoard(id) => {
                let mut board = find_board(id)?;
                board.name = name;
                BoardIntent::SaveBoard(board)
            }
            FormKind::Task { board_id, stage_id } => {
                let board = find_board(board_id)?;
                if !board.stages.iter().any(|s| &s.id == stage_id) {
                    return Err("Column no longer exists.");
                }
                BoardIntent::CreateTask(NewTask {
                    board_id: board_id.clone(),
                    stage_id: stage_id.clone(),
                    title: name,
                    description: value(1).unwrap_or_default(),
                    base_branch: value(2),
                })
            }
            FormKind::Column { board_id, stage_id } => {
                let mut board = find_board(board_id)?;
                let color = value(2);
                if color
                    .as_deref()
                    .is_some_and(|s| color_value(Some(s)).is_none())
                {
                    return Err("Color must be #rrggbb.");
                }
                let wip_limit = value(4)
                    .map(|s| {
                        s.parse::<u32>()
                            .ok()
                            .filter(|n| *n > 0)
                            .ok_or("WIP limit must be a positive number.")
                    })
                    .transpose()?;
                let index = if let Some(id) = stage_id {
                    board
                        .stages
                        .iter()
                        .position(|s| &s.id == id)
                        .ok_or("Column no longer exists.")?
                } else {
                    let raw = name
                        .to_ascii_lowercase()
                        .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
                    let slug = raw
                        .split('-')
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("-");
                    let slug = if slug.is_empty() {
                        "stage".to_owned()
                    } else {
                        slug
                    };
                    let id = std::iter::once(slug.clone())
                        .chain((2..).map(|i| format!("{slug}-{i}")))
                        .find(|id| {
                            !matches!(
                                id.as_str(),
                                "backlog" | "ready" | "done" | "waiting" | "development" | "dev"
                            ) && !board.stages.iter().any(|s| s.id.eq_ignore_ascii_case(id))
                        })
                        .ok_or("Could not allocate a column ID.")?;
                    let index = board
                        .stages
                        .iter()
                        .position(|s| s.terminal == Some(true) || s.id == "ready")
                        .unwrap_or(board.stages.len());
                    board.stages.insert(index, Default::default());
                    board.stages[index].id = id;
                    index
                };
                let stage = &mut board.stages[index];
                stage.title = name;
                stage.persona = value(1);
                stage.color = color;
                stage.icon = value(3);
                stage.wip_limit = wip_limit;
                BoardIntent::SaveBoard(board)
            }
        })
    }
}

fn color_value(color: Option<&str>) -> Option<u32> {
    let hex = color?.strip_prefix('#')?;
    (hex.len() == 6)
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

fn format_elapsed(seconds: i64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds / 60) % 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn status_color(status: &str) -> u32 {
    match status {
        "running" | "done" => 0x4ade80,
        "blocked" => 0xf87171,
        "paused" | "waiting_review" | "waiting_subtask" | "waiting_subagent" => 0xfbbf24,
        _ => 0xa1a1aa,
    }
}
