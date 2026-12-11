#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod backend;
mod board;
mod drawer;
mod i18n;
mod panels;
mod runtime;
mod shell;
mod theme;
mod workspace;

use std::{borrow::Cow, cell::RefCell, rc::Rc, sync::Arc};

use cvh_core::{AppEvent, CvhService};
use gpui::{
    App, AppContext, Application, AssetSource, Bounds, SharedString, TitlebarOptions, WindowBounds,
    WindowOptions, px, size,
};
use gpui_component::Root;
use runtime::AppRuntime;
use shell::{APP_TITLE, FOLDER_ICON, ShellView};

struct ShellAssets;

impl AssetSource for ShellAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(match path {
            FOLDER_ICON => Some(Cow::Borrowed(include_bytes!("../assets/icons/folder.svg"))),
            _ => None,
        })
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(FOLDER_ICON
            .starts_with(path)
            .then(|| FOLDER_ICON.into())
            .into_iter()
            .collect())
    }
}

fn main() -> anyhow::Result<()> {
    let runtime = AppRuntime::new()?;
    let handle = runtime.handle();
    let core = Arc::new(CvhService::default());
    core.prepare_desktop_notifications();
    let mut events = core.events().subscribe();
    let dispatcher = core.clone();
    let autorun = handle.spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    if let AppEvent::AgentAutorun(request) = event.event {
                        let project = request
                            .project_path
                            .or_else(|| event.root.to_str().map(str::to_owned));
                        if let Err(error) = dispatcher
                            .run_agent(request.task_id, request.prompt, None, project)
                            .await
                        {
                            eprintln!("CVH autorun failed: {error}");
                        }
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    eprintln!("CVH autorun listener lagged by {skipped} events");
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let app_core = core.clone();
    let launch_error = Rc::new(RefCell::new(None));
    let error_slot = launch_error.clone();
    Application::new()
        .with_assets(ShellAssets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            if let Err(error) = theme::load_fonts(cx) {
                eprintln!("Could not register the CVH fonts: {error:#}");
            }
            shell::bind_keys(cx);
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(1100.), px(720.)), cx);
            let result = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(660.), px(400.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some(APP_TITLE.into()),
                        ..Default::default()
                    }),
                    app_id: Some("CanbanVoimaxHarness".to_owned()),
                    ..Default::default()
                },
                |window, cx| {
                    let shell = cx.new(|cx| ShellView::new(handle, app_core, window, cx));
                    cx.new(|cx| Root::new(shell, window, cx))
                },
            );
            match result {
                Ok(_) => cx.activate(true),
                Err(error) => {
                    *error_slot.borrow_mut() = Some(error.context("Could not open the CVH window"));
                    cx.quit();
                }
            }
        });
    runtime.shutdown(async {
        autorun.abort();
        let _ = autorun.await;
        core.shutdown().await;
        Ok(())
    });
    if let Some(error) = launch_error.borrow_mut().take() {
        return Err(error);
    }
    Ok(())
}
