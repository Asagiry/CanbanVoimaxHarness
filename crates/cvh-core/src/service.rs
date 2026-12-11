use crate::commands::{self, AppState};
use crate::data::*;
use crate::events::{AppEvent, EventBus};
use std::path::{Path, PathBuf};
use std::sync::{atomic::Ordering, Arc};

/// Backend context carried by async jobs. No window or runtime ownership.
#[derive(Clone)]
pub(crate) struct CoreContext {
    state: Arc<AppState>,
    events: Arc<EventBus>,
    project_root: Option<Arc<PathBuf>>,
}

impl std::fmt::Debug for CoreContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreContext").finish_non_exhaustive()
    }
}

impl CoreContext {
    pub(crate) fn state(&self) -> &AppState {
        &self.state
    }

    pub(crate) fn publish(&self, event: AppEvent) {
        let root = self
            .project_root
            .clone()
            .unwrap_or_else(|| Arc::new(self.state.get_root()));
        self.events.publish(root, event);
    }

    pub(crate) fn with_project(&self, root: &Path) -> Self {
        Self {
            project_root: Some(Arc::new(root.to_owned())),
            ..self.clone()
        }
    }
}

/// Direct Rust entry point for the CVH project and session backend.
///
/// Run asynchronous commands on a Tokio runtime. Use one instance per host and
/// share it with an `Arc` as needed. Call [`Self::shutdown`] before exiting.
pub struct CvhService {
    context: CoreContext,
}

impl Default for CvhService {
    fn default() -> Self {
        Self::new(PathBuf::new())
    }
}

impl CvhService {
    /// Initialize the backend for a project, falling back to project discovery
    /// when the root is empty or unsuitable.
    pub fn new(root: PathBuf) -> Self {
        Self {
            context: CoreContext {
                state: Arc::new(AppState::new(root)),
                events: Arc::new(EventBus::default()),
                project_root: None,
            },
        }
    }

    pub fn events(&self) -> &EventBus {
        &self.context.events
    }

    pub fn project_root(&self) -> PathBuf {
        self.context.state().get_root()
    }

    /// Set up the host's Start Menu shortcut for native Windows toasts.
    pub fn prepare_desktop_notifications(&self) {
        commands::notifications::ensure_windows_start_menu_shortcut();
    }

    /// Cancel running agents, then checkpoint all SQLite databases before exit.
    pub async fn shutdown(&self) {
        let state = self.context.state();
        let handles: Vec<_> = {
            let mut map = state
                .active_agents
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            map.drain().map(|(_, handle)| handle).collect()
        };
        for handle in &handles {
            handle.abort_flag.store(true, Ordering::SeqCst);
        }
        for handle in handles {
            let join = handle.join_handle.lock().await.take();
            if let Some(join) = join {
                join.abort();
                let _ = tokio::time::timeout(std::time::Duration::from_millis(300), join).await;
            }
        }
        {
            let sessions = crate::agent::SUBAGENT_SESSIONS.lock().await;
            for session in sessions.values() {
                session.abort_handle.store(true, Ordering::SeqCst);
            }
        }
        crate::db::checkpoint_all_dbs(true);
        let root = state.get_root();
        if !root.as_os_str().is_empty() {
            if let Err(e) = crate::db::checkpoint_db(&root, true) {
                eprintln!("CVH [exit]: WAL checkpoint failed for {:?}: {}", root, e);
            }
        }
    }
}

impl CvhService {
    pub async fn abort_agent(&self, task_id: String) -> Result<(), String> {
        commands::abort_agent(task_id, self.context.state(), self.context.clone()).await
    }

    pub async fn advance_task(&self, task_id: String, summary: String) -> Result<String, String> {
        commands::advance_task(task_id, summary, self.context.state(), self.context.clone()).await
    }

    pub async fn answer_agent_question(
        &self,
        task_id: String,
        question_id: String,
        answer: String,
    ) -> Result<(), String> {
        commands::answer_agent_question(task_id, question_id, answer).await
    }

