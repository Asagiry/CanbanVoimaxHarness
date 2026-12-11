use std::{future::Future, path::PathBuf, pin::Pin, sync::Arc};

use cvh_core::CvhService;
use gpui::{
    App, ClickEvent, Context, Div, Entity, FontWeight, KeyBinding, PathPromptOptions, Render,
    SharedString, Subscription, Window, actions, div, prelude::*, svg,
};
use gpui_component::{
    Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
};
use tokio::runtime::Handle;

use crate::{
    backend::NativeBackend,
    i18n::{Locale, Text},
    theme::{Appearance, Palette, Zoom},
    workspace::WorkspaceView,
};

const KEY_CONTEXT: &str = "CvhShell";
pub(crate) const APP_TITLE: &str = "CanbanVoimaxHarness";
pub(crate) const FOLDER_ICON: &str = "icons/folder.svg";

actions!(cvh_shell, [OpenFolder, ZoomIn, ZoomOut, ZoomReset, Quit]);

pub(crate) fn bind_keys(cx: &mut App) {
    #[cfg(target_os = "macos")]
    let modifier = "cmd";
    #[cfg(not(target_os = "macos"))]
    let modifier = "ctrl";

    cx.bind_keys([
        KeyBinding::new(&format!("{modifier}-o"), OpenFolder, Some(KEY_CONTEXT)),
        KeyBinding::new(&format!("{modifier}-="), ZoomIn, Some(KEY_CONTEXT)),
        KeyBinding::new(&format!("{modifier}-+"), ZoomIn, Some(KEY_CONTEXT)),
        KeyBinding::new(&format!("{modifier}-shift-="), ZoomIn, Some(KEY_CONTEXT)),
        KeyBinding::new(&format!("{modifier}--"), ZoomOut, Some(KEY_CONTEXT)),
        KeyBinding::new(&format!("{modifier}-0"), ZoomReset, Some(KEY_CONTEXT)),
        KeyBinding::new(&format!("{modifier}-q"), Quit, Some(KEY_CONTEXT)),
    ]);
}

pub(crate) type ProjectFuture<T> = Pin<Box<dyn Future<Output = anyhow::Result<T>> + Send>>;

#[derive(Clone, Debug)]
pub(crate) struct ProjectEntry {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
}

#[derive(Clone, Debug)]
pub(crate) struct BoardSummary {
    pub(crate) name: String,
    pub(crate) task_count: usize,
}

#[derive(Debug)]
pub(crate) struct OpenProject {
    pub(crate) project: ProjectEntry,
    /// `None` represents the folder-only preview, not an empty database.
    pub(crate) boards: Option<Vec<BoardSummary>>,
}

/// Service adapter: it runs on Tokio; only returned data crosses into GPUI.
/// `open` handles existing and new folders (registry and `.cvh` initialization).
pub(crate) trait ProjectBackend: Send + Sync + 'static {
    fn list(&self) -> ProjectFuture<Vec<ProjectEntry>>;
    fn open(&self, path: PathBuf) -> ProjectFuture<OpenProject>;
}

pub(crate) struct ShellView {
    focus: gpui::FocusHandle,
    runtime: Handle,
    backend: Arc<NativeBackend>,
    appearance: Appearance,
    locale: Locale,
    zoom: Zoom,
    projects: Vec<ProjectEntry>,
    selected: Option<OpenProject>,
    workspace: Option<Entity<WorkspaceView>>,
    workspace_subscription: Option<Subscription>,
    workspace_busy: bool,
    loading_projects: bool,
    opening: bool,
    picker_active: bool,
    error: Option<(Text, String)>,
}

impl ShellView {
    pub(crate) fn new(
        runtime: Handle,
        core: Arc<CvhService>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let appearance = Appearance::from_window(window.appearance());
        let zoom = Zoom::default();
        appearance.apply(zoom, cx);
        let focus = cx.focus_handle();
        focus.focus(window);
        let mut shell = Self {
            focus,
            runtime,
            backend: Arc::new(NativeBackend(core, Arc::new(tokio::sync::Mutex::new(())))),
            appearance,
            locale: Locale::default(),
            zoom,
            projects: Vec::new(),
            selected: None,
            workspace: None,
            workspace_subscription: None,
            workspace_busy: false,
            loading_projects: true,
            opening: false,
            picker_active: false,
            error: None,
        };
        shell.load_projects(cx);
        shell
    }

