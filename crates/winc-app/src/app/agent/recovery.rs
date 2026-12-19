//! Restart a failed model request from the recorded tool results. Approval is
//! saved before a mutating tool runs, including edits applied on the UI thread.
use super::*;
#[cfg(test)]
mod tests;

#[derive(Debug, Clone)]
pub(super) struct Recovery {
    /// First row following the original prompt. Also identifies its file changes.
    pub(super) start: usize,
    pub(super) system: String,
    pub(super) tools: Vec<String>,
    pub(super) notice: Option<usize>,
    /// The last interruption of this turn while a retry is running.
    retrying_notice: Option<usize>,
    /// Rows whose approved operations have a result, and the one still outstanding.
    pub(super) effects: Vec<usize>,
    pub(super) pending: Option<usize>,
    pub(super) review_baseline: Option<String>,
    pub(super) hooks: hooks::Plan,
    pub(super) web: Option<web_search::Request>,
}

impl Recovery {
    pub(super) fn begin_retry(&mut self) {
        self.retrying_notice = self.notice.take();
    }

    pub(super) fn mark_uncertain(&self, rows: &mut [Message]) {
        if let Some(Message {
            role: Role::Tool(tool),
            ..
        }) = self.pending.and_then(|row| rows.get_mut(row))
        {
            tool.status = ToolStatus::Uncertain;
        }
    }

    pub(super) fn failure_text(&self, rows: &[Message], text: String) -> String {
        let Some(Message {
            role: Role::Tool(tool),
            ..
        }) = self.pending.and_then(|row| rows.get(row))
        else {
            return text;
        };
        let op = tool.detail();
        let detail = if op.is_empty() {
            tool.tool_heading().into_owned()
        } else {
            op.chars().take(240).collect()
        };
        format!(
            "{text}\n{}",
            t!("agent-retry-check-effect", operation = detail)
        )
    }

    pub(super) fn shift_rows(&mut self, at: usize, inserted: bool) {
        for row in self
            .effects
            .iter_mut()
            .chain(self.pending.iter_mut())
            .chain(self.notice.iter_mut())
            .chain(self.retrying_notice.iter_mut())
        {
            if *row >= at {
                *row = if inserted {
                    *row + 1
                } else {
                    row.saturating_sub(1)
                };
            }
        }
    }
    pub(super) fn new(start: usize, system: String, tools: &[ToolDef]) -> Self {
        Self {
            start,
            system,
            tools: tools.iter().map(|t| t.name.to_string()).collect(),
            notice: None,
            retrying_notice: None,
            effects: Vec::new(),
            pending: None,
            review_baseline: None,
            hooks: hooks::Plan::default(),
            web: None,
        }
    }

    pub(super) fn encode(&self) -> Json {
        let index = |i: usize| Json::Number(i as f64);
        Json::object([
            ("start", index(self.start)),
            ("system", Json::String(self.system.clone())),
            (
                "tools",
                Json::Array(self.tools.iter().cloned().map(Json::String).collect()),
            ),
            ("notice", self.notice.map_or(Json::Null, index)),
            (
                "effects",
                Json::Array(self.effects.iter().copied().map(index).collect()),
            ),
            ("pending", self.pending.map_or(Json::Null, index)),
            ("hooks", self.hooks.encode()),
            (
                "web",
                self.web
                    .as_ref()
                    .map_or(Json::Null, web_search::Request::encode),
            ),
            ("after_hook_ready", Json::Bool(self.hooks.after_ready)),
            (
                "review_baseline",
                self.review_baseline
                    .clone()
                    .map_or(Json::Null, Json::String),
            ),
        ])
    }