    pub async fn choose_project_folder(&self) -> Result<Option<String>, String> {
        commands::choose_project_folder(self.context.state()).await
    }

    pub async fn clear_task_activity(&self, task_id: String) -> Result<(), String> {
        commands::clear_task_activity(task_id, self.context.state()).await
    }

    pub async fn clear_task_dialog(&self, task_id: String) -> Result<(), String> {
        commands::clear_task_dialog(task_id, self.context.state()).await
    }

    pub async fn compact_context(
        &self,
        task_id: String,
        tool_id: Option<String>,
    ) -> Result<crate::agent::compactor::CompactionReport, String> {
        commands::compact_context(task_id, tool_id, self.context.clone(), self.context.state())
            .await
    }

    pub async fn create_agent_persona(
        &self,
        role: String,
        persona: Option<String>,
        icon: Option<String>,
        color: Option<String>,
    ) -> Result<String, String> {
        commands::create_agent_persona(
            role,
            persona,
            icon,
            color,
            self.context.state(),
            self.context.clone(),
        )
        .await
    }

    pub async fn create_board(
        &self,
        name: String,
        template: Option<String>,
    ) -> Result<BoardDef, String> {
        commands::create_board(name, template, self.context.state(), self.context.clone()).await
    }

    pub async fn create_subtask(
        &self,
        parent_id: String,
        target_stage_id: Option<String>,
        title: Option<String>,
    ) -> Result<Task, String> {
        commands::create_subtask(
            parent_id,
            target_stage_id,
            title,
            self.context.clone(),
            self.context.state(),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_task(
        &self,
        title: String,
        description: String,
        stage_id: String,
        board_id: Option<String>,
        skip_worktree: Option<bool>,
        skip_backlog_hook: Option<bool>,
        model: Option<String>,
        task_id: Option<String>,
        attachments: Option<Vec<String>>,
        base_branch: Option<String>,
    ) -> Result<Task, String> {
        commands::create_task(
            title,
            description,
            stage_id,
            board_id,
            skip_worktree,
            skip_backlog_hook,
            model,
            task_id,
            attachments,
            base_branch,
            self.context.clone(),
            self.context.state(),
        )
        .await
    }

    pub async fn cvh_git_save(&self, message: Option<String>) -> Result<CvhGitStatus, String> {
        commands::cvh_git_save(message, self.context.state()).await
    }

    pub async fn cvh_git_status(&self) -> Result<CvhGitStatus, String> {
        commands::cvh_git_status(self.context.state()).await
    }

    pub async fn delete_agent_persona(&self, role: String) -> Result<(), String> {
        commands::delete_agent_persona(role, self.context.state(), self.context.clone()).await
    }

    pub async fn delete_board(&self, board_id: String) -> Result<(), String> {
        commands::delete_board(board_id, self.context.state(), self.context.clone()).await
    }

    pub async fn delete_cortex_file(&self, path: String) -> Result<(), String> {
        commands::delete_cortex_file(path, self.context.state(), self.context.clone()).await
    }

    pub async fn delete_custom_tool(&self, name: String) -> Result<(), String> {
        commands::delete_custom_tool(name, self.context.state()).await
    }

    pub async fn delete_dialog_item(
        &self,
        task_id: String,
        item_id: String,
        items: Option<Vec<ActivityItem>>,
    ) -> Result<Vec<String>, String> {
        commands::delete_dialog_item(
            task_id,
            item_id,
            items,
            self.context.clone(),
            self.context.state(),
        )
        .await
    }

    pub async fn delete_provider(&self, provider_id: String) -> Result<Vec<Provider>, String> {
        commands::delete_provider(provider_id, self.context.state()).await
    }

    pub async fn delete_task(&self, task_id: String) -> Result<(), String> {
        commands::delete_task(task_id, self.context.clone(), self.context.state()).await
    }

    pub async fn fetch_available_models(
        &self,
        base_url: String,
        api_key: Option<String>,
    ) -> Result<Vec<String>, String> {
        commands::fetch_available_models(base_url, api_key).await
    }

    pub async fn focus_main_window(&self) -> Result<(), String> {
        commands::focus_main_window(self.context.clone())
    }

    pub async fn get_active_board_id(&self) -> Result<String, String> {
        commands::get_active_board_id(self.context.state()).await
    }

    pub async fn get_active_project(&self) -> Result<ProjectEntry, String> {
        commands::get_active_project(self.context.state()).await
    }

    pub async fn get_active_sessions(
        &self,
    ) -> Result<Vec<crate::agent::session_registry::AgentSessionSummary>, String> {
        commands::get_active_sessions(self.context.state()).await
    }

    pub async fn get_llm_settings(&self) -> Result<LlmSettings, String> {
        commands::get_llm_settings(self.context.state()).await
    }

    pub async fn get_pipeline(&self) -> Result<PipelineConfig, String> {
        commands::get_pipeline(self.context.state()).await
    }

    pub async fn get_project_config_cmd(&self) -> Result<ProjectConfig, String> {
        commands::get_project_config_cmd(self.context.state()).await
    }

    pub async fn get_task_context_window(
        &self,
        task_id: Option<String>,
        persona: Option<String>,
    ) -> Result<u64, String> {
        commands::get_task_context_window(task_id, persona, self.context.clone()).await
    }

    pub async fn get_task_git_diff(&self, task_id: String) -> Result<TaskGitDiff, String> {
        commands::get_task_git_diff(task_id, self.context.state()).await
    }

    pub async fn get_task_image_diff(
        &self,
        task_id: String,
        path: String,
    ) -> Result<GitImageDiff, String> {
        commands::get_task_image_diff(task_id, path, self.context.state()).await
    }

    pub async fn get_task_telemetry_summary(
        &self,
        task_id: String,
    ) -> Result<crate::db::TelemetrySummary, String> {
        commands::get_task_telemetry_summary(task_id, self.context.clone()).await
    }

    pub async fn get_tool_policies(&self) -> Result<crate::config::ToolPolicyConfig, String> {
        commands::get_tool_policies(self.context.state()).await
    }

    pub async fn init_project_harness(&self, path: String) -> Result<(), String> {
        commands::init_project_harness(path).await
    }

    pub async fn list_agent_personas(&self) -> Result<Vec<AgentPersonaInfo>, String> {
        commands::list_agent_personas(self.context.state()).await
    }

    pub async fn list_boards(&self) -> Result<Vec<BoardDef>, String> {
        commands::list_boards(self.context.state()).await
    }

    pub async fn list_custom_tools(&self) -> Result<Vec<CustomToolConfig>, String> {
        commands::list_custom_tools(self.context.state()).await
    }

    pub async fn list_git_branches(&self) -> Result<Vec<String>, String> {
        commands::list_git_branches(self.context.state()).await
    }

    pub async fn list_global_rules(&self) -> Result<Vec<CortexDiskFile>, String> {
        commands::list_global_rules(self.context.state()).await
    }

    pub async fn list_projects(&self) -> Result<Vec<ProjectEntry>, String> {
        commands::list_projects(self.context.state()).await
    }

    pub async fn list_providers(&self) -> Result<Vec<Provider>, String> {
        commands::list_providers(self.context.state()).await
    }

    pub async fn list_subagent_dialog_keys(
        &self,
        parent_task_id: String,
    ) -> Result<Vec<SubagentDialogKeyInfo>, String> {
        commands::list_subagent_dialog_keys(parent_task_id, self.context.state()).await
    }

    pub async fn list_subagents(
        &self,
        parent_task_id: String,
    ) -> Result<Vec<SubagentSummary>, String> {
        commands::list_subagents(parent_task_id, self.context.state()).await
    }

    pub async fn list_tasks(&self) -> Result<Vec<Task>, String> {
        commands::list_tasks(self.context.state()).await
    }

    pub async fn load_subagent_dialog(
        &self,
        parent_task_id: String,
        subagent_id: String,
    ) -> Result<Vec<ActivityItem>, String> {
        commands::load_subagent_dialog(parent_task_id, subagent_id, self.context.state()).await
    }

    pub async fn load_task_activity(&self, task_id: String) -> Result<Vec<ActivityItem>, String> {
        commands::load_task_activity(task_id, self.context.state()).await
    }

    pub async fn load_task_dialog(&self, task_id: String) -> Result<Vec<ActivityItem>, String> {
        commands::load_task_dialog(task_id, self.context.state()).await
    }

    pub async fn log_event(
        &self,
        level: String,
        tag: String,
        message: String,
        details: Option<String>,
    ) -> Result<(), String> {
        commands::log_event(level, tag, message, details, self.context.state()).await
    }

    pub async fn log_ui_error(&self, message: String) -> Result<(), String> {
        commands::log_ui_error(message).await
    }

    pub async fn move_task_stage(
        &self,
        task_id: String,
        target_stage_id: String,
        verdict: Option<String>,
        handover_summary: Option<String>,
        board_id: Option<String>,
        skip_hooks: Option<bool>,
    ) -> Result<Task, String> {
        commands::move_task_stage(
            task_id,
            target_stage_id,
            verdict,
            handover_summary,
            board_id,
            skip_hooks,
            self.context.clone(),
            self.context.state(),
        )
        .await
    }

    pub async fn open_external_url(&self, url: String) -> Result<(), String> {
        commands::open_external_url(url)
    }

    pub async fn open_project(&self, path: String) -> Result<ProjectConfig, String> {
        commands::open_project(path, self.context.state(), self.context.clone()).await
    }

    pub async fn read_cortex_file(&self, path: String) -> Result<String, String> {
        commands::read_cortex_file(path, self.context.state()).await
    }

    pub async fn remove_project(&self, path: String) -> Result<(), String> {
        commands::remove_project(path, self.context.state()).await
    }

    pub async fn rename_agent_persona(
        &self,
        old_role: String,
        new_role: String,
    ) -> Result<(), String> {
        commands::rename_agent_persona(
            old_role,
            new_role,
            self.context.state(),
            self.context.clone(),
        )
        .await
    }

    pub async fn reorder_task(
        &self,
        task_id: String,
        target_stage_id: String,
        new_index: usize,
    ) -> Result<Task, String> {
        commands::reorder_task(
            task_id,
            target_stage_id,
            new_index,
            self.context.clone(),
            self.context.state(),
        )
        .await
    }

    pub async fn retry_subagent(
        &self,
        parent_task_id: String,
        subagent_id: String,
        message: Option<String>,
        model: Option<String>,
        provider_id: Option<String>,
    ) -> Result<(), String> {
        commands::retry_subagent(parent_task_id, subagent_id, message, model, provider_id).await
    }

    pub async fn run_agent(
        &self,
        task_id: String,
        prompt: Option<String>,
        images: Option<Vec<String>>,
        project_path: Option<String>,
    ) -> Result<String, String> {
        commands::run_agent(task_id, prompt, images, project_path, self.context.clone()).await
    }

    pub async fn save_board(&self, board: BoardDef) -> Result<(), String> {
        commands::save_board(board, self.context.state(), self.context.clone()).await
    }

    pub async fn save_cortex_file(&self, path: String, content: String) -> Result<(), String> {
        commands::save_cortex_file(path, content, self.context.state(), self.context.clone()).await
    }

    pub async fn save_custom_tool(
        &self,
        name: String,
        description: String,
        parameters: serde_json::Value,
        command: String,
    ) -> Result<String, String> {
        commands::save_custom_tool(name, description, parameters, command, self.context.state())
            .await
    }

    pub async fn save_llm_settings(&self, settings: LlmSettings) -> Result<(), String> {
        commands::save_llm_settings(settings, self.context.state()).await
    }

    pub async fn save_pipeline(&self, pipeline: PipelineConfig) -> Result<(), String> {
        commands::save_pipeline(pipeline, self.context.state(), self.context.clone()).await
    }

    pub async fn save_task_activity(
        &self,
        task_id: String,
        items: Vec<ActivityItem>,
    ) -> Result<(), String> {
        commands::save_task_activity(task_id, items, self.context.state()).await
    }

    pub async fn save_task_dialog(
        &self,
        task_id: String,
        items: Vec<ActivityItem>,
    ) -> Result<(), String> {
        commands::save_task_dialog(task_id, items, self.context.state()).await
    }

    pub async fn save_tasks(&self, tasks: Vec<Task>) -> Result<(), String> {
        commands::save_tasks(tasks, self.context.state()).await
    }

    pub async fn save_tool_policies(
        &self,
        policies: crate::config::ToolPolicyConfig,
    ) -> Result<(), String> {
        commands::save_tool_policies(policies, self.context.state()).await
    }

    pub async fn select_project_folder(
        &self,
        path: Option<String>,
    ) -> Result<Option<String>, String> {
        commands::select_project_folder(path, self.context.state()).await
    }

    pub async fn set_active_board(&self, board_id: String) -> Result<(), String> {
        commands::set_active_board(board_id, self.context.state(), self.context.clone()).await
    }

    pub async fn set_active_project(&self, path: String) -> Result<ProjectConfig, String> {
        commands::set_active_project(path, self.context.state(), self.context.clone()).await
    }

    pub async fn set_agent_persona_color(
        &self,
        role: String,
        color: String,
    ) -> Result<Vec<AgentPersonaInfo>, String> {
        commands::set_agent_persona_color(role, color, self.context.state(), self.context.clone())
            .await
    }

    pub async fn set_agent_persona_icon(
        &self,
        role: String,
        icon: String,
    ) -> Result<Vec<AgentPersonaInfo>, String> {
        commands::set_agent_persona_icon(role, icon, self.context.state(), self.context.clone())
            .await
    }

    pub async fn set_project_root(&self, path: String) -> Result<String, String> {
        commands::set_project_root(path, self.context.state(), self.context.clone()).await
    }

    pub async fn show_system_notification(
        &self,
        title: String,
        body: Option<String>,
        task_id: Option<String>,
        icon: Option<String>,
    ) -> Result<(), String> {
        commands::show_system_notification(title, body, task_id, icon).await
    }

    pub async fn steer_agent(
        &self,
        task_id: String,
        message: String,
        images: Option<Vec<String>>,
        message_id: Option<String>,
    ) -> Result<String, String> {
        commands::steer_agent(
            task_id,
            message,
            images,
            message_id,
            self.context.clone(),
            self.context.state(),
        )
        .await
    }

    pub async fn switch_project(
        &self,
        project_path: Option<String>,
        path: Option<String>,
    ) -> Result<ProjectConfig, String> {
        commands::switch_project(
            project_path,
            path,
            self.context.state(),
            self.context.clone(),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_task(
        &self,
        task_id: String,
        model: Option<String>,
        provider_id: Option<String>,
        reasoning_effort: Option<String>,
        title: Option<String>,
        description: Option<String>,
        status: Option<String>,
        verdict: Option<String>,
        collapsed: Option<bool>,
    ) -> Result<Task, String> {
        commands::update_task(
            task_id,
            model,
            provider_id,
            reasoning_effort,
            title,
            description,
            status,
            verdict,
            collapsed,
            self.context.clone(),
            self.context.state(),
        )
        .await
    }

    pub async fn upsert_provider_command(
        &self,
        provider: Provider,
    ) -> Result<Vec<Provider>, String> {
        commands::upsert_provider_command(provider, self.context.state()).await
    }
}
