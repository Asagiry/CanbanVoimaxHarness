use super::{Activity, ActivityKind, Draft, DrawerState, HistoryRequest, SessionKey, ToolStatus};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, ListAlignment, ListState, SharedString,
    Subscription, Window, div, list, prelude::*, px,
};
use gpui_component::{
    ActiveTheme, StyledExt,
    input::{Input, InputEvent, InputState},
    text::TextView,
};
use std::{collections::HashMap, path::PathBuf};

/// Presentation intents only. The shell dispatches these through the
/// existing service against the explicit session, never the ambient task.
#[derive(Clone, Debug)]
pub enum DrawerIntent {
    LoadHistory(HistoryRequest),
    RunTask(String),
    Stop(SessionKey),
    Send {
        session: SessionKey,
        draft: Draft,
    },
    Answer {
        session: SessionKey,
        question_id: String,
        answer: String,
    },
}

pub struct DrawerView {
    state: DrawerState,
    list: ListState,
    list_session: Option<(PathBuf, SessionKey)>,
    list_reset: bool,
    composer: Entity<InputState>,
    composer_session: Option<(PathBuf, SessionKey)>,
    _composer_subscription: Subscription,
    objectives: HashMap<(PathBuf, String), Objective>,
    question_choices: HashMap<String, Vec<String>>,
    answers: HashMap<String, String>,
}

impl EventEmitter<DrawerIntent> for DrawerView {}

struct Objective {
    title: String,
    description: String,
    attachments: usize,
}

impl DrawerView {
    pub fn new(project: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer = cx.new(|cx| {
            InputState::new(window, cx)
                .multi_line(true)
                .placeholder("Message the agent…")
        });
        let subscription = cx.subscribe(&composer, |this, input, event, cx| {
            if matches!(event, InputEvent::Change)
                && this
                    .composer_session
                    .as_ref()
                    .is_some_and(|(project, key)| {
                        project == this.state.project() && Some(key) == this.state.active_session()
                    })
            {
                let mut draft = this.state.active_draft().cloned().unwrap_or_default();
                let value = input.read(cx).value();
                if value.as_str() != draft.text {
                    draft.text = value.to_string();
                    this.state.set_active_draft(draft);
                    cx.notify();
                }
            }
        });
        Self {
            state: DrawerState::new(project),
            list: ListState::new(0, ListAlignment::Bottom, px(480.)),
            list_session: None,
            list_reset: false,
            composer,
            composer_session: None,
            _composer_subscription: subscription,
            objectives: HashMap::new(),
            question_choices: HashMap::new(),
            answers: HashMap::new(),
        }
    }

    pub fn state(&self) -> &DrawerState {
        &self.state
    }

    pub fn record_answer(&mut self, id: String, answer: String, cx: &mut Context<Self>) {
        self.question_choices.remove(&id);
        self.answers.insert(id, answer);
        cx.notify();
    }

