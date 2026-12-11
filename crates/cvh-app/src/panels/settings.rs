use super::{PanelContext, result, toolbar};
use cvh_core::data::{LlmSettings, Provider, ProviderModel, ProviderProtocol};
use gpui::{
    App, Context, Div, Entity, EventEmitter, Render, Subscription, Window, div, prelude::*, px,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
};

const PROTOCOLS: [ProviderProtocol; 5] = [
    ProviderProtocol::Openai,
    ProviderProtocol::Anthropic,
    ProviderProtocol::Gemini,
    ProviderProtocol::Ollama,
    ProviderProtocol::Custom,
];

pub struct SettingsPanel {
    core: PanelContext,
    settings: Option<LlmSettings>,
    provider: usize,
    name: Entity<InputState>,
    url: Entity<InputState>,
    key: Entity<InputState>,
    model_id: Entity<InputState>,
    model_label: Entity<InputState>,
    temperature: Entity<InputState>,
    model: Entity<InputState>,
    compactor: Entity<InputState>,
    discovered: Vec<String>,
    busy: bool,
    fetching: bool,
    error: Option<String>,
    status: Option<String>,
    _model_filter: Subscription,
}

/// Fired only after the core successfully persisted the provider catalog.
pub struct SettingsSaved;

impl EventEmitter<SettingsSaved> for SettingsPanel {}

