mod cortex;
mod diff;
mod diff_rows;
mod hooks;
mod project_git;
mod settings;

pub use cortex::CortexPanel;
pub use diff::{DiffPanel, DiffTarget};
pub use hooks::HooksPanel;
pub use settings::SettingsPanel;

use cvh_core::CvhService;
use gpui::{Div, Styled, div};
use std::{future::Future, path::PathBuf, sync::Arc};
use tokio::{runtime::Handle, sync::Mutex, task::JoinHandle};

/// Each panel belongs to one project. Drop its entity and construct a new one
/// after switching projects; never reuse a panel with another project's forms.
#[derive(Clone)]
pub struct PanelContext {
    service: Arc<CvhService>,
    runtime: Handle,
    root: PathBuf,
    project_gate: Arc<Mutex<()>>,
}

impl PanelContext {
    pub fn new(
        service: Arc<CvhService>,
        runtime: Handle,
        root: PathBuf,
        project_gate: Arc<Mutex<()>>,
    ) -> Self {
        Self {
            service,
            runtime,
            root,
            project_gate,
        }
    }

    fn run<T, F, Fut>(&self, command: F) -> JoinHandle<Result<T, String>>
    where
        T: Send + 'static,
        F: FnOnce(Arc<CvhService>, PathBuf) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, String>> + Send + 'static,
    {
        let service = self.service.clone();
        let root = self.root.clone();
        let gate = self.project_gate.clone();
        self.runtime.spawn(async move {
            let _guard = gate.lock().await;
            if service.project_root() != root {
                return Err("The project changed. Reopen the panel in the current project.".into());
            }
            command(service, root).await
        })
    }
}

async fn result<T>(job: JoinHandle<Result<T, String>>) -> Result<T, String> {
    job.await
        .map_err(|err| format!("Operation interrupted: {err}"))?
}

fn toolbar() -> Div {
    div().flex().flex_wrap().items_center().gap_2()
}