    /// Apply a batch of existing core events, then issue one GPUI notification.
    pub fn update_state<R>(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut DrawerState) -> R,
    ) -> R {
        let result = update(&mut self.state);
        cx.notify();
        result
    }

    pub fn open_task(&mut self, task_id: impl Into<String>, cx: &mut Context<Self>) {
        let request = self.state.open_task(task_id);
        cx.emit(DrawerIntent::LoadHistory(request));
        cx.notify();
    }

    pub fn open_task_with_objective(
        &mut self,
        task: &cvh_core::data::Task,
        cx: &mut Context<Self>,
    ) {
        self.objectives
            .retain(|(project, _), _| project == self.state.project());
        self.objectives.insert(
            (self.state.project().to_owned(), task.id.clone()),
            Objective {
                title: task.title.clone(),
                description: task.description.clone(),
                attachments: task.attachments.as_ref().map(Vec::len).unwrap_or_default(),
            },
        );
        self.open_task(task.id.clone(), cx);
    }

    pub fn complete_history(
        &mut self,
        request: HistoryRequest,
        rows: Result<Vec<cvh_core::data::ActivityItem>, String>,
        cx: &mut Context<Self>,
    ) {
        let active = self.state.active_session() == Some(request.session());
        if self.state.complete_history(request, rows) {
            self.list_reset |= active;
            cx.notify();
        }
    }

    fn render_row(
        &self,
        index: usize,
        window: &mut Window,
        cx: &mut App,
        owner: &Entity<Self>,
    ) -> AnyElement {
        let Some(conversation) = self.state.active_conversation() else {
            return div().into_any_element();
        };
        let Some(activity) = conversation.row(index) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let border = theme.border;
        let foreground = theme.foreground;
        let muted = theme.muted_foreground;
        let danger = theme.danger;
        let card = theme.secondary;
        let fold_id = activity
            .tool
            .as_ref()
            .map(|tool| tool.call_id.as_str())
            .unwrap_or(&activity.id);
        let collapsed = conversation.is_collapsed(fold_id, activity.kind);
        let session = self
            .state
            .active_session()
            .map(SessionKey::agent_id)
            .unwrap_or_default();
        let id = format!("drawer-{session}-{}-{index}", activity.id);
        let header = if let Some(tool) = &activity.tool {
            let batch = tool
                .batch
                .as_ref()
                .map(|batch| format!(" · Batch {}/{}", batch.index, batch.total))
                .unwrap_or_default();
            let status = match tool.status {
                ToolStatus::Unknown => "",
                ToolStatus::Queued => " · queued",
                ToolStatus::Running => " · running",
                ToolStatus::Success => " · succeeded",
                ToolStatus::Failed => " · failed",
                ToolStatus::Stopped => " · stopped",
            };
            format!("{}{status}{batch}", tool.name)
        } else if activity.is_final {
            "Final response".into()
        } else {
            activity.kind.label().into()
        };
        let foldable = matches!(activity.kind, ActivityKind::Thought | ActivityKind::Tool);
        let caption = if foldable {
            format!("{} {header}", if collapsed { "▸" } else { "▾" })
        } else {
            header
        };
        let duration = activity
            .tool
            .as_ref()
            .and_then(|tool| tool.duration_ms)
            .or(activity.duration_ms);
        let duration = duration
            .filter(|duration| *duration >= 1.)
            .map(|duration| format!("  {:.1}s", duration / 1000.))
            .unwrap_or_default();
        let mut label = div()
            .id(SharedString::from(format!("{id}-heading")))
            .text_xs()
            .text_color(if activity.kind == ActivityKind::Error {
                danger
            } else {
                muted
            })
            .child(format!("{caption}{duration}"));
        if foldable {
            let owner = owner.downgrade();
            let activity_id = fold_id.to_owned();
            label = label.cursor_pointer().on_click(move |_, _, cx| {
                let _ = owner.update(cx, |this, cx| {
                    this.state.toggle_active_collapsed(&activity_id);
                    cx.notify();
                });
            });
        }
        let mut item = div().px_3().py_1().child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(card)
                .text_color(foreground)
                .child(label),
        );
        if !collapsed {
            item = item.child(
                div()
                    .px_3()
                    .pb_3()
                    .child(render_body(activity, &id, window, cx)),
            );
        }
        if activity.kind == ActivityKind::Question {
            if let Some(question) = self.question_controls(activity, &id, owner) {
                item = item.child(question);
            }
        }
        if let Some(tool) = activity
            .tool
            .as_ref()
            .filter(|tool| tool.subagent_id().is_some())
        {
            let tool_id = tool.call_id.clone();
            let owner = owner.downgrade();
            item = item.child(
                div()
                    .id(SharedString::from(format!("{id}-subagent")))
                    .px_3()
                    .text_xs()
                    .cursor_pointer()
                    .child("Open subagent →")
                    .on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if let Some(request) = this.state.open_subagent(tool_id.clone()) {
                                cx.emit(DrawerIntent::LoadHistory(request));
                                cx.notify();
                            }
                        });
                    }),
            );
        }
        item.into_any_element()
    }

    fn question_controls(
        &self,
        activity: &Activity,
        row_id: &str,
        owner: &Entity<Self>,
    ) -> Option<gpui::Div> {
        let detail = activity.detail.as_ref()?;
        let params = detail.get("params")?;
        let question_id = params
            .get("questionId")
            .and_then(serde_json::Value::as_str)
            .or_else(|| activity.id.strip_prefix("q-"))?
            .to_owned();
        let answer = self
            .answers
            .get(&question_id)
            .map(String::as_str)
            .or_else(|| {
                params
                    .get("selectedAnswer")
                    .and_then(serde_json::Value::as_str)
            });
        let mut controls = div().px_3().pb_2().flex().flex_wrap().gap_2().text_sm();
        if let Some(answer) = answer {
            return Some(controls.child(format!("Answered: {answer}")));
        }
        let session = self.state.active_session()?.clone();
        let multiple = params
            .get("multiple")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let choices = self
            .question_choices
            .get(&question_id)
            .cloned()
            .unwrap_or_default();
        let button = |id: String, text: String| {
            div()
                .id(SharedString::from(id))
                .border_1()
                .rounded_md()
                .px_2()
                .py_1()
                .cursor_pointer()
                .child(text)
        };
        if let Some(options) = params.get("options").and_then(serde_json::Value::as_array) {
            controls =
                controls.children(options.iter().enumerate().filter_map(|(index, option)| {
                    let label = option
                        .as_str()
                        .or_else(|| option.get("label")?.as_str())?
                        .to_owned();
                    let owner = owner.downgrade();
                    let session = session.clone();
                    let question_id = question_id.clone();
                    let caption = if choices.contains(&label) {
                        format!("✓ {label}")
                    } else {
                        label.clone()
                    };
                    Some(
                        button(format!("{row_id}-option-{index}"), caption).on_click(
                            move |_, _, cx| {
                                let _ = owner.update(cx, |drawer, cx| {
                                    if multiple {
                                        let selected = drawer
                                            .question_choices
                                            .entry(question_id.clone())
                                            .or_default();
                                        if let Some(index) =
                                            selected.iter().position(|choice| choice == &label)
                                        {
                                            selected.remove(index);
                                        } else {
                                            selected.push(label.clone());
                                        }
                                        cx.notify();
                                    } else {
                                        cx.emit(DrawerIntent::Answer {
                                            session: session.clone(),
                                            question_id: question_id.clone(),
                                            answer: label.clone(),
                                        });
                                    }
                                });
                            },
                        ),
                    )
                }));
        }
        let owner = owner.downgrade();
        Some(
            controls.child(
                button(
                    format!("{row_id}-answer"),
                    if choices.is_empty() {
                        "Answer with message draft".into()
                    } else {
                        "Submit selected answers".into()
                    },
                )
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |drawer, cx| {
                        let answer = if choices.is_empty() {
                            drawer
                                .state
                                .active_draft()
                                .map(|draft| draft.text.trim().to_owned())
                                .unwrap_or_default()
                        } else {
                            choices.join(", ")
                        };
                        if !answer.is_empty() {
                            cx.emit(DrawerIntent::Answer {
                                session: session.clone(),
                                question_id: question_id.clone(),
                                answer,
                            });
                        }
                    });
                }),
            ),
        )
    }
}

