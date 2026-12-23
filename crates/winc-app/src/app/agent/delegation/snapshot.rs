//! Bounded, persistable child history attached to the parent tool card.
use super::*;
use std::fmt::Write as _;

const ENTRY_BYTES: usize = 8 * 1024;
const HISTORY_BYTES: usize = 64 * 1024;
const MAX_ENTRIES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Status {
    Running,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

impl Status {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Running => t!("agent-tool-running"),
            Self::Completed => t!("agent-tool-done"),
            Self::Failed => t!("agent-tool-failed"),
            Self::Cancelled => t!("agent-delegation-cancelled"),
            Self::Interrupted => t!("agent-tool-stopped"),
        }
    }

    pub(in crate::app::agent) fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "running" => Self::Running,
            "interrupted" => Self::Interrupted,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    heading: Arc<str>,
    text: Arc<str>,
    markdown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(super) role: Option<String>,
    pub(super) model: Option<String>,
    pub(super) task: String,
    pub(crate) status: Status,
    pub(crate) reused: bool,
    pub(crate) activity: String,
    pub(super) answer: String,
    pub(in crate::app::agent) workspace: Option<workspace::Workspace>,
    entries: Vec<Entry>,
    omitted: bool,
    tokens: usize,
    estimated: bool,
}

pub(super) fn bounded(text: &str, bytes: usize) -> &str {
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

impl Snapshot {
    pub(super) fn new(id: String, name: String, task: String) -> Self {
        Self {
            id,
            name,
            role: None,
            model: None,
            task,
            status: Status::Running,
            reused: false,
            activity: String::new(),
            answer: String::new(),
            workspace: None,
            entries: Vec::new(),
            omitted: false,
            tokens: 0,
            estimated: false,
        }
    }

    pub(crate) fn task(&self) -> &str {
        &self.task
    }

    pub(in crate::app::agent) fn role_label(&self) -> Option<String> {
        Some(format!(
            "{} · {}",
            self.role.as_deref()?,
            self.model.as_deref()?
        ))
    }

    pub(crate) fn answer(&self) -> &str {
        &self.answer
    }

    pub(crate) fn has_worktree(&self) -> bool {
        self.workspace.is_some()
    }

    pub(super) fn account(&mut self, count: usize, estimated: bool) {
        self.tokens = self.tokens.saturating_add(count);
        self.estimated |= estimated;
    }

    pub(super) fn complete(&mut self, answer: &str) {
        self.answer = bounded(answer.trim(), ENTRY_BYTES).to_owned();
        self.omitted |= self.answer.len() < answer.trim().len();
        self.status = Status::Completed;
        self.activity.clear();
    }

    pub(super) fn entry(&mut self, heading: &str, text: &str, markdown: bool) {
        self.omitted |= text.len() > ENTRY_BYTES;
        self.entries.push(Entry {
            heading: bounded(heading, 256).into(),
            text: bounded(text, ENTRY_BYTES).into(),
            markdown,
        });
        let mut bytes: usize = self
            .entries
            .iter()
            .map(|item| item.heading.len() + item.text.len())
            .sum();
        while bytes > HISTORY_BYTES || self.entries.len() > MAX_ENTRIES {
            let entry = self.entries.remove(0);
            bytes -= entry.heading.len() + entry.text.len();
            self.omitted = true;
        }
    }

    pub(in crate::app::agent) fn visible_bytes(&self) -> usize {
        self.entries
            .iter()
            .map(|item| item.heading.len() + item.text.len())
            .sum::<usize>()
            + self.task.len()
            + self.answer.len()
            + self.activity.len()
    }

    pub(in crate::app::agent) fn wire(&self, include_answer: bool) -> Json {
        let mut data = vec![
            ("id", Json::String(self.id.clone())),
            ("name", Json::String(self.name.clone())),
            ("status", Json::String(self.status.key().to_owned())),
            ("tokensUsed", Json::Number(self.tokens as f64)),
            ("estimatedUsage", Json::Bool(self.estimated)),
        ];
        if !self.activity.is_empty() {
            data.push(("activity", Json::String(self.activity.clone())));
        }
        if let Some(role) = &self.role {
            data.push(("role", Json::String(role.clone())));
        }
        if let Some(model) = &self.model {
            data.push(("model", Json::String(model.clone())));
        }
        if self.has_worktree() {
            data.push(("workspace", Json::String("worktree".into())));
        }
        if self.reused {
            data.push(("reused", Json::Bool(true)));
        }
        if include_answer && !self.answer.is_empty() {
            data.push(("result", Json::String(self.answer.clone())));
        }
        Json::object(data)
    }

    pub(super) fn bounded_result(&self, limit: usize) -> Json {
        let mut data = self.wire(false);
        if let Json::Object(row) = &mut data {
            let answer = bounded(&self.answer, limit);
            if !answer.is_empty() {
                row.insert("result".into(), Json::String(answer.to_owned()));
            }
            if answer.len() < self.answer.len() || self.omitted {
                row.insert("truncated".into(), Json::Bool(true));
            }
        }
        data
    }

    pub(in crate::app::agent) fn encode(&self) -> Json {
        Json::object([
            ("summary", self.wire(true)),
            ("task", Json::String(self.task.clone())),
            ("omitted", Json::Bool(self.omitted)),
            (
                "workspace",
                self.workspace
                    .as_ref()
                    .map_or(Json::Null, workspace::Workspace::encode),
            ),
            (
                "entries",
                Json::Array(
                    self.entries
                        .iter()
                        .map(|item| {
                            Json::object([
                                ("heading", Json::String(item.heading.to_string())),
                                ("text", Json::String(item.text.to_string())),
                                ("markdown", Json::Bool(item.markdown)),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }

    pub(in crate::app::agent) fn decode(value: &Json) -> Option<Self> {
        let summary = value.get("summary")?;
        let status = Status::from_key(summary.get("status")?.as_str()?)?;
        let id = summary.get("id")?.as_str()?;
        if !valid_id(id) {
            return None;
        }
        let mut state = Self::new(
            id.to_owned(),
            bounded(summary.get("name")?.as_str()?, 256).to_owned(),
            bounded(value.get("task")?.as_str()?, MAX_TASK).to_owned(),
        );
        state.status = if status == Status::Running {
            Status::Interrupted
        } else {
            status
        };
        state.workspace = match value.get("workspace") {
            None | Some(Json::Null) => None,
            Some(value) => Some(workspace::Workspace::decode(value, id)?),
        };
        state.reused = summary.get("reused").and_then(Json::as_bool) == Some(true);
        state.role = summary
            .get("role")
            .and_then(Json::as_str)
            .map(|role| bounded(role, 512).to_owned());
        state.model = summary
            .get("model")
            .and_then(Json::as_str)
            .map(|model| bounded(model, 512).to_owned());
        state.activity = summary
            .get("activity")
            .and_then(Json::as_str)
            .map_or_else(String::new, |s| bounded(s, ENTRY_BYTES).to_owned());
        state.answer = summary
            .get("result")
            .and_then(Json::as_str)
            .map_or_else(String::new, |s| bounded(s, ENTRY_BYTES).to_owned());
        state.tokens = summary
            .get("tokensUsed")
            .and_then(Json::as_number)
            .unwrap_or_default() as usize;
        state.estimated = summary.get("estimatedUsage").and_then(Json::as_bool) == Some(true);
        state.omitted = value.get("omitted").and_then(Json::as_bool) == Some(true);
        for item in value.get("entries")?.as_array()?.iter().take(MAX_ENTRIES) {
            state.entry(
                item.get("heading")?.as_str()?,
                item.get("text")?.as_str()?,
                item.get("markdown")?.as_bool()?,
            );
        }
        Some(state)
    }

    pub(super) fn preview(&self) -> String {
        let mut text = format!(
            "# {}\n\n{} · {}{} tokens\n\n{}\n\n",
            review::plain(&self.name),
            self.status.label(),
            if self.estimated { "≈" } else { "" },
            self.tokens,
            review::plain(&self.task),
        );
        if self.omitted {
            let _ = writeln!(text, "{}\n", t!("agent-delegation-history-omitted"));
        }
        if let Some(role) = self.role_label() {
            let _ = writeln!(text, "{}\n", review::plain(&role));
        }
        for item in &self.entries {
            let heading = review::plain(&item.heading);
            if item.markdown {
                let _ = writeln!(text, "## {heading}\n\n{}\n", item.text);
            } else {
                let longest = item
                    .text
                    .split(|c| c != '~')
                    .map(str::len)
                    .max()
                    .unwrap_or(0);
                let fence = "~".repeat(3.max(longest + 1));
                let _ = writeln!(
                    text,
                    "<details>\n<summary>{heading}</summary>\n\n{fence}\n{}\n{fence}\n\n</details>\n",
                    item.text
                );
            }
        }
        if !self.activity.is_empty() {
            let _ = writeln!(text, "{}", review::plain(&self.activity));
        }
        text
    }
}
