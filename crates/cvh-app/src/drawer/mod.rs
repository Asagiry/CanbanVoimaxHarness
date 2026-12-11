//! Native console presentation. This module reads history but never executes
//! agents, calls tools, or writes to SQLite. The shell owns event subscription
//! and dispatches actions through the existing core service.
//!
//! Mount `DrawerView`, subscribe to `DrawerIntent`, and complete history using
//! the original `HistoryRequest` after `read(&CvhService)` on Tokio. Pass batches
//! of `ProjectEvent`s to `DrawerView::update_state` / `DrawerState::apply_project_event`.
//! On broadcast lag, request the active history again. On a project switch, call
//! `reset_project` before applying the new project's events.
mod activity;
mod conversation;
mod events;
mod view;

pub use activity::{Activity, ActivityKind, ToolStatus};
pub use conversation::{Conversation, Telemetry};
pub use events::DrawerEvent;
pub use view::{DrawerIntent, DrawerView};

use cvh_core::{CvhService, data::ActivityItem};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// A canonical session key. Tool-call aliases are resolved only under their
/// owning task so an alias from another task cannot change navigation.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum SessionKey {
    Task(String),
    Subagent {
        task_id: String,
        subagent_id: String,
    },
}

impl SessionKey {
    pub fn task_id(&self) -> &str {
        match self {
            Self::Task(task_id) | Self::Subagent { task_id, .. } => task_id,
        }
    }