    pub(super) fn decode(value: Option<&Json>, rows: &[Message]) -> std::io::Result<Option<Self>> {
        let Some(v) = value.filter(|v| **v != Json::Null) else {
            return Ok(None);
        };
        // Interrupted requests from the retired runtime cannot be resumed by the local engine.
        if v.get("native").is_some_and(|value| *value != Json::Null) {
            return Ok(None);
        }
        let invalid = || {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Invalid chat recovery record",
            )
        };
        let index = |v: &Json| {
            v.as_number()
                .filter(|n| *n >= 0.0 && n.fract() == 0.0 && *n <= rows.len() as f64)
                .map(|n| n as usize)
                .ok_or_else(invalid)
        };
        let optional = |key: &str| {
            v.get(key)
                .filter(|v| **v != Json::Null)
                .map(index)
                .transpose()
        };
        let start = index(v.get("start").ok_or_else(invalid)?)?;
        let pending = optional("pending")?;
        let effects = v
            .get("effects")
            .and_then(Json::as_array)
            .ok_or_else(invalid)?
            .iter()
            .map(index)
            .collect::<Result<Vec<_>, _>>()?;
        let notice = optional("notice")?;
        if start == 0
            || !rows[start - 1].is_user()
            || effects
                .iter()
                .chain(pending.iter())
                .any(|&i| i < start || !matches!(rows.get(i).map(|m| &m.role), Some(Role::Tool(_))))
            || notice.is_some_and(|i| {
                i < start || !matches!(rows.get(i).map(|m| &m.role), Some(Role::Notice))
            })
        {
            return Err(invalid());
        }
        let tools = v
            .get("tools")
            .and_then(Json::as_array)
            .ok_or_else(invalid)?
            .iter()
            .map(|v| v.as_str().map(str::to_owned).ok_or_else(invalid))
            .collect::<Result<_, _>>()?;
        let mut hooks = match v.get("hooks") {
            Some(value) => hooks::Plan::decode(value).ok_or_else(invalid)?,
            None => hooks::Plan::default(),
        };
        hooks.after_ready = v.get("after_hook_ready").and_then(Json::as_bool) == Some(true);
        if hooks.after_ready && hooks.after.is_none() {
            return Err(invalid());
        }
        Ok(Some(Self {
            start,
            notice,
            retrying_notice: None,
            effects,
            pending,
            tools,
            hooks,
            web: match v.get("web") {
                Some(value) if *value != Json::Null => {
                    Some(web_search::Request::decode(value).ok_or_else(invalid)?)
                }
                _ => None,
            },
            review_baseline: v
                .get("review_baseline")
                .and_then(Json::as_str)
                .map(str::to_owned),
            system: v
                .get("system")
                .and_then(Json::as_str)
                .ok_or_else(invalid)?
                .into(),
        }))
    }
}

pub(super) struct Receipt {
    key: Json,
    pub(super) status: ToolStatus,
    pub(super) output: String,
    pub(super) log: Option<(logs::Record, String)>,
}

fn effect_key(call: &ai::ToolCall) -> Option<Json> {
    if mcp::is_tool(&call.name) {
        let args = Json::parse(&call.arguments).filter(|value| value.as_object().is_some())?;
        return Some(Json::Array(vec![Json::String(call.name.clone()), args]));
    }
    let args = ToolArgs::parse(call);
    let (path, fields): (_, &[&str]) = match call.name.as_str() {
        "run_command" | hooks::BEFORE | hooks::AFTER => {
            (args.string("cwd").unwrap_or_default(), &["command"])
        }
        web_search::TOOL => (String::new(), &["binding", "query"]),
        "write_file" => (args.string("path")?, &["content"]),
        "edit_file" if args.0.get("edits").is_some() => {
            let path = files::relative(&args.string("path")?).ok()?;
            return Some(Json::Array(vec![
                Json::String(call.name.clone()),
                Json::String(path.to_str()?.into()),
                args.0.get("edits")?.clone(),
            ]));
        }
        "edit_file" => (args.string("path")?, &["old_text", "new_text"]),
        _ => return None,
    };
    let path = files::relative(&path).ok()?;
    let mut key = vec![
        Json::String(call.name.clone()),
        Json::String(path.to_str()?.into()),
    ];
    for field in fields {
        key.push(Json::String(args.string(field)?));
    }
    Some(Json::Array(key))
}