fn render_body(activity: &Activity, id: &str, window: &mut Window, cx: &mut App) -> AnyElement {
    if let Some(tool) = &activity.tool {
        return div()
            .flex()
            .flex_col()
            .gap_2()
            .text_sm()
            .when_some(tool.arguments.as_ref(), |row, args| {
                row.child(args.to_string())
            })
            .when_some(tool.result.as_ref(), |row, result| {
                row.child(SharedString::from(result.clone()))
            })
            .into_any_element();
    }
    let mut row = div().flex().flex_col().gap_1().text_sm();
    if !activity.content.is_empty() {
        row = if matches!(activity.kind, ActivityKind::Output | ActivityKind::Summary)
            && activity.is_final
        {
            row.child(
                TextView::markdown(
                    SharedString::from(format!("{id}-markdown")),
                    SharedString::from(activity.content.clone()),
                    window,
                    cx,
                )
                .selectable(true),
            )
        } else {
            row.child(SharedString::from(activity.content.clone()))
        };
    }
    if !activity.images.is_empty() {
        row = row.child(format!("{} image attachment(s)", activity.images.len()));
    }
    row.into_any_element()
}

impl Render for DrawerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(session) = self.state.active_session().cloned() else {
            self.list_session = None;
            self.composer_session = None;
            return div().into_any_element();
        };
        let selection = (self.state.project().to_owned(), session.clone());
        let text = self
            .state
            .active_draft()
            .map(|draft| draft.text.as_str())
            .unwrap_or_default();
        if self.composer.read(cx).value().as_str() != text {
            let text = text.to_owned();
            self.composer_session = None;
            self.composer
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
        self.composer_session = Some(selection.clone());

        let objective = match &session {
            SessionKey::Task(task_id) => {
                self.objectives.get(&(selection.0.clone(), task_id.clone()))
            }
            SessionKey::Subagent { .. } => None,
        };

        let count = self
            .state
            .active_conversation()
            .map(|conversation| conversation.len())
            .unwrap_or(0);
        let previous_count = self.list.item_count();
        if self.list_reset
            || self.list_session.as_ref() != Some(&selection)
            || count < previous_count
        {
            self.list.reset(count);
            self.list_session = Some(selection);
            self.list_reset = false;
        } else if count > previous_count {
            self.list
                .splice(previous_count..previous_count, count - previous_count);
        }

        let owner = cx.entity();
        let list = list(self.list.clone(), move |index, window, cx| {
            owner.update(cx, |this, cx| this.render_row(index, window, cx, &owner))
        })
        .flex_1()
        .min_h_0();
        let border = cx.theme().border;
        let hover = cx.theme().secondary_hover;
        let muted = cx.theme().muted_foreground;
        let background = cx.theme().background;
        let danger = cx.theme().danger;
        let button = |id, text| {
            div()
                .id(id)
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(text)
        };
        let heading = match &session {
            SessionKey::Task(task) => match objective {
                Some(objective) => format!("{} · {task}", objective.title),
                None => format!("Agent console · {task}"),
            },
            SessionKey::Subagent { subagent_id, .. } => format!("Subagent · {subagent_id}"),
        };
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(border)
            .child(
                button("drawer-back", "‹").on_click(cx.listener(|this, _, _, cx| {
                    this.state.back();
                    cx.notify();
                })),
            )
            .child(div().flex_1().font_semibold().child(heading))
            .child(
                button("drawer-close", "×").on_click(cx.listener(|this, _, _, cx| {
                    this.state.close();
                    cx.notify();
                })),
            );

        let running = self.state.active_is_running();
        let mut toolbar = div().flex().items_center().gap_2().text_sm();
        if running {
            let target = session.clone();
            toolbar = toolbar.child(button("drawer-stop", "Stop").on_click(cx.listener(
                move |_, _, _, cx| {
                    cx.emit(DrawerIntent::Stop(target.clone()));
                },
            )));
        } else if let SessionKey::Task(task) = session {
            toolbar = toolbar.child(button("drawer-run", "Run").on_click(cx.listener(
                move |_, _, _, cx| {
                    cx.emit(DrawerIntent::RunTask(task.clone()));
                },
            )));
        }
        toolbar = toolbar.child(
            button("drawer-send", if running { "Steer" } else { "Send" }).on_click(cx.listener(
                |this, _, _, cx| {
                    if let (Some(session), Some(draft)) =
                        (this.state.active_session(), this.state.active_draft())
                    {
                        if !draft.text.trim().is_empty() || !draft.images.is_empty() {
                            cx.emit(DrawerIntent::Send {
                                session: session.clone(),
                                draft: draft.clone(),
                            });
                        }
                    }
                },
            )),
        );

        let mut root = div()
            .flex()
            .flex_col()
            .min_h_0()
            .w_full()
            .h_full()
            .bg(background)
            .border_l_1()
            .border_color(border)
            .child(header);
        if let Some(error) = self.state.active_history_error() {
            root = root.child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(danger)
                    .child(format!("Could not load conversation: {error}"))
                    .child(button("drawer-reload", "Retry").on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(request) = this.state.request_active() {
                                cx.emit(DrawerIntent::LoadHistory(request));
                                cx.notify();
                            }
                        },
                    ))),
            );
        } else if self.state.active_history_pending() && count == 0 {
            root = root.child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(muted)
                    .child("Loading history…"),
            );
        }
        if let Some(objective) = objective {
            if !objective.description.trim().is_empty() || objective.attachments > 0 {
                root = root.child(
                    div()
                        .p_3()
                        .text_sm()
                        .border_b_1()
                        .border_color(border)
                        .child(div().text_xs().text_color(muted).child("Objective"))
                        .child(objective.description.clone())
                        .when(objective.attachments > 0, |card| {
                            card.child(format!("{} image attachment(s)", objective.attachments))
                        }),
                );
            }
        }
        root = root.child(list);
        if let Some(wait) = self
            .state
            .active_conversation()
            .and_then(|conversation| conversation.connection_wait())
        {
            root = root.child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(muted)
                    .child(format!(
                        "Waiting for connection · retry in {}s",
                        wait.delay_secs
                    )),
            );
        }
        if let Some(telemetry) = self
            .state
            .active_conversation()
            .and_then(|conversation| conversation.telemetry())
        {
            root = root.child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(muted)
                    .child(format!(
                        "{} in / {} out · {:.1} tok/s · {:.1}% cache",
                        telemetry.input_tokens, telemetry.output_tokens, telemetry.tps,
                        telemetry.cache_hit_rate * 100.,
                    ))
                    .child(format!(
                        "Turn {} · {:.1}s · first token {:.0}ms · cache read {} / write {} · system {} / tools {}",
                        self.state.active_conversation().and_then(|conversation| conversation.turn()).unwrap_or(0),
                        telemetry.duration_ms / 1000.,
                        telemetry.ttft_ms,
                        telemetry.cache_read_tokens,
                        telemetry.cache_creation_tokens,
                        telemetry.system_tokens,
                        telemetry.tool_tokens,
                    )),
            );
        }
        root.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .border_t_1()
                .border_color(border)
                .child(Input::new(&self.composer))
                .child(toolbar),
        )
        .into_any_element()
    }
}