    /// The ID to pass to a session action (Stop/Continue), not a SQLite key.
    pub fn agent_id(&self) -> &str {
        match self {
            Self::Task(task_id) => task_id,
            Self::Subagent { subagent_id, .. } => subagent_id,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Draft {
    pub text: String,
    pub images: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct HistoryRequest {
    project: PathBuf,
    generation: u64,
    serial: u64,
    session: SessionKey,
}

impl HistoryRequest {
    pub fn session(&self) -> &SessionKey {
        &self.session
    }

    /// Run on the shell's Tokio runtime while `core` points to this
    /// request's project. Complete against the view's original request token.
    pub async fn read(&self, core: &CvhService) -> Result<Vec<ActivityItem>, String> {
        if core.project_root() != self.project {
            return Err("Project changed before loading conversation".into());
        }
        let result = self.read_scoped(core).await;
        if core.project_root() != self.project {
            return Err("Project changed while loading conversation".into());
        }
        result
    }

    async fn read_scoped(&self, core: &CvhService) -> Result<Vec<ActivityItem>, String> {
        match &self.session {
            SessionKey::Task(task) => core.load_task_activity(task.clone()).await,
            SessionKey::Subagent {
                task_id,
                subagent_id,
            } => {
                let prefix = format!("{task_id}:sub:");
                let id = subagent_id.strip_prefix(&prefix).unwrap_or(subagent_id);
                // Do not use the legacy unscoped search fallback. The same
                // tool call suffix can occur in another task's dialog.
                let direct = format!("{prefix}{id}");
                let rows = core.load_task_activity(direct).await?;
                if !rows.is_empty() {
                    return Ok(rows);
                }
                let suffix = format!(".sub-{id}");
                let keys = core.list_subagent_dialog_keys(task_id.clone()).await?;
                if let Some(dialog) = keys
                    .iter()
                    .rev()
                    .find(|dialog| dialog.key.starts_with(&prefix) && dialog.key.ends_with(&suffix))
                {
                    return core.load_task_activity(dialog.key.clone()).await;
                }
                // Board-backed subtasks persist under their own task ID.
                if core.list_tasks().await?.iter().any(|task| {
                    task.id == id
                        && task
                            .parent_id
                            .as_deref()
                            .is_some_and(|parent| parent.eq_ignore_ascii_case(task_id))
                }) {
                    core.load_task_activity(id.to_owned()).await
                } else {
                    Ok(Vec::new())
                }
            }
        }
    }
}

#[derive(Debug)]
struct HistoryLoad {
    serial: u64,
    in_flight: bool,
}

#[derive(Debug)]
pub struct DrawerState {
    project: PathBuf,
    generation: u64,
    next_load: u64,
    active: Option<SessionKey>,
    sessions: HashMap<SessionKey, Conversation>,
    aliases: HashMap<SessionKey, String>,
    drafts: HashMap<SessionKey, Draft>,
    loads: HashMap<SessionKey, HistoryLoad>,
    history_errors: HashMap<SessionKey, String>,
}

impl DrawerState {
    pub fn new(project: PathBuf) -> Self {
        Self {
            project,
            generation: 0,
            next_load: 0,
            active: None,
            sessions: HashMap::new(),
            aliases: HashMap::new(),
            drafts: HashMap::new(),
            loads: HashMap::new(),
            history_errors: HashMap::new(),
        }
    }

    pub fn project(&self) -> &Path {
        &self.project
    }

    #[cfg(test)]
    pub fn reset_project(&mut self, project: PathBuf) {
        let generation = self.generation + 1;
        *self = Self::new(project);
        self.generation = generation;
    }

    pub fn open_task(&mut self, task: impl Into<String>) -> HistoryRequest {
        let session = SessionKey::Task(task.into());
        self.active = Some(session.clone());
        // Opening a task always exits subagent drill-down.
        self.request_history(session)
    }

    pub fn open_subagent(&mut self, id: impl Into<String>) -> Option<HistoryRequest> {
        let task_id = self.active.as_ref()?.task_id().to_owned();
        let subagent_id = id.into();
        if subagent_id.is_empty()
            || (subagent_id.contains(":sub:")
                && !subagent_id.starts_with(&format!("{task_id}:sub:")))
        {
            return None;
        }
        self.active = Some(self.canonical(SessionKey::Subagent {
            task_id,
            subagent_id,
        }));
        self.request_active()
    }

    pub fn back(&mut self) {
        self.active = match self.active.take() {
            Some(SessionKey::Subagent { task_id, .. }) => Some(SessionKey::Task(task_id)),
            _ => None,
        };
    }

    pub fn close(&mut self) {
        self.active = None;
    }

    pub fn active_session(&self) -> Option<&SessionKey> {
        self.active.as_ref()
    }

    pub fn active_conversation(&self) -> Option<&Conversation> {
        self.conversation(self.active_session()?)
    }

    pub fn conversation(&self, session: &SessionKey) -> Option<&Conversation> {
        self.sessions
            .get(session)
            .or_else(|| self.sessions.get(&self.canonical(session.clone())))
    }

    pub fn active_is_running(&self) -> bool {
        self.active_conversation()
            .is_some_and(Conversation::is_running)
    }

    pub fn active_draft(&self) -> Option<&Draft> {
        self.drafts.get(self.active_session()?)
    }

    pub fn set_active_draft(&mut self, draft: Draft) {
        if let Some(session) = &self.active {
            self.drafts.insert(session.clone(), draft);
        }
    }

    /// Clear the sent draft only after core accepts it, without erasing text
    /// the user entered while the command was in flight.
    pub fn acknowledge_send(&mut self, session: SessionKey, sent: &Draft) {
        let session = self.canonical(session);
        if self.drafts.get(&session) == Some(sent) {
            self.drafts.remove(&session);
        }
    }

    pub fn toggle_active_collapsed(&mut self, activity_id: &str) {
        if let Some(conversation) = self
            .active
            .as_ref()
            .and_then(|key| self.sessions.get_mut(key))
        {
            conversation.toggle_collapsed(activity_id);
        }
    }

    pub fn request_active(&mut self) -> Option<HistoryRequest> {
        let session = self.active.clone()?;
        Some(self.request_history(session))
    }

    pub fn request_history(&mut self, session: SessionKey) -> HistoryRequest {
        let session = self.canonical(session);
        self.next_load += 1;
        self.loads.insert(
            session.clone(),
            HistoryLoad {
                serial: self.next_load,
                in_flight: true,
            },
        );
        self.history_errors.remove(&session);
        HistoryRequest {
            project: self.project.clone(),
            generation: self.generation,
            serial: self.next_load,
            session,
        }
    }

    pub fn complete_history(
        &mut self,
        request: HistoryRequest,
        result: Result<Vec<ActivityItem>, String>,
    ) -> bool {
        let session = self.canonical(request.session);
        if request.generation != self.generation || request.project != self.project {
            return false;
        }
        let Some(load) = self.loads.get_mut(&session) else {
            return false;
        };
        if !load.in_flight || load.serial != request.serial {
            return false;
        }
        load.in_flight = false;
        match result {
            Ok(rows) => {
                let conversation = self.sessions.entry(session.clone()).or_default();
                conversation.hydrate(rows, matches!(&session, SessionKey::Subagent { .. }));
                let mappings: Vec<_> = conversation
                    .rows()
                    .filter_map(|row| {
                        let tool = row.tool.as_ref()?;
                        Some((tool.call_id.clone(), tool.subagent_id()?.to_owned()))
                    })
                    .collect();
                for (tool, id) in mappings {
                    self.register_subagent(session.task_id(), tool, id);
                }
            }
            Err(error) => {
                self.history_errors.insert(session, error);
            }
        }
        true
    }

    pub fn active_history_error(&self) -> Option<&str> {
        self.history_errors
            .get(self.active_session()?)
            .map(String::as_str)
    }

    pub fn active_history_pending(&self) -> bool {
        self.active_session()
            .and_then(|key| self.loads.get(key))
            .is_some_and(|load| load.in_flight)
    }

    pub fn apply_agent_event(&mut self, project: &Path, session: SessionKey, event: DrawerEvent) {
        if project != self.project {
            return;
        }
        let session = self.canonical(session);
        let mapping = self
            .sessions
            .entry(session.clone())
            .or_default()
            .event(event);
        if let Some((tool, id)) = mapping {
            self.register_subagent(session.task_id(), tool, id);
        }
    }

    /// For non-delta events that carry a canonical dialog row (questions,
    /// user turns, directives, subagent snapshots, etc.).
    pub fn apply_activity(&mut self, project: &Path, session: SessionKey, row: ActivityItem) {
        if project != self.project {
            return;
        }
        let session = self.canonical(session);
        let subagent = matches!(&session, SessionKey::Subagent { .. });
        let mapping = self
            .sessions
            .entry(session.clone())
            .or_default()
            .activity(row, subagent);
        if let Some((tool, id)) = mapping {
            self.register_subagent(session.task_id(), tool, id);
        }
    }

    pub fn set_session_running(&mut self, project: &Path, session: SessionKey, running: bool) {
        if project == self.project {
            let session = self.canonical(session);
            self.sessions
                .entry(session)
                .or_default()
                .set_running(running);
        }
    }

    /// Promote navigation/drafts/history from a temporary tool ID when core
    /// later reports the real subagent ID. The parent session remains intact.
    pub fn register_subagent(
        &mut self,
        task_id: &str,
        tool_id: impl Into<String>,
        subagent_id: impl Into<String>,
    ) {
        let alias = SessionKey::Subagent {
            task_id: task_id.into(),
            subagent_id: tool_id.into(),
        };
        let canonical = self.canonical(SessionKey::Subagent {
            task_id: task_id.into(),
            subagent_id: subagent_id.into(),
        });
        if alias == canonical {
            return;
        }
        self.aliases
            .insert(alias.clone(), canonical.agent_id().to_owned());
        if self.active.as_ref() == Some(&alias) {
            self.active = Some(canonical.clone());
        }
        if let Some(conversation) = self.sessions.remove(&alias) {
            use std::collections::hash_map::Entry;
            match self.sessions.entry(canonical.clone()) {
                Entry::Occupied(mut target) => target.get_mut().absorb_alias(conversation),
                Entry::Vacant(target) => {
                    target.insert(conversation);
                }
            }
        }
        if let Some(draft) = self.drafts.remove(&alias) {
            self.drafts.entry(canonical.clone()).or_insert(draft);
        }
        let error = self.history_errors.remove(&alias);
        if let Some(load) = self.loads.remove(&alias) {
            if self
                .loads
                .get(&canonical)
                .is_none_or(|current| load.serial > current.serial)
            {
                self.loads.insert(canonical.clone(), load);
                self.history_errors.remove(&canonical);
                if let Some(error) = error {
                    self.history_errors.insert(canonical, error);
                }
            }
        }
    }

    pub fn canonical(&self, mut session: SessionKey) -> SessionKey {
        if let SessionKey::Subagent {
            task_id,
            subagent_id,
        } = &mut session
        {
            if let Some(id) = subagent_id.strip_prefix(&format!("{task_id}:sub:")) {
                *subagent_id = id.to_owned();
            }
        }
        // A mapping is local to this project and the parent task. Follow
        // registration chains, but always terminate on malformed input.
        for _ in 0..self.aliases.len() {
            let Some(alias) = self.aliases.get(&session) else {
                break;
            };
            if let SessionKey::Subagent { subagent_id, .. } = &mut session {
                *subagent_id = alias.clone();
            }
        }
        session
    }
}

#[cfg(test)]
mod tests;