    fn load_projects(&mut self, cx: &Context<Self>) {
        let backend = self.backend.clone();
        let task = self.runtime.spawn(async move {
            let active = backend.0.get_active_project().await.ok().and_then(|entry| {
                entry
                    .has_project
                    .unwrap_or(false)
                    .then(|| PathBuf::from(entry.path))
            });
            (backend.list().await, active)
        });
        cx.spawn(async move |this, cx| {
            let (result, active) = match task.await {
                Ok(result) => result,
                Err(error) => (Err(error.into()), None),
            };
            let _ = this.update(cx, |shell, cx| {
                shell.loading_projects = false;
                match result {
                    Ok(projects) => shell.projects = projects,
                    Err(error) => shell.error = Some((Text::RegistryError, format!("{error:#}"))),
                }
                if let Some(path) = active {
                    shell.open_project(path, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn busy(&self) -> bool {
        self.loading_projects || self.picker_active || self.opening || self.workspace_busy
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.locale.text(Text::ChooseFolder).into()),
        });
        self.picker_active = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = picker.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update(cx, |shell, cx| {
                shell.picker_active = false;
                match result {
                    Ok(Some(paths)) => {
                        if let Some(path) = paths.into_iter().next() {
                            shell.open_project(path, cx);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => shell.error = Some((Text::PickerError, format!("{error:#}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_project(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.opening = true;
        self.error = None;
        cx.notify();

        let backend = self.backend.clone();
        let task = self.runtime.spawn(async move { backend.open(path).await });
        cx.spawn(async move |this, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update(cx, |shell, cx| {
                shell.opening = false;
                match result {
                    Ok(project) => {
                        shell
                            .projects
                            .retain(|entry| entry.path != project.project.path);
                        shell.projects.insert(0, project.project.clone());
                        shell.workspace = None;
                        shell.workspace_subscription = None;
                        shell.selected = Some(project);
                    }
                    Err(error) => shell.error = Some((Text::ProjectError, format!("{error:#}"))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_zoom(&mut self, value: Zoom, cx: &mut Context<Self>) {
        if self.zoom != value {
            self.zoom = value;
            self.appearance.apply(self.zoom, cx);
            cx.notify();
        }
    }

    fn folder_button(&self, id: &'static str, cx: &Context<Self>) -> Button {
        Button::new(id)
            .label(self.locale.text(Text::OpenFolder))
            .disabled(self.busy())
            .on_click(cx.listener(|shell, _: &ClickEvent, _, cx| shell.pick_folder(cx)))
    }

    fn top_bar(&self, palette: Palette, cx: &Context<Self>) -> Div {
        let locale = self.locale;
        let theme_label = locale.text(match self.appearance {
            Appearance::Light => Text::SwitchToDark,
            Appearance::Dark => Text::SwitchToLight,
        });

        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .px_4()
            .py_2()
            .bg(palette.surface)
            .border_b_1()
            .border_color(palette.border)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(APP_TITLE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(self.folder_button("open-folder", cx).small())
                    .child(
                        Button::new("theme")
                            .small()
                            .ghost()
                            .label(theme_label)
                            .on_click(cx.listener(|shell, _, _, cx| {
                                shell.appearance = shell.appearance.toggle();
                                shell.appearance.apply(shell.zoom, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("language")
                            .small()
                            .ghost()
                            .label(match locale {
                                Locale::En => "EN",
                                Locale::Ru => "RU",
                            })
                            .on_click(cx.listener(|shell, _, _, cx| {
                                shell.locale = shell.locale.toggle();
                                gpui_component::set_locale(shell.locale.code());
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("zoom-out")
                            .small()
                            .ghost()
                            .label("−")
                            .tooltip(locale.text(Text::ZoomOut))
                            .on_click(cx.listener(|shell, _, _, cx| {
                                shell.set_zoom(shell.zoom.step(-1), cx)
                            })),
                    )
                    .child(
                        Button::new("zoom-reset")
                            .small()
                            .ghost()
                            .label(format!("{}%", self.zoom.percent()))
                            .tooltip(locale.text(Text::ZoomReset))
                            .on_click(
                                cx.listener(|shell, _, _, cx| shell.set_zoom(Zoom::default(), cx)),
                            ),
                    )
                    .child(
                        Button::new("zoom-in")
                            .small()
                            .ghost()
                            .label("+")
                            .tooltip(locale.text(Text::ZoomIn))
                            .on_click(cx.listener(|shell, _, _, cx| {
                                shell.set_zoom(shell.zoom.step(1), cx)
                            })),
                    ),
            )
    }

    fn switcher(&self, palette: Palette, cx: &Context<Self>) -> impl IntoElement {
        let locale = self.locale;
        div()
            .id("project-switcher")
            .flex_none()
            .w_48()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .overflow_y_scroll()
            .bg(palette.surface)
            .border_r_1()
            .border_color(palette.border)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(locale.text(Text::Projects)),
            )
            .when(self.projects.is_empty(), |el| {
                let status = if self.loading_projects {
                    Text::LoadingProjects
                } else {
                    Text::NoProjects
                };
                el.child(
                    div()
                        .text_sm()
                        .text_color(palette.muted)
                        .child(locale.text(status)),
                )
            })
            .children(self.projects.iter().enumerate().map(|(index, entry)| {
                let path = entry.path.clone();
                let selected = self
                    .selected
                    .as_ref()
                    .is_some_and(|open| open.project.path == path);
                let label = entry.name.clone();
                Button::new(("project", index))
                    .w_full()
                    .small()
                    .ghost()
                    .selected(selected)
                    .disabled(self.busy())
                    .label(label)
                    .tooltip(path.display().to_string())
                    .on_click(
                        cx.listener(move |shell, _, _, cx| shell.open_project(path.clone(), cx)),
                    )
            }))
    }

    fn content(&self, palette: Palette, cx: &Context<Self>) -> impl IntoElement {
        let locale = self.locale;
        div()
            .id("shell-content")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .when_some(self.error.as_ref(), |el, (text, detail)| {
                el.child(
                    div()
                        .border_1()
                        .border_color(palette.border)
                        .rounded_md()
                        .p_3()
                        .text_sm()
                        .text_color(palette.danger)
                        .child(format!("{}: {detail}", locale.text(*text))),
                )
            })
            .when(self.opening, |el| {
                el.child(
                    div()
                        .text_sm()
                        .text_color(palette.muted)
                        .child(locale.text(Text::OpeningProject)),
                )
            })
            .child(match &self.selected {
                None => div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(svg().path(FOLDER_ICON).size_8().text_color(palette.muted))
                    .child(
                        div()
                            .text_xl()
                            .text_center()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(locale.text(Text::Welcome)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_center()
                            .text_color(palette.muted)
                            .child(locale.text(Text::WelcomeHint)),
                    )
                    .child(self.folder_button("splash-open-folder", cx)),
                Some(open) => {
                    let heading = div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xl()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(open.project.name.clone()),
                        )
                        .child(
                            div()
                                .font_family("JetBrains Mono")
                                .text_xs()
                                .text_color(palette.muted)
                                .child(open.project.path.display().to_string()),
                        );
                    let hint = |text| {
                        div()
                            .text_sm()
                            .text_color(palette.muted)
                            .child(locale.text(text))
                    };
                    match open.boards.as_deref() {
                        None => heading.child(hint(Text::FolderOnly)),
                        Some([]) => heading.child(hint(Text::NoBoards)),
                        Some(boards) => heading
                            .child(
                                div()
                                    .mt_4()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(locale.text(Text::Boards)),
                            )
                            .children(boards.iter().map(|board| {
                                div()
                                    .flex()
                                    .justify_between()
                                    .gap_2()
                                    .p_3()
                                    .rounded_md()
                                    .bg(palette.card)
                                    .border_1()
                                    .border_color(palette.border)
                                    .child(SharedString::from(board.name.clone()))
                                    .child(div().text_sm().text_color(palette.muted).child(
                                        format!(
                                            "{}: {}",
                                            locale.text(Text::Tasks),
                                            board.task_count
                                        ),
                                    ))
                            })),
                    }
                }
            })
    }
}

impl Render for ShellView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.selected.is_some() && self.workspace.is_none() && !self.opening {
            let project = self.backend.0.project_root();
            let workspace = cx.new(|cx| {
                WorkspaceView::new(
                    self.backend.0.clone(),
                    self.runtime.clone(),
                    project,
                    self.backend.1.clone(),
                    window,
                    cx,
                )
            });
            self.workspace_subscription = Some(cx.subscribe(&workspace, |shell, entity, _, cx| {
                shell.workspace_busy = entity.read(cx).command_pending();
                cx.notify();
            }));
            self.workspace = Some(workspace);
        }
        window.set_rem_size(gpui::px(16. * self.zoom.factor()));
        let palette = self.appearance.palette();
        div()
            .id("cvh-shell")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|shell, _: &OpenFolder, _, cx| shell.pick_folder(cx)))
            .on_action(
                cx.listener(|shell, _: &ZoomIn, _, cx| shell.set_zoom(shell.zoom.step(1), cx)),
            )
            .on_action(
                cx.listener(|shell, _: &ZoomOut, _, cx| shell.set_zoom(shell.zoom.step(-1), cx)),
            )
            .on_action(
                cx.listener(|shell, _: &ZoomReset, _, cx| shell.set_zoom(Zoom::default(), cx)),
            )
            .on_action(|_: &Quit, _, cx| cx.quit())
            .bg(palette.background)
            .text_color(palette.text)
            .text_sm()
            .size_full()
            .flex()
            .flex_col()
            .child(self.top_bar(palette, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.switcher(palette, cx))
                    .child(match self.workspace.as_ref().filter(|_| !self.opening) {
                        Some(workspace) => div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .child(workspace.clone())
                            .into_any_element(),
                        None => self.content(palette, cx).into_any_element(),
                    }),
            )
    }
}