impl Receipt {
    pub(super) fn find<'a>(receipts: &'a [Self], call: &ai::ToolCall) -> Option<&'a Self> {
        if receipts.is_empty() {
            return None;
        }
        let key = effect_key(call)?;
        receipts.iter().rev().find(|r| r.key == key)
    }
}

impl AgentChat {
    pub(crate) fn retry_row(&self) -> Option<usize> {
        self.recovery.as_ref()?.notice.filter(|_| !self.running())
    }

    pub(super) fn receipts(&self) -> Vec<Receipt> {
        self.recovery
            .iter()
            .flat_map(|r| &r.effects)
            .filter_map(|&i| {
                let message = self.messages.get(i)?;
                let Role::Tool(t) = &message.role else {
                    return None;
                };
                let log = message.command_log();
                let saved_output = log.and_then(|_| {
                    let result = self
                        .wire
                        .iter()
                        .rev()
                        .chain(self.branches.archived.iter().rev())
                        .find(|m| m.tool_call_id.as_deref() == Some(&t.call.id))?;
                    if result.role == "tool" {
                        Some(result.content.as_str())
                    } else {
                        result.content.strip_prefix("Tool run_command result: ")
                    }
                });
                Some(Receipt {
                    key: effect_key(&t.call)?,
                    status: t.status,
                    output: saved_output.unwrap_or(&message.text).to_owned(),
                    log: log
                        .cloned()
                        .map(|log| (log, message.text.preview().to_owned())),
                })
            })
            .collect()
    }

    pub(super) fn record_failure(&mut self, text: String) {
        self.output_pending = false;
        self.finish_partial_reply();
        let text = if let Some(r) = &mut self.recovery {
            r.mark_uncertain(&mut self.messages);
            let text = r.failure_text(&self.messages, text);
            // Reuse an identical interruption only on an immediate retry of
            // this very turn. Keep distinct failures and intervening output.
            if let Some(row) = r.retrying_notice.take()
                && r.pending.is_none()
                && row + 1 == self.messages.len()
                && let Message {
                    role: Role::Notice,
                    text: previous,
                } = &self.messages[row]
                && previous.object().is_none()
                && previous.preview() == text
            {
                r.notice = Some(row);
                return;
            }
            r.notice = Some(self.messages.len());
            text
        } else {
            text
        };
        self.messages.push(Message {
            role: Role::Notice,
            text: text.into(),
        });
    }

    pub(super) fn finish_recovery(&mut self) {
        let Some(r) = &self.recovery else { return };
        if r.notice.is_some() || self.turn_start != r.start {
            return;
        }
        if r.pending.is_some() || self.running.as_ref().is_some_and(|(_, c)| c.is_cancelled()) {
            self.record_failure(t!("agent-turn-interrupted").to_owned());
        } else {
            self.recovery = None;
        }
    }

