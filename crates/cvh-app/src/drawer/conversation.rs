use super::DrawerEvent as AgentEvent;
use super::activity::{Activity, ActivityKind, RowKey, Tool, ToolStatus};
use cvh_core::data::ActivityItem;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct Telemetry {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_hit_rate: f32,
    pub duration_ms: f64,
    pub tps: f32,
    pub ttft_ms: f64,
    pub system_tokens: u64,
    pub tool_tokens: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionWait {
    pub stream_id: String,
    pub delay_secs: u64,
}

#[derive(Debug)]
struct Entry {
    activity: Activity,
    live: bool,
}

#[derive(Debug)]
struct Attempt {
    id: String,
    started_thinking: Option<Instant>,
    thought_bytes: usize,
    output_bytes: usize,
}

#[derive(Debug, Default)]
pub struct Conversation {
    entries: Vec<Entry>,
    indices: HashMap<RowKey, usize>,
    hidden: HashSet<String>,
    rolled_back: HashSet<String>,
    attempt: Option<Attempt>,
    retry: Option<ConnectionWait>,
    telemetry: Option<Telemetry>,
    running: bool,
    turn: Option<usize>,
    next_local_id: u64,
}

impl Conversation {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn row(&self, index: usize) -> Option<&Activity> {
        self.entries.get(index).map(|entry| &entry.activity)
    }

    pub fn rows(&self) -> impl DoubleEndedIterator<Item = &Activity> {
        self.entries.iter().map(|entry| &entry.activity)
    }

    pub fn connection_wait(&self) -> Option<&ConnectionWait> {
        self.retry.as_ref()
    }

    pub fn telemetry(&self) -> Option<&Telemetry> {
        self.telemetry.as_ref()
    }

    pub fn turn(&self) -> Option<usize> {
        self.turn
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    pub(super) fn set_running(&mut self, running: bool) {
        self.running = running;
        if !running {
            self.end_run();
        }
    }

    pub(super) fn toggle_collapsed(&mut self, id: &str) {
        if !self.hidden.remove(id) {
            self.hidden.insert(id.into());
        }
    }

    pub fn is_collapsed(&self, id: &str, kind: ActivityKind) -> bool {
        (kind == ActivityKind::Tool) ^ self.hidden.contains(id)
    }

    fn rebuild_index(&mut self) {
        self.indices.clear();
        self.indices.extend(
            self.entries
                .iter()
                .enumerate()
                .map(|(index, entry)| (entry.activity.key(), index)),
        );
    }

    fn put(&mut self, activity: Activity, live: bool) {
        let key = activity.key();
        if let Some(&index) = self.indices.get(&key) {
            let entry = &mut self.entries[index];
            entry.activity.merge(activity);
            entry.live |= live;
        } else {
            self.indices.insert(key, self.entries.len());
            self.entries.push(Entry { activity, live });
        }
    }

    /// Replace the persisted prefix with the ordered SQLite snapshot. Unmatched
    /// live rows form a suffix; stale persisted rows do not survive deletions.
    pub(super) fn hydrate(&mut self, rows: Vec<ActivityItem>, subagent: bool) {
        let mut snapshot = Self::default();
        for activity in rows.into_iter().filter_map(Activity::from_row) {
            if (!subagent || activity.kind != ActivityKind::Prompt)
                && !self.rolled_back.contains(&activity.id)
            {
                snapshot.put(activity, false);
            }
        }

        let canonical = snapshot
            .rows()
            .filter(|row| {
                row.kind == ActivityKind::Output
                    && !row.id.ends_with(":output")
                    && !row.content.trim().is_empty()
            })
            .map(|row| row.content.trim().to_owned())
            .collect::<HashSet<_>>();
        let active_stream = self
            .attempt
            .as_ref()
            .map(|attempt| format!("{}:output", attempt.id));
        snapshot.entries.retain(|entry| {
            let row = &entry.activity;
            row.kind != ActivityKind::Output
                || !row.id.ends_with(":output")
                || !canonical.contains(row.content.trim())
                || active_stream.as_deref() == Some(row.id.as_str())
        });
        snapshot.rebuild_index();

        // Replay only in-memory data. Tool stages and stream text length are
        // monotonic even if the SQLite read completed before a newer event.
        for entry in std::mem::take(&mut self.entries) {
            if !entry.live {
                continue;
            }
            let incoming = entry.activity;
            if incoming.kind == ActivityKind::Output
                && (incoming.is_final || incoming.id.ends_with(":output"))
                && active_stream.as_deref() != Some(incoming.id.as_str())
                && canonical.contains(incoming.content.trim())
            {
                continue;
            }
            if let Some(&index) = snapshot.indices.get(&incoming.key()) {
                let target = &mut snapshot.entries[index];
                let row = &target.activity;
                let stream = matches!(row.kind, ActivityKind::Thought | ActivityKind::Output)
                    && (row.id.ends_with(":thought") || row.id.ends_with(":output"));
                if stream && row.content.starts_with(&incoming.content) {
                    // A snapshot may be newer than already-queued chunks; do
                    // not re-append the overlapping persisted suffix.
                    target.activity.is_final |= incoming.is_final;
                } else if let (Some(base), Some(live)) = (&row.tool, &incoming.tool) {
                    let needs_live = (base.status.pending() && live.status != ToolStatus::Unknown)
                        || (base.status == ToolStatus::Unknown
                            && live.status != ToolStatus::Unknown)
                        || (base.result.is_none() && live.result.is_some())
                        || (base.arguments.is_none() && live.arguments.is_some())
                        || (base.batch.is_none() && live.batch.is_some());
                    let mut incoming = incoming;
                    if !base.status.pending() && base.result.is_some() {
                        // The bus may send a truncated preview, while SQLite
                        // stores the complete result and final status.
                        if let Some(tool) = &mut incoming.tool {
                            tool.status = base.status;
                            tool.result = None;
                            tool.duration_ms = None;
                        }
                    }
                    target.activity.merge(incoming);
                    target.live = needs_live;
                } else if !row.content.starts_with(&incoming.content) {
                    target.activity.merge(incoming);
                    target.live = true;
                }
            } else {
                snapshot.put(incoming, true);
            }
        }
        self.entries = snapshot.entries;
        self.indices = snapshot.indices;
    }

    pub(super) fn activity(
        &mut self,
        row: ActivityItem,
        subagent: bool,
    ) -> Option<(String, String)> {
        let row = Activity::from_row(row)?;
        if (subagent && row.kind == ActivityKind::Prompt) || self.rolled_back.contains(&row.id) {
            return None;
        }
        let mapping = row.tool.as_ref().and_then(|tool| {
            tool.subagent_id()
                .map(|id| (tool.call_id.clone(), id.to_owned()))
        });
        self.put(row, true);
        mapping
    }

    fn new_id(&mut self, prefix: &str) -> String {
        self.next_local_id += 1;
        format!("drawer:{prefix}:{}", self.next_local_id)
    }

    fn append_text(&mut self, kind: ActivityKind, text: String) {
        let suffix = if kind == ActivityKind::Thought {
            "thought"
        } else {
            "output"
        };
        if self.retry.is_some() {
            // A retry rolls back its attempt; do not resurrect it with chunks
            // delivered between StreamRetry and the next StreamStart.
            return;
        }
        if self.attempt.is_none() {
            self.attempt = Some(Attempt {
                id: self.new_id("stream"),
                started_thinking: None,
                thought_bytes: 0,
                output_bytes: 0,
            });
        }
        let Some(attempt) = &self.attempt else { return };
        let id = format!("{}:{suffix}", attempt.id);
        let existing = self.indices.get(&RowKey::Activity(id.clone())).copied();
        if text.is_empty()
            || (existing.is_none() && kind == ActivityKind::Thought && text.trim().is_empty())
        {
            return;
        }
        self.running = true;
        let mut delta = text.as_str();
        let mut thought_duration = None;
        if let Some(attempt) = self.attempt.as_mut() {
            let offset = if kind == ActivityKind::Thought {
                thought_duration = Some(
                    attempt
                        .started_thinking
                        .get_or_insert_with(Instant::now)
                        .elapsed()
                        .as_secs_f64()
                        * 1000.,
                );
                &mut attempt.thought_bytes
            } else {
                &mut attempt.output_bytes
            };
            if let Some(index) = existing {
                let overlap = self.entries[index]
                    .activity
                    .content
                    .len()
                    .saturating_sub(*offset)
                    .min(text.len());
                delta = text.get(overlap..).unwrap_or_default();
            }
            *offset += text.len();
        }
        if let Some(index) = existing {
            if delta.is_empty() {
                return;
            }
            let entry = &mut self.entries[index];
            entry.activity.content.push_str(delta);
            entry.activity.duration_ms = thought_duration.or(entry.activity.duration_ms);
            entry.live = true;
        } else {
            let mut entry = Activity::new(id, kind, text);
            entry.duration_ms = thought_duration;
            self.put(entry, true);
        }
    }

    fn end_run(&mut self) {
        self.attempt = None;
        self.retry = None;
        self.running = false;
        for entry in self.entries.iter_mut().filter(|entry| entry.live) {
            if let Some(tool) = &mut entry.activity.tool {
                if tool.status.pending() {
                    tool.status = ToolStatus::Stopped;
                }
            }
        }
    }

    fn final_response(&mut self, response: String) {
        if let Some(index) = self.terminal_output_index() {
            let activity = &mut self.entries[index].activity;
            // Only merge the final response into this attempt, not into
            // identical text from an earlier turn.
            if !response.trim().is_empty() {
                activity.content = response;
            }
            activity.is_final = true;
            self.entries[index].live = true;
        } else if !response.trim().is_empty() {
            let mut activity = Activity::new(self.new_id("final"), ActivityKind::Output, response);
            activity.is_final = true;
            self.put(activity, true);
        }
        self.end_run();
    }

    fn terminal_output_index(&self) -> Option<usize> {
        let attempt = self.attempt.as_ref()?;
        let index = *self
            .indices
            .get(&RowKey::Activity(format!("{}:output", attempt.id)))?;
        (!self.entries[index + 1..]
            .iter()
            .any(|entry| entry.activity.kind == ActivityKind::Tool))
        .then_some(index)
    }

    pub(super) fn stream_id(&self) -> Option<&str> {
        self.attempt.as_ref().map(|attempt| attempt.id.as_str())
    }

    pub(super) fn remove_activity(&mut self, id: &str) {
        self.entries.retain(|entry| entry.activity.id != id);
        self.rebuild_index();
        self.rolled_back.insert(id.to_owned());
    }

    pub(super) fn finish_persisted(&mut self, mut row: ActivityItem) {
        if !row
            .content
            .as_ref()
            .is_some_and(|text| !text.trim().is_empty())
        {
            self.final_response(String::new());
            return;
        }
        if let Some(index) = self.terminal_output_index() {
            let id = self.entries[index].activity.id.clone();
            self.remove_activity(&id);
        }
        row.item_type = "output".to_owned();
        if let Some(mut activity) = Activity::from_row(row) {
            activity.is_final = true;
            self.put(activity, true);
        }
        self.end_run();
    }

    pub(super) fn finish_subagent(&mut self, response: String) {
        if !response.trim().is_empty() {
            if let Some(last) = self.entries.last_mut().filter(|entry| {
                entry.live
                    && entry.activity.kind == ActivityKind::Output
                    && entry.activity.content.trim() == response.trim()
            }) {
                last.activity.is_final = true;
                self.end_run();
                return;
            }
        }
        self.final_response(response);
    }

    fn put_tool(&mut self, mut tool: Tool) -> Option<(String, String)> {
        tool.refresh_subagent_id();
        let id = tool.call_id.clone();
        let key = RowKey::Tool(id.clone());
        let mut activity = Activity::new(id.clone(), ActivityKind::Tool, String::new());
        activity.tool = Some(tool);
        self.put(activity, true);
        let index = *self.indices.get(&key)?;
        let current = self.entries[index].activity.tool.as_ref()?;
        self.running |= current.status.pending();
        current
            .subagent_id()
            .map(|subagent| (id, subagent.to_owned()))
    }

    pub(super) fn absorb_alias(&mut self, other: Self) {
        for entry in other.entries {
            // Existing canonical data takes precedence, especially when both
            // IDs received mirrors of the same in-progress stream.
            if !self.indices.contains_key(&entry.activity.key()) {
                self.put(entry.activity, entry.live);
            }
        }
        self.hidden.extend(other.hidden);
        self.rolled_back.extend(other.rolled_back);
        self.running |= other.running;
        self.attempt = self.attempt.take().or(other.attempt);
        self.retry = self.retry.take().or(other.retry);
        self.telemetry = self.telemetry.take().or(other.telemetry);
        self.turn = self.turn.or(other.turn);
        self.next_local_id = self.next_local_id.max(other.next_local_id);
    }

    pub(super) fn event(&mut self, event: AgentEvent) -> Option<(String, String)> {
        match event {
            AgentEvent::StreamStart { id } => {
                self.running = true;
                self.retry = None;
                if self.attempt.as_ref().is_none_or(|attempt| attempt.id != id) {
                    self.attempt = Some(Attempt {
                        id,
                        started_thinking: None,
                        thought_bytes: 0,
                        output_bytes: 0,
                    });
                }
            }
            AgentEvent::StreamRetry { id, delay_secs } => {
                if self
                    .attempt
                    .as_ref()
                    .is_some_and(|attempt| attempt.id == id)
                {
                    let thought = format!("{id}:thought");
                    let output = format!("{id}:output");
                    self.entries.retain(|entry| {
                        !matches!(
                            entry.activity.kind,
                            ActivityKind::Thought | ActivityKind::Output
                        ) || (entry.activity.id != thought && entry.activity.id != output)
                    });
                    self.rolled_back.extend([thought, output]);
                    self.rebuild_index();
                    self.attempt = None;
                    self.retry = Some(ConnectionWait {
                        stream_id: id,
                        delay_secs,
                    });
                }
            }
            AgentEvent::Output(text) => self.append_text(ActivityKind::Output, text),
            AgentEvent::Thought(text) => self.append_text(ActivityKind::Thought, text),
            AgentEvent::ToolQueued {
                id,
                name,
                arguments,
                batch,
            } => {
                let mut tool = Tool::new(id, name, ToolStatus::Queued);
                tool.set_arguments(arguments);
                tool.set_batch(batch.as_ref());
                return self.put_tool(tool);
            }
            AgentEvent::ToolCall {
                id,
                name,
                arguments,
                batch,
            } => {
                let mut tool = Tool::new(id, name, ToolStatus::Running);
                tool.set_arguments(arguments);
                tool.set_batch(batch.as_ref());
                return self.put_tool(tool);
            }
            AgentEvent::ToolResult {
                id,
                name,
                result,
                success,
                duration_ms,
                batch,
            } => {
                let status = if success {
                    ToolStatus::Success
                } else {
                    ToolStatus::Failed
                };
                let mut tool = Tool::new(id, name, status);
                tool.result = Some(result);
                tool.set_duration(duration_ms);
                tool.set_batch(batch.as_ref());
                return self.put_tool(tool);
            }
            AgentEvent::TurnStart { turn } => {
                self.running = true;
                self.turn = Some(turn);
                self.attempt = None;
                self.retry = None;
            }
            AgentEvent::Telemetry(telemetry) => self.telemetry = Some(telemetry),
            AgentEvent::Compacted {
                saved_chars,
                estimated_saved_tokens,
                evaporated_count,
                tokens_before,
                tokens_after,
            } => {
                let mut activity = Activity::new(
                    self.new_id("compact"),
                    ActivityKind::Compacted,
                    format!("{tokens_before} → {tokens_after} tokens"),
                );
                activity.detail = Some(json!({
                    "savedChars": saved_chars, "estimatedSavedTokens": estimated_saved_tokens,
                    "evaporatedCount": evaporated_count, "tokensBefore": tokens_before,
                    "tokensAfter": tokens_after,
                }));
                self.put(activity, true);
            }
            AgentEvent::Aborted => self.end_run(),
            AgentEvent::Error(error) => {
                self.end_run();
                let activity = Activity::new(self.new_id("error"), ActivityKind::Error, error);
                self.put(activity, true);
            }
        }
        None
    }
}
