use cvh_core::data::ActivityItem;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActivityKind {
    Prompt,
    Thought,
    Output,
    Tool,
    User,
    Steer,
    Question,
    Compacted,
    Summary,
    Error,
    System,
    Other,
}

impl ActivityKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Prompt => "Objective",
            Self::Thought => "Thinking",
            Self::Output => "Assistant",
            Self::Tool => "Tool",
            Self::User => "You",
            Self::Steer => "Steer",
            Self::Question => "Question",
            Self::Compacted => "Compacted context",
            Self::Summary => "Stage summary",
            Self::Error => "Error",
            Self::System => "System",
            Self::Other => "Activity",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ToolStatus {
    Unknown,
    Queued,
    Running,
    Success,
    Failed,
    Stopped,
}

impl ToolStatus {
    pub fn pending(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    pub index: u64,
    pub total: u64,
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub call_id: String,
    pub name: String,
    pub arguments: Option<Value>,
    pub result: Option<String>,
    pub duration_ms: Option<f64>,
    pub batch: Option<Batch>,
    pub status: ToolStatus,
    subagent_id: Option<String>,
}

fn text<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| value.get(key)?.as_str().filter(|s| !s.is_empty()))
}

fn positive_duration(ms: Option<f64>) -> Option<f64> {
    ms.filter(|ms| ms.is_finite() && *ms >= 0.)
}

impl Tool {
    pub(super) fn new(id: String, name: String, status: ToolStatus) -> Self {
        Self {
            call_id: id,
            name,
            arguments: None,
            result: None,
            duration_ms: None,
            batch: None,
            status,
            subagent_id: None,
        }
    }

    pub(super) fn load(raw: &Value, id: &str, row_duration: Option<f64>) -> Self {
        let params = raw.get("params").filter(|value| !value.is_null());
        let call_id = text(raw, &["id"])
            .or_else(|| params.and_then(|p| text(p, &["callId"])))
            .unwrap_or(id);
        let mut tool = Self::new(
            call_id.into(),
            text(raw, &["toolName", "name", "tool"])
                .unwrap_or("Tool")
                .into(),
            match text(raw, &["status"]) {
                Some("queued") => ToolStatus::Queued,
                Some("running") => ToolStatus::Running,
                Some("success" | "succeeded") => ToolStatus::Success,
                Some("failed" | "error") => ToolStatus::Failed,
                Some("stopped" | "aborted") => ToolStatus::Stopped,
                _ => ToolStatus::Unknown,
            },
        );
        tool.arguments = params.cloned();
        let result_keys = if tool.status == ToolStatus::Failed {
            ["stderr", "result", "stdout"]
        } else {
            ["result", "stdout", "stderr"]
        };
        tool.result = text(raw, &result_keys).map(str::to_owned);
        tool.duration_ms = positive_duration(
            raw.get("durationMs")
                .or_else(|| raw.get("duration_ms"))
                .and_then(Value::as_f64),
        )
        .or_else(|| positive_duration(row_duration));
        tool.set_batch(raw.get("batch"));
        tool.refresh_subagent_id();
        tool
    }

    pub(super) fn set_arguments(&mut self, args: String) {
        self.arguments = Some(serde_json::from_str(&args).unwrap_or_else(|_| json!({"raw": args})));
    }

    pub(super) fn set_batch(&mut self, batch: Option<&Value>) {
        self.batch = batch.and_then(|data| {
            let index = data.get("index")?.as_u64()?;
            let total = data.get("total")?.as_u64()?;
            (index > 0 && index <= total).then_some(Batch { index, total })
        });
    }

    pub(super) fn set_duration(&mut self, duration: Option<f64>) {
        self.duration_ms = positive_duration(duration);
    }

    /// Keep late call metadata without regressing a result into queued/running.
    /// For equal stages prefer incoming live data but preserve details it lacks.
    pub(super) fn merge(&mut self, incoming: Self) {
        let rank = |status| match status {
            ToolStatus::Unknown => 0,
            ToolStatus::Queued => 1,
            ToolStatus::Running => 2,
            ToolStatus::Stopped => 3,
            ToolStatus::Success | ToolStatus::Failed => 4,
        };
        let prefer = rank(incoming.status) >= rank(self.status);
        if !incoming.name.is_empty() && (self.name == "Tool" || prefer) {
            self.name = incoming.name;
        }
        if self.arguments.is_none() || (prefer && incoming.arguments.is_some()) {
            self.arguments = incoming.arguments;
        }
        if self.batch.is_none() || (prefer && incoming.batch.is_some()) {
            self.batch = incoming.batch;
        }
        if prefer {
            self.status = incoming.status;
            if incoming.result.is_some() {
                self.result = incoming.result;
            }
            self.duration_ms = incoming.duration_ms.or(self.duration_ms);
        }
        self.refresh_subagent_id();
    }

