use super::toolbar;
use cvh_core::AppEvent;
use gpui::{Context, Render, Window, div, prelude::*, px};
use gpui_component::{ActiveTheme, Sizable, button::Button};
use std::collections::VecDeque;

const MAX_RUNS: usize = 100;
const MAX_OUTPUT_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Running,
    Succeeded,
    Failed,
}

struct HookRun {
    task: String,
    stage: String,
    moment: String,
    name: String,
    status: Status,
    stdout: String,
    stderr: String,
    error: Option<String>,
}

/// Live view model. The shell can keep the entity alive while the tab is hidden,
/// forward core events, and discard it when changing projects.
#[derive(Default)]
pub struct HooksPanel {
    task_filter: Option<String>,
    runs: VecDeque<HookRun>,
    selected: usize,
}

impl HooksPanel {
    pub fn new(task_filter: Option<String>) -> Self {
        Self {
            task_filter,
            ..Self::default()
        }
    }

    pub fn on_event(&mut self, event: &AppEvent, cx: &mut Context<Self>) {
        let (task, stage, moment, name) = match event {
            AppEvent::HookStart(e) => (
                &e.task_id,
                Some(e.stage_id.as_str()),
                &e.hook_type,
                Some(e.hook_name.as_str()),
            ),
            AppEvent::HookOutput(e) => (
                &e.task_id,
                e.stage_id.as_deref(),
                &e.hook_type,
                Some(e.hook_name.as_str()),
            ),
            AppEvent::HookFinish(e) => (
                &e.task_id,
                Some(e.stage_id.as_str()),
                &e.hook_type,
                e.hook_name.as_deref(),
            ),
            _ => return,
        };
        if self
            .task_filter
            .as_ref()
            .is_some_and(|wanted| wanted != task)
        {
            return;
        }
        let ongoing = if matches!(event, AppEvent::HookStart(_)) {
            None
        } else {
            self.runs.iter().position(|r| {
                r.task == *task
                    && stage.is_none_or(|stage| r.stage.is_empty() || r.stage == stage)
                    && r.moment == *moment
                    && r.status == Status::Running
                    && name.is_none_or(|n| n == r.name)
            })
        };
        let index = match ongoing {
            Some(index) => index,
            None => {
                self.runs.push_front(HookRun {
                    task: task.clone(),
                    stage: stage.unwrap_or_default().into(),
                    moment: moment.clone(),
                    name: name.unwrap_or("").into(),
                    status: Status::Running,
                    stdout: String::new(),
                    stderr: String::new(),
                    error: None,
                });
                self.runs.truncate(MAX_RUNS);
                self.selected = 0;
                0
            }
        };
        let run = &mut self.runs[index];
        if run.stage.is_empty() {
            run.stage = stage.unwrap_or_default().into();
        }
        match event {
            AppEvent::HookOutput(e) => {
                run.stdout = tail(&e.stdout);
                run.stderr = tail(&e.stderr);
            }
            AppEvent::HookFinish(e) => {
                run.status = if e.success {
                    Status::Succeeded
                } else {
                    Status::Failed
                };
                run.error = e.error.clone().or_else(|| {
                    e.exit_code
                        .filter(|code| *code != 0)
                        .map(|n| format!("Exit code: {n}"))
                });
                run.stdout = tail(&e.stdout);
                run.stderr = tail(&e.stderr);
            }
            _ => {}
        }
        cx.notify();
    }
}

fn tail(text: &str) -> String {
    if text.len() <= MAX_OUTPUT_BYTES {
        return text.to_owned();
    }
    let offset = text.ceil_char_boundary(text.len() - MAX_OUTPUT_BYTES);
    format!("[Earlier output omitted]\n{}", &text[offset..])
}

impl Render for HooksPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.task_filter.as_ref().map_or_else(
            || "Hook activity".into(),
            |task| format!("Hook activity · {task}"),
        );
        let mut runs = div()
            .id("hook-runs")
            .w(px(235.))
            .flex_none()
            .min_h_0()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(cx.theme().border);
        for (i, run) in self.runs.iter().enumerate() {
            let status = match run.status {
                Status::Running => "Running",
                Status::Succeeded => "Succeeded",
                Status::Failed => "Failed",
            };
            runs = runs.child(
                div()
                    .id(("hook-run", i))
                    .p_2()
                    .cursor_pointer()
                    .when(i == self.selected, |el| el.bg(cx.theme().accent))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = i;
                        cx.notify();
                    }))
                    .child(div().truncate().child(format!("{} · {status}", run.moment)))
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .child(format!("{} / {}", run.task, run.stage)),
                    ),
            );
        }
        let mut logs = div()
            .id("hook-output")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .p_3();
        if let Some(run) = self.runs.get(self.selected) {
            logs = logs
                .child(run.name.clone())
                .when_some(run.error.clone(), |el, err| {
                    el.child(div().text_color(cx.theme().danger).child(err))
                })
                .child(log_block("stdout", &run.stdout, cx))
                .child(log_block("stderr", &run.stderr, cx));
        } else {
            logs = logs.child("Waiting for hook activity in this project.");
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                toolbar()
                    .p_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(title)
                    .child(
                        Button::new("hook-clear")
                            .small()
                            .label("Clear finished")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.runs.retain(|run| run.status == Status::Running);
                                this.selected = 0;
                                cx.notify();
                            })),
                    ),
            )
            .child(div().flex().flex_1().min_h_0().child(runs).child(logs))
    }
}

fn log_block(title: &'static str, text: &str, cx: &gpui::App) -> gpui::Div {
    div().my_2().p_2().bg(cx.theme().muted).child(title).child(
        div()
            .text_xs()
            .font_family("JetBrains Mono")
            .child(if text.is_empty() {
                "—".to_owned()
            } else {
                text.to_owned()
            }),
    )
}
