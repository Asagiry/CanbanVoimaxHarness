use super::{PanelContext, result, toolbar};
use cvh_core::data::{AgentPersonaInfo, CortexDiskFile, CvhGitStatus};
use gpui::{Context, Entity, Render, Window, div, prelude::*, px};
use gpui_component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
};

#[derive(Clone)]
struct File {
    label: String,
    path: String,
    optional_setting: bool,
}

struct Inventory {
    personas: Vec<AgentPersonaInfo>,
    rules: Vec<CortexDiskFile>,
    git: Result<CvhGitStatus, String>,
}

impl Inventory {
    async fn load(service: &cvh_core::CvhService) -> Result<Self, String> {
        let (personas, rules, git) = tokio::join!(
            service.list_agent_personas(),
            service.list_global_rules(),
            service.cvh_git_status()
        );
        Ok(Self {
            personas: personas?,
            rules: rules?,
            git,
        })
    }
}

enum Mutation {
    Create(String),
    Rename(String, String),
    Delete(String),
    SetColor(String, String),
    SetIcon(String, String),
    SaveFile(String, String),
    SaveGit,
}

pub struct CortexPanel {
    core: PanelContext,
    inventory: Option<Inventory>,
    editor: Entity<InputState>,
    role: Entity<InputState>,
    appearance: Entity<InputState>,
    selected: Option<File>,
    original: String,
    ready: bool,
    busy: bool,
    error: Option<String>,
    status: Option<&'static str>,
    confirm_delete: Option<String>,
}