impl SettingsPanel {
    pub fn new(core: PanelContext, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model_id = field("Model ID or catalog filter", false, window, cx);
        let model_filter = cx.observe(&model_id, |_, _, cx| cx.notify());
        let mut panel = Self {
            core,
            settings: None,
            provider: 0,
            name: field("Provider name", false, window, cx),
            url: field("https://provider.example/v1", false, window, cx),
            key: field("API key", true, window, cx),
            model_id,
            model_label: field("Display name (optional)", false, window, cx),
            temperature: field("Blank for provider default", false, window, cx),
            model: field("Default model ID", false, window, cx),
            compactor: field("inherit", false, window, cx),
            discovered: Vec::new(),
            busy: false,
            fetching: false,
            error: None,
            status: None,
            _model_filter: model_filter,
        };
        panel.reload(window, cx);
        panel
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        self.status = None;
        let job = self
            .core
            .run(|service, _| async move { service.get_llm_settings().await });
        cx.spawn_in(window, async move |view, cx| {
            let loaded = result(job).await;
            let _ = view.update_in(cx, |this, window, cx| {
                this.busy = false;
                match loaded {
                    Ok(mut settings) => {
                        settings.ensure_providers();
                        set(
                            &this.temperature,
                            settings
                                .temperature
                                .map(|v| v.to_string())
                                .unwrap_or_default(),
                            window,
                            cx,
                        );
                        set(&this.model, settings.model.clone(), window, cx);
                        set(
                            &this.compactor,
                            settings.compactor_model.clone(),
                            window,
                            cx,
                        );
                        this.settings = Some(settings);
                        this.select(0, window, cx);
                    }
                    Err(err) => this.error = Some(err),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn selected_mut(&mut self) -> Option<&mut Provider> {
        self.settings.as_mut()?.providers.get_mut(self.provider)
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(provider) = self.settings.as_ref().and_then(|s| s.providers.get(index)) else {
            return;
        };
        self.provider = index;
        set(&self.name, provider.name.clone(), window, cx);
        set(&self.url, provider.base_url.clone(), window, cx);
        set(&self.key, provider.api_key.clone(), window, cx);
        set(&self.model_id, String::new(), window, cx);
        set(&self.model_label, String::new(), window, cx);
        self.discovered.clear();
    }

    fn capture_provider(&mut self, cx: &App) {
        let (name, url, key) = (
            value(&self.name, cx),
            value(&self.url, cx),
            value(&self.key, cx),
        );
        if let Some(provider) = self.selected_mut() {
            provider.name = name.trim().to_owned();
            provider.base_url = url.trim().to_owned();
            provider.api_key = key;
        }
    }

    fn new_provider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capture_provider(cx);
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        let mut n = 1;
        let id = loop {
            let candidate = format!("provider-{n}");
            if !settings.providers.iter().any(|p| p.id == candidate) {
                break candidate;
            }
            n += 1;
        };
        let mut provider = Provider::new(id, format!("Provider {n}"));
        provider.is_custom = true;
        let index = settings.providers.len();
        settings.providers.push(provider);
        self.select(index, window, cx);
        self.status = Some("Provider added to draft. Save settings to keep it.".into());
        cx.notify();
    }

    fn remove_provider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.as_mut() else {
            return;
        };
        if settings.providers.len() <= 1 {
            return;
        }
        settings.providers.remove(self.provider);
        let index = self.provider.min(settings.providers.len() - 1);
        self.select(index, window, cx);
        self.status = Some("Provider removed from draft. Save settings to apply.".into());
        cx.notify();
    }

    fn add_model(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let id = id.trim().to_owned();
        let name = value(&self.model_label, cx);
        let label = name.trim();
        let Some(provider) = self.selected_mut() else {
            return;
        };
        if id.is_empty() {
            self.error = Some("Enter a model ID.".into());
        } else if provider.models.iter().any(|model| model.id == id) {
            self.error = Some("That model ID is already on this provider.".into());
        } else {
            provider.models.push(ProviderModel {
                id,
                display_name: (!label.is_empty()).then(|| label.to_owned()),
            });
            set(&self.model_id, String::new(), window, cx);
            set(&self.model_label, String::new(), window, cx);
            self.error = None;
            self.status = Some("Model added to draft.".into());
        }
        cx.notify();
    }

    fn fetch(&mut self, cx: &mut Context<Self>) {
        let url = value(&self.url, cx);
        if !url.trim().starts_with("https://") && !url.trim().starts_with("http://") {
            self.error = Some("Use an HTTP or HTTPS base URL for model discovery.".into());
            cx.notify();
            return;
        }
        let key = value(&self.key, cx);
        self.fetching = true;
        self.error = None;
        self.status = None;
        self.discovered.clear();
        let job = self.core.run(move |service, _| async move {
            service
                .fetch_available_models(url, (!key.trim().is_empty()).then_some(key))
                .await
        });
        cx.spawn(async move |view, cx| {
            let fetched = result(job).await;
            let _ = view.update(cx, |this, cx| {
                this.fetching = false;
                match fetched {
                    Ok(models) => {
                        this.status = Some(format!("Found {} models. Pick models to add to this provider.", models.len()));
                        this.discovered = models;
                    }
                    // Discovery errors can include a credential-bearing URL.
                    Err(_) => this.error = Some("Model discovery failed. Check the base URL, credential and provider's model-list endpoint.".into()),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capture_provider(cx);
        let Some(mut settings) = self.settings.clone() else {
            return;
        };
        self.error = None;
        self.status = None;
        for provider in &settings.providers {
            if provider.validate().is_err() {
                self.error = Some(format!(
                    "Provider {} needs a name, valid base URL (or blank), and nonempty model IDs.",
                    provider.id
                ));
                cx.notify();
                return;
            }
        }
        match parse_temperature(&value(&self.temperature, cx)) {
            Ok(temperature) => settings.temperature = temperature,
            Err(err) => {
                self.error = Some(err.into());
                cx.notify();
                return;
            }
        }
        settings.model = value(&self.model, cx).trim().into();
        let compactor = value(&self.compactor, cx);
        settings.compactor_model = if compactor.trim().is_empty() {
            "inherit"
        } else {
            compactor.trim()
        }
        .into();
        settings.ensure_providers();
        self.busy = true;
        let job = self.core.run(move |service, _| async move {
            service.save_llm_settings(settings.clone()).await?;
            Ok(settings)
        });
        cx.spawn_in(window, async move |view, cx| {
            let saved = result(job).await;
            let _ = view.update_in(cx, |this, window, cx| {
                this.busy = false;
                match saved {
                    Ok(settings) => {
                        let index = this.provider;
                        set(&this.model, settings.model.clone(), window, cx);
                        set(
                            &this.compactor,
                            settings.compactor_model.clone(),
                            window,
                            cx,
                        );
                        this.settings = Some(settings);
                        this.select(index, window, cx);
                        this.status = Some("Settings saved.".into());
                        cx.emit(SettingsSaved);
                    }
                    Err(err) => this.error = Some(err),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn parse_temperature(text: &str) -> Result<Option<f32>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<f32>() {
        Ok(n) if (0.0..=2.0).contains(&n) => Ok(Some(n)),
        _ => Err("Temperature must be a number between 0 and 2, or blank."),
    }
}

fn field(
    placeholder: &'static str,
    masked: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .masked(masked)
    })
}

fn set(input: &Entity<InputState>, text: String, window: &mut Window, cx: &mut App) {
    input.update(cx, |field, cx| field.set_value(text, window, cx));
}

fn value(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().to_string()
}

fn labeled(label: &'static str, input: &Entity<InputState>, disabled: bool, cx: &App) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(Input::new(input).disabled(disabled))
}

impl Render for SettingsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locked = self.busy || self.fetching;
        let mut header = toolbar().child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child("LLM settings"),
        );
        let mut body = div().flex().flex_1().min_h_0().min_w_0();
        if let Some(settings) = &self.settings {
            header = header.child(
                Button::new("llm-save")
                    .label("Save settings")
                    .primary()
                    .small()
                    .disabled(locked)
                    .loading(self.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            );
            let mut list = div()
                .id("provider-list")
                .w(px(200.))
                .flex_none()
                .overflow_y_scroll()
                .border_r_1()
                .border_color(cx.theme().border)
                .p_2()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    Button::new("provider-new")
                        .small()
                        .label("New provider")
                        .disabled(locked)
                        .on_click(cx.listener(|this, _, window, cx| this.new_provider(window, cx))),
                );
            for (i, provider) in settings.providers.iter().enumerate() {
                list = list.child(
                    Button::new(("provider", i))
                        .small()
                        .label(provider.name.clone())
                        .when(i == self.provider, |b| b.primary())
                        .disabled(locked)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.capture_provider(cx);
                            this.error = None;
                            this.select(i, window, cx);
                            cx.notify();
                        })),
                );
            }
            let mut form = div()
                .id("provider-form")
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .p_3()
                .flex()
                .flex_col()
                .gap_3();
            if let Some(provider) = settings.providers.get(self.provider) {
                let mut protocols = toolbar().child("Protocol");
                for protocol in PROTOCOLS {
                    protocols = protocols.child(
                        Button::new(protocol.as_str())
                            .small()
                            .label(protocol.as_str())
                            .when(provider.protocol == protocol, |b| b.primary())
                            .disabled(locked)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(provider) = this.selected_mut() {
                                    provider.protocol = protocol;
                                }
                                cx.notify();
                            })),
                    );
                }
                form = form
                    .child(
                        toolbar()
                            .child(format!("Provider ID: {}", provider.id))
                            .child(
                                Button::new("provider-remove")
                                    .small()
                                    .label("Remove provider")
                                    .outline()
                                    .disabled(locked || settings.providers.len() < 2)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.remove_provider(window, cx)
                                    })),
                            ),
                    )
                    .child(labeled("Name", &self.name, locked, cx))
                    .child(labeled("Base URL", &self.url, locked, cx))
                    .child(labeled("API key", &self.key, locked, cx))
                    .child(protocols)
                    .child(
                        toolbar().child("Provider models").child(
                            Button::new("provider-fetch")
                                .small()
                                .label("Fetch models")
                                .disabled(self.busy)
                                .loading(self.fetching)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.fetching {
                                        this.fetch(cx);
                                    }
                                })),
                        ),
                    );

                for (i, model) in provider.models.iter().enumerate() {
                    let id = model.id.clone();
                    let label = model
                        .display_name
                        .as_ref()
                        .map(|display| format!("{display} ({})", model.id))
                        .unwrap_or_else(|| model.id.clone());
                    form = form.child(
                        toolbar()
                            .child(div().flex_1().child(label))
                            .child(
                                Button::new(("model-default", i))
                                    .small()
                                    .label("Use as default")
                                    .disabled(locked)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        set(&this.model, id.clone(), window, cx)
                                    })),
                            )
                            .child(
                                Button::new(("model-remove", i))
                                    .small()
                                    .label("Remove")
                                    .disabled(locked)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(provider) = this.selected_mut() {
                                            provider.models.remove(i);
                                        }
                                        cx.notify();
                                    })),
                            ),
                    );
                }
                form = form
                    .child(labeled(
                        "Model ID / discovery filter",
                        &self.model_id,
                        locked,
                        cx,
                    ))
                    .child(labeled(
                        "Display name (optional)",
                        &self.model_label,
                        locked,
                        cx,
                    ))
                    .child(
                        Button::new("model-add")
                            .small()
                            .label("Add model by ID")
                            .disabled(locked)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_model(value(&this.model_id, cx), window, cx)
                            })),
                    );
                if !self.discovered.is_empty() {
                    let needle = value(&self.model_id, cx).to_lowercase();
                    let mut matched = self.discovered.iter().enumerate().filter(|(_, id)| {
                        id.to_lowercase().contains(&needle)
                            && !provider.models.iter().any(|m| m.id == **id)
                    });
                    for (i, id) in matched.by_ref().take(30) {
                        let id = id.clone();
                        form = form.child(
                            Button::new(("model-discovered", i))
                                .small()
                                .label(format!("Add {id}"))
                                .disabled(locked)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.add_model(id.clone(), window, cx)
                                })),
                        );
                    }
                    if matched.next().is_some() {
                        form = form.child("More results available — narrow the filter above.");
                    }
                }
            }
            form = form
                .child(
                    div()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .pt_3()
                        .child("General LLM settings"),
                )
                .child(labeled("Default model ID", &self.model, locked, cx))
                .child(labeled("Compactor model", &self.compactor, locked, cx))
                .child(labeled("Temperature", &self.temperature, locked, cx));
            body = body.child(list).child(form);
        } else if self.busy {
            body = body.child(div().p_3().child("Loading settings…"));
        } else {
            body = body.child(
                div().p_3().child(
                    Button::new("llm-retry")
                        .label("Retry")
                        .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx))),
                ),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(header.p_2().border_b_1().border_color(cx.theme().border))
            .when_some(self.error.clone(), |el, error| {
                el.child(div().p_2().text_color(cx.theme().danger).child(error))
            })
            .when_some(self.status.clone(), |el, status| {
                el.child(
                    div()
                        .p_2()
                        .text_color(cx.theme().muted_foreground)
                        .child(status),
                )
            })
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::parse_temperature;

    #[test]
    fn rejects_nonfinite_or_out_of_range_temperature() {
        assert_eq!(parse_temperature(" "), Ok(None));
        assert_eq!(parse_temperature("0.2"), Ok(Some(0.2)));
        for invalid in ["-1", "NaN", "inf", "2.1", "invalid"] {
            assert!(parse_temperature(invalid).is_err());
        }
    }
}