    pub(super) fn authorize_effect(
        &mut self,
        id: &str,
        tool: &str,
        current: bool,
    ) -> std::io::Result<()> {
        if !(mcp::is_tool(tool) || matches!(tool, "run_command" | "write_file" | "edit_file")) {
            return Ok(());
        }
        let Some(r) = &mut self.recovery else {
            return Ok(());
        };
        let row = self.messages[r.start..].iter().rposition(|m| {
            matches!(&m.role, Role::Tool(t) if t.call.id == id && t.status == ToolStatus::Running)
        }).ok_or_else(|| std::io::Error::other(t!("agent-retry-missing-call").to_owned()))?;
        r.pending = Some(r.start + row);
        if let Err(error) = self.save(current) {
            self.recovery.as_mut().unwrap().pending = None;
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn record_effect_result(&mut self, id: &str, status: ToolStatus) {
        let Some(r) = &mut self.recovery else { return };
        let Some(row) = r.pending else { return };
        if !matches!(self.messages.get(row).map(|m| &m.role), Some(Role::Tool(t)) if t.call.id == id)
        {
            return;
        }
        // A killed shell may have made some of its changes before being stopped.
        if status == ToolStatus::Uncertain
            || status == ToolStatus::Failed
                && self.running.as_ref().is_some_and(|(_, c)| c.is_cancelled())
        {
            return;
        }
        r.pending = None;
        if matches!(status, ToolStatus::Done | ToolStatus::Failed) {
            r.effects.push(row);
        }
    }

    pub(super) fn resolve_effect(&mut self, row: usize, outcome: &str) -> Result<(), String> {
        let Some(r) = &mut self.recovery else {
            return Err(t!("agent-retry-unavailable").to_owned());
        };
        if r.pending != Some(row) || outcome.trim().is_empty() {
            return Err(t!("agent-retry-outcome-hint").to_owned());
        }
        let message = &mut self.messages[row];
        let Role::Tool(t) = &mut message.role else {
            return Err(t!("agent-retry-missing-call").to_owned());
        };
        let unapplied = outcome.trim() == "/unapplied";
        let text = if unapplied {
            t!("agent-retry-unapplied").to_owned()
        } else {
            t!("agent-retry-observed", result = outcome.trim())
        };
        t.status = if unapplied {
            ToolStatus::Interrupted
        } else {
            ToolStatus::Verified
        };
        message.text = text.clone().into();
        t.history.log = None;
        r.pending = None;
        if !unapplied {
            r.effects.push(row);
        }
        self.layout.content_changed(row);
        if matches!(
            t.call.name.as_str(),
            hooks::BEFORE | hooks::AFTER | web_search::TOOL
        ) {
            return Ok(());
        }
        let id = t.call.id.clone();
        let fallback = || ChatMessage::new("user", format!("Tool {} result: {text}", t.call.name));
        if let Some(result) = self
            .wire
            .iter_mut()
            .rev()
            .find(|m| m.tool_call_id.as_deref() == Some(&id))
        {
            result.content = if result.role == "tool" {
                text
            } else {
                fallback().content
            };
        } else {
            // Text-tool providers have no native call group to close on reload.
            let mut result = fallback();
            result.tool_call_id = Some(id);
            self.wire.push(result);
        }
        self.invalidate_recovered_history();
        Ok(())
    }
}

impl App {
    pub(super) fn retry_agent(&mut self) -> Result<(), String> {
        let chat = &self.agent.chat;
        let Some(r) = chat
            .recovery
            .as_ref()
            .filter(|_| chat.retry_row().is_some())
        else {
            return Err(t!("agent-retry-unavailable").to_owned());
        };
        if let Some(row) = r.pending {
            let Role::Tool(tool) = &chat.messages[row].role else {
                return Err(t!("agent-retry-missing-call").to_owned());
            };
            let detail = tool.detail();
            let kind = crate::app::PromptKind::AgentToolOutcome {
                session: chat.session_id().into(),
                row,
                detail,
            };
            self.open_prompt(kind, TextField::default());
            return Ok(());
        }
        let typed = chat.messages[r.start - 1].text.preview().to_owned();
        self.start_agent_request(typed, true);
        Ok(())
    }

    pub(in crate::app) fn confirm_agent_tool_outcome(
        &mut self,
        session: &str,
        row: usize,
        text: &str,
    ) {
        let result = (|| {
            if self.agent.chat.session_id() != session || self.agent.chat.retry_row().is_none() {
                return Err(t!("agent-retry-unavailable").to_owned());
            }
            if self
                .require_model_history(|| model_loading::Operation::Verify {
                    row,
                    outcome: text.to_owned(),
                })
                .map_err(|error| t!("agent-history-error", error = error.to_string()))?
            {
                return Ok(());
            }
            self.agent.chat.resolve_effect(row, text)?;
            self.write_agent_chat().map_err(|e| e.to_string())?;
            self.retry_agent()
        })();
        if let Err(error) = result {
            self.notify(crate::app::NoticeKind::Warning, error);
        }
    }
}