    pub fn subagent_id(&self) -> Option<&str> {
        self.subagent_id.as_deref()
    }

    pub(super) fn refresh_subagent_id(&mut self) {
        if !matches!(self.name.as_str(), "subagent" | "subagent_bg") {
            return;
        }
        self.subagent_id = self
            .arguments
            .as_ref()
            .and_then(|args| text(args, &["subagent_id", "subagentId"]))
            .map(str::to_owned)
            .or_else(|| {
                let result = self.result.as_deref()?;
                if let Ok(parsed) = serde_json::from_str::<Value>(result) {
                    if let Some(id) = text(&parsed, &["subagent_id", "subagentId"]) {
                        return Some(id.to_owned());
                    }
                }
                let (_, tail) = result.split_once("[Subagent ID:")?;
                let (id, _) = tail.split_once(']')?;
                let id = id.trim();
                (!id.is_empty()).then(|| id.to_owned())
            });
    }
}

#[derive(Clone, Debug)]
pub struct Activity {
    pub id: String,
    pub kind: ActivityKind,
    pub content: String,
    pub timestamp: String,
    pub duration_ms: Option<f64>,
    pub images: Vec<String>,
    pub tool: Option<Tool>,
    /// Raw payload for non-tool cards, e.g. question options and compaction stats.
    pub detail: Option<Value>,
    pub is_final: bool,
}

impl Activity {
    pub(super) fn new(id: String, kind: ActivityKind, content: String) -> Self {
        Self {
            id,
            kind,
            content,
            timestamp: String::new(),
            duration_ms: None,
            images: Vec::new(),
            tool: None,
            detail: None,
            is_final: false,
        }
    }

    pub(super) fn from_row(row: ActivityItem) -> Option<Self> {
        let kind = if row.is_runtime_error() {
            ActivityKind::Error
        } else {
            match row.item_type.as_str() {
                "prompt" => ActivityKind::Prompt,
                "thought" => ActivityKind::Thought,
                "output" | "assistant" => ActivityKind::Output,
                "tool" => ActivityKind::Tool,
                "user" => ActivityKind::User,
                "steer" => ActivityKind::Steer,
                "question" => ActivityKind::Question,
                "compacted" => ActivityKind::Compacted,
                "summary" => ActivityKind::Summary,
                "system" => ActivityKind::System,
                "compacted_archived" | "context_snapshot" | "deleted" => return None,
                _ => ActivityKind::Other,
            }
        };
        let duration_ms = positive_duration(row.duration_ms);
        let (tool, detail) = if kind == ActivityKind::Tool {
            (
                Some(
                    row.tool
                        .as_ref()
                        .map(|raw| Tool::load(raw, &row.id, duration_ms))
                        .unwrap_or_else(|| {
                            Tool::new(row.id.clone(), "Tool".into(), ToolStatus::Unknown)
                        }),
                ),
                None,
            )
        } else {
            (None, row.tool)
        };
        Some(Self {
            is_final: kind == ActivityKind::Output && row.id.starts_with("resp-"),
            content: row.content.unwrap_or_default(),
            timestamp: row.timestamp,
            duration_ms,
            images: row.images.unwrap_or_default(),
            id: row.id,
            kind,
            tool,
            detail,
        })
    }

    pub(super) fn key(&self) -> RowKey {
        match &self.tool {
            Some(tool) => RowKey::Tool(tool.call_id.clone()),
            None => RowKey::Activity(self.id.clone()),
        }
    }

    pub(super) fn merge(&mut self, mut incoming: Self) {
        if let (Some(tool), Some(new)) = (&mut self.tool, incoming.tool.take()) {
            tool.merge(new);
        }
        if !incoming.content.is_empty() {
            self.content = incoming.content;
        }
        if !incoming.timestamp.is_empty() && self.timestamp.is_empty() {
            self.timestamp = incoming.timestamp;
        }
        self.duration_ms = incoming.duration_ms.or(self.duration_ms);
        if !incoming.images.is_empty() {
            self.images = incoming.images;
        }
        self.detail = incoming.detail.or(self.detail.take());
        self.is_final |= incoming.is_final;
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) enum RowKey {
    Activity(String),
    Tool(String),
}