impl CortexPanel {
    pub fn new(core: PanelContext, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut panel = Self {
            core,
            inventory: None,
            editor: cx.new(|cx| InputState::new(window, cx).multi_line(true).rows(18)),
            role: cx.new(|cx| InputState::new(window, cx).placeholder("New persona role")),
            appearance: cx
                .new(|cx| InputState::new(window, cx).placeholder("Color #rrggbb or icon name")),
            selected: None,
            original: String::new(),
            ready: false,
            busy: false,
            error: None,
            status: None,
            confirm_delete: None,
        };
        panel.refresh(cx);
        panel
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        self.confirm_delete = None;
        let job = self
            .core
            .run(|service, _| async move { Inventory::load(&service).await });
        cx.spawn(async move |view, cx| {
            let data = result(job).await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match data {
                    Ok(inventory) => this.inventory = Some(inventory),
                    Err(err) => this.error = Some(err),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open(&mut self, file: File, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_draft(cx) {
            self.error =
                Some("Save or discard the current draft before opening another file.".into());
            cx.notify();
            return;
        }
        self.error = None;
        self.status = None;
        self.busy = true;
        self.ready = false;
        self.confirm_delete = None;
        let path = file.path.clone();
        let optional = file.optional_setting;
        self.selected = Some(file);
        let job = self.core.run(move |service, root| async move {
            if optional
                && !tokio::fs::try_exists(root.join(&path))
                    .await
                    .map_err(|err| err.to_string())?
            {
                return Ok("{\n}\n".to_owned());
            }
            service.read_cortex_file(path).await
        });
        cx.spawn_in(window, async move |view, cx| {
            let contents = result(job).await;
            let _ = view.update_in(cx, |this, window, cx| {
                this.busy = false;
                match contents {
                    Ok(contents) => {
                        this.editor.update(cx, |input, cx| {
                            input.set_value(contents.clone(), window, cx)
                        });
                        this.original = contents;
                        this.ready = true;
                    }
                    Err(err) => {
                        this.error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn has_draft(&self, cx: &Context<Self>) -> bool {
        self.ready && self.editor.read(cx).value().as_str() != self.original
    }

    fn mutate(&mut self, action: Mutation, cx: &mut Context<Self>) {
        if !matches!(action, Mutation::SaveFile(..)) && self.has_draft(cx) {
            self.error = Some("Save or discard the current file before continuing.".into());
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = None;
        self.status = None;
        self.confirm_delete = None;
        let clear_file = match &action {
            Mutation::Rename(role, _)
            | Mutation::Delete(role)
            | Mutation::SetColor(role, _)
            | Mutation::SetIcon(role, _) => self
                .selected
                .as_ref()
                .is_some_and(|file| file.path.starts_with(&format!(".cvh/agents/{role}/"))),
            _ => false,
        };
        let job = self.core.run(move |service, _| async move {
            let (status, contents) = match action {
                Mutation::Create(role) => {
                    service.create_agent_persona(role, None, None, None).await?;
                    ("Persona created.", None)
                }
                Mutation::Rename(role, next) => {
                    service.rename_agent_persona(role, next).await?;
                    ("Persona renamed.", None)
                }
                Mutation::Delete(role) => {
                    service.delete_agent_persona(role).await?;
                    ("Persona deleted.", None)
                }
                Mutation::SetColor(role, color) => {
                    if color.len() != 7
                        || !color.starts_with('#')
                        || !color[1..].bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        return Err("Enter a color as #rrggbb.".into());
                    }
                    service.set_agent_persona_color(role, color).await?;
                    ("Persona color saved.", None)
                }
                Mutation::SetIcon(role, icon) => {
                    if icon.is_empty() || !icon.bytes().all(|b| b.is_ascii_alphanumeric()) {
                        return Err("Enter an icon name such as Cpu or ShieldCheck.".into());
                    }
                    service.set_agent_persona_icon(role, icon).await?;
                    ("Persona icon saved.", None)
                }
                Mutation::SaveFile(path, contents) => {
                    service.save_cortex_file(path, contents.clone()).await?;
                    ("File saved.", Some(contents))
                }
                Mutation::SaveGit => {
                    service.cvh_git_save(None).await?;
                    ("Cortex changes committed and pushed.", None)
                }
            };
            Ok((status, contents, Inventory::load(&service).await))
        });
        cx.spawn(async move |view, cx| {
            let operation = result(job).await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match operation {
                    Ok((status, contents, data)) => {
                        if clear_file {
                            this.selected = None;
                            this.ready = false;
                        }
                        if let Some(contents) = contents {
                            this.original = contents;
                        }
                        this.status = Some(status);
                        match data {
                            Ok(data) => this.inventory = Some(data),
                            Err(err) => this.error = Some(err),
                        }
                    }
                    Err(err) => this.error = Some(err),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn file_button<E: ParentElement>(
        &self,
        folder: E,
        index: usize,
        file: File,
        cx: &Context<Self>,
    ) -> E {
        let active = self
            .selected
            .as_ref()
            .is_some_and(|selected| selected.path == file.path);
        folder.child(
            Button::new(index)
                .small()
                .label(file.label.clone())
                .disabled(self.busy)
                .when(active, |b| b.primary())
                .on_click(
                    cx.listener(move |this, _, window, cx| this.open(file.clone(), window, cx)),
                ),
        )
    }
}

impl Render for CortexPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut sidebar = div()
            .id("cortex-files")
            .flex()
            .flex_col()
            .gap_2()
            .w(px(275.))
            .flex_none()
            .min_h_0()
            .overflow_y_scroll()
            .p_2()
            .border_r_1()
            .border_color(cx.theme().border);
        let mut file_index = 0;
        if let Some(inventory) = &self.inventory {
            sidebar = sidebar
                .child(Input::new(&self.role).disabled(self.busy))
                .child(
                    Button::new("cortex-create")
                        .small()
                        .label("Create persona")
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let role = this.role.read(cx).value().trim().to_owned();
                            this.mutate(Mutation::Create(role), cx);
                        })),
                )
                .child(Input::new(&self.appearance).disabled(self.busy));
            for (index, persona) in inventory.personas.iter().enumerate() {
                let folder = format!(".cvh/agents/{}", persona.role);
                let mut group = div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .bg(cx.theme().muted)
                    .child(format!(
                        "{}  {}",
                        persona.icon.as_deref().unwrap_or(""),
                        persona.role
                    ));
                let files = [
                    File {
                        label: "Persona prompt".into(),
                        path: format!("{folder}/{}", persona.persona_file),
                        optional_setting: false,
                    },
                    File {
                        label: "Setting".into(),
                        path: format!("{folder}/setting"),
                        optional_setting: true,
                    },
                ]
                .into_iter()
                .chain(persona.rules.iter().map(|rule| File {
                    label: format!("Rule: {rule}"),
                    path: format!("{folder}/rules/{rule}"),
                    optional_setting: false,
                }))
                .chain(persona.hooks.iter().map(|hook| File {
                    label: format!("Hook: {hook}"),
                    path: format!("{folder}/hooks/{hook}"),
                    optional_setting: false,
                }));
                for file in files {
                    group = self.file_button(group, file_index, file, cx);
                    file_index += 1;
                }
                let role_for_icon = persona.role.clone();
                let role_for_color = persona.role.clone();
                group = group.child(
                    toolbar()
                        .child(
                            Button::new(("cortex-color", index))
                                .small()
                                .label("Set color")
                                .disabled(self.busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let color = this.appearance.read(cx).value().trim().to_owned();
                                    this.mutate(
                                        Mutation::SetColor(role_for_color.clone(), color),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new(("cortex-icon", index))
                                .small()
                                .label("Set icon")
                                .disabled(self.busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let icon = this.appearance.read(cx).value().trim().to_owned();
                                    this.mutate(Mutation::SetIcon(role_for_icon.clone(), icon), cx);
                                })),
                        ),
                );
                if !persona.is_builtin {
                    let old_role = persona.role.clone();
                    let remove = persona.role.clone();
                    let confirm = self.confirm_delete.as_ref() == Some(&remove);
                    group = group.child(
                        toolbar()
                            .child(
                                Button::new(("cortex-rename", index))
                                    .small()
                                    .label("Rename")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let role = this.role.read(cx).value().trim().to_owned();
                                        this.mutate(Mutation::Rename(old_role.clone(), role), cx);
                                    })),
                            )
                            .child(
                                Button::new(("cortex-delete", index))
                                    .small()
                                    .label(if confirm { "Confirm delete" } else { "Delete" })
                                    .disabled(self.busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.confirm_delete.as_ref() == Some(&remove) {
                                            this.mutate(Mutation::Delete(remove.clone()), cx);
                                        } else {
                                            this.confirm_delete = Some(remove.clone());
                                            cx.notify();
                                        }
                                    })),
                            ),
                    );
                }
                sidebar = sidebar.child(group);
            }
            sidebar = sidebar.child("Global rules");
            for rule in inventory
                .rules
                .iter()
                .filter(|rule| rule.file_type == "rule")
            {
                let label = rule
                    .folder
                    .as_ref()
                    .map(|folder| format!("{folder}/{}", rule.name))
                    .unwrap_or_else(|| rule.name.clone());
                sidebar = self.file_button(
                    sidebar,
                    file_index,
                    File {
                        label,
                        path: rule.path.clone(),
                        optional_setting: false,
                    },
                    cx,
                );
                file_index += 1;
            }
        }
        let mut header = toolbar()
            .p_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child("Cortex")
            .child(
                Button::new("cortex-refresh")
                    .small()
                    .label("Refresh")
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            );
        if let Some(git) = self.inventory.as_ref().map(|inventory| &inventory.git) {
            match git {
                Ok(status) => {
                    header =
                        header
                            .child(format!(
                                "{} · {} changes · {}",
                                status.branch,
                                status.changed_paths.len(),
                                if status.ahead { "ahead" } else { "not ahead" }
                            ))
                            .child(
                                Button::new("cortex-git")
                                    .small()
                                    .label("Commit and push Cortex to origin/main")
                                    .disabled(self.busy || !status.has_changes)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.mutate(Mutation::SaveGit, cx)
                                    })),
                            );
                }
                Err(err) => header = header.child(div().text_xs().child(err.clone())),
            }
        }
        let mut editor = div()
            .id("cortex-editor")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2()
            .p_3();
        if let Some(file) = &self.selected {
            editor = editor.child(file.path.clone());
            if self.ready {
                editor = editor
                    .child(Input::new(&self.editor).disabled(self.busy))
                    .child(
                        toolbar()
                            .child(
                                Button::new("cortex-save")
                                    .small()
                                    .primary()
                                    .label("Save file")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(file) = &this.selected {
                                            this.mutate(
                                                Mutation::SaveFile(
                                                    file.path.clone(),
                                                    this.editor.read(cx).value().to_string(),
                                                ),
                                                cx,
                                            );
                                        }
                                    })),
                            )
                            .child(
                                Button::new("cortex-discard")
                                    .small()
                                    .label("Discard draft")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.editor.update(cx, |input, cx| {
                                            input.set_value(this.original.clone(), window, cx)
                                        });
                                        this.error = None;
                                        cx.notify();
                                    })),
                            ),
                    );
            }
        } else {
            editor = editor.child("Select a persona file or global rule.");
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(header)
            .when(self.busy, |el| el.child(div().p_2().child("Working…")))
            .when_some(self.error.clone(), |el, msg| {
                el.child(div().p_2().text_color(cx.theme().danger).child(msg))
            })
            .when_some(self.status, |el, msg| el.child(div().p_2().child(msg)))
            .child(div().flex().flex_1().min_h_0().child(sidebar).child(editor))
    }
}
