//! User interaction within an MCP request, shared by Winc and Codex runtimes.
use super::*;
use std::fmt;

mod editor;
mod schema;
#[cfg(test)]
mod tests;
use editor::Editor;
pub(in crate::app::agent) use editor::Next;
use schema::Form;

pub(crate) const FORM: &str = "mcp_form";
pub(crate) const URL: &str = "mcp_url";
pub(super) const URL_REQUIRED: i64 = -32042;
pub(super) const CREATE: &str = "elicitation/create";
pub(super) const COMPLETE: &str = "notifications/elicitation/complete";
const MAX_REQUESTS: usize = 8;

#[derive(Debug, Clone)]
pub(crate) struct Request {
    pub(crate) kind: Kind,
    pub(in crate::app::agent) peer_cancel: Option<Cancel>,
}

#[derive(Debug, Clone)]
pub(crate) enum Kind {
    Form(Editor),
    JsonForm(Arc<Json>),
    Url(Browser),
}

#[derive(Clone)]
pub(crate) struct Browser {
    address: String,
    pub(crate) origin: String,
    pub(crate) reviewed: bool,
}

impl fmt::Debug for Browser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Browser")
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}

impl Browser {
    fn parse(address: &str) -> Option<Self> {
        if address.len() > 4096
            || address.chars().any(|c| c.is_control() || c.is_whitespace())
            || address.contains('\\')
        {
            return None;
        }
        let base = address.split('#').next()?;
        let uri = http::endpoint(base).ok().filter(http::protected_endpoint)?;
        Some(Self {
            address: address.into(),
            origin: http::origin(&uri),
            reviewed: false,
        })
    }

    pub(crate) fn address(&self) -> &str {
        &self.address
    }
}

impl Request {
    pub(crate) fn takes_text(&self) -> bool {
        !matches!(self.kind, Kind::Url(_))
    }

    pub(in crate::app::agent) fn cancelled(&self) -> bool {
        self.peer_cancel.as_ref().is_some_and(Cancel::is_cancelled)
    }

    pub(crate) fn form(&self) -> Option<&Editor> {
        match &self.kind {
            Kind::Form(editor) => Some(editor),
            _ => None,
        }
    }

    pub(in crate::app::agent) fn form_mut(&mut self) -> Option<&mut Editor> {
        match &mut self.kind {
            Kind::Form(editor) => Some(editor),
            _ => None,
        }
    }

    pub(crate) fn browser(&self) -> Option<&Browser> {
        match &self.kind {
            Kind::Url(browser) => Some(browser),
            _ => None,
        }
    }

    pub(crate) fn browser_mut(&mut self) -> Option<&mut Browser> {
        match &mut self.kind {
            Kind::Url(browser) => Some(browser),
            _ => None,
        }
    }

    pub(in crate::app::agent) fn cli_form(&self) -> Option<(String, String)> {
        match &self.kind {
            Kind::Form(editor) => Some((
                editor.form.description(),
                Json::Object(editor.form.defaults(true)).compact(),
            )),
            Kind::JsonForm(schema) => Some((schema.write(0), "{}".into())),
            Kind::Url(_) => None,
        }
    }

    pub(in crate::app::agent) fn draft(&self) -> Option<String> {
        match &self.kind {
            Kind::Form(editor) => Some(editor.draft()),
            Kind::JsonForm(_) => Some("{}".into()),
            Kind::Url(_) => None,
        }
    }

    pub(in crate::app::agent) fn validate_cli_answer(
        &self,
        answer: &str,
    ) -> Result<String, String> {
        self.payload(answer).map(|value| value.compact())
    }

    fn payload(&self, answer: &str) -> Result<Json, String> {
        match &self.kind {
            Kind::Form(editor) => editor.form.payload(answer),
            Kind::JsonForm(_) => Json::parse(answer)
                .filter(|v| v.as_object().is_some())
                .ok_or_else(|| t!("agent-form-json").to_owned()),
            Kind::Url(_) => Err(t!("agent-form-json").to_owned()),
        }
    }
}

enum Response {
    Answer(Json),
    Opened,
    Declined,
    Cancelled,
}

impl Response {
    fn encode(self) -> Json {
        let (action, answer) = match self {
            Self::Answer(data) => ("accept", Some(data)),
            Self::Opened => ("accept", None),
            Self::Declined => ("decline", None),
            Self::Cancelled => ("cancel", None),
        };
        let mut fields = vec![("action", text(action))];
        if let Some(answer) = answer {
            fields.push(("content", answer));
        }
        Json::object(fields)
    }

    fn summary(&self) -> (ToolStatus, &'static str) {
        match self {
            Self::Answer(_) => (ToolStatus::Done, t!("agent-form-submitted")),
            Self::Opened => (ToolStatus::Done, t!("agent-form-browser-open")),
            Self::Declined => (ToolStatus::Denied, t!("agent-form-declined")),
            Self::Cancelled => (ToolStatus::Interrupted, t!("agent-form-cancelled")),
        }
    }
}

fn value<'a>(data: &'a Json, field: &str) -> Option<&'a str> {
    data.get(field)?.as_str()
}

fn label(value: &str) -> String {
    value
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .take(1000)
        .collect()
}

fn request(
    params: &Json,
    allow_url: bool,
    native: bool,
    peer_cancel: Option<Cancel>,
    redact: &dyn Fn(String) -> String,
) -> Option<Request> {
    let kind = match params.get("mode").map_or(Some("form"), Json::as_str)? {
        "form" => {
            let schema = params.get("requestedSchema")?;
            let serialized = schema.compact();
            if redact(serialized.clone()) != serialized {
                return None;
            }
            Kind::Form(Editor::new(Arc::new(Form::parse(schema)?)))
        }
        "openai/form" | "openaiForm" if native => {
            Kind::JsonForm(Arc::new(params.get("requestedSchema")?.clone()))
        }
        "url" if allow_url => Kind::Url(Browser::parse(value(params, "url")?)?),
        _ => return None,
    };
    Some(Request { kind, peer_cancel })
}

fn ask(
    id: &str,
    server: &str,
    prompt: &str,
    request: Request,
    ask: &dyn Fn(ApprovalRequest) -> Decision,
) -> Response {
    let tool = if request.takes_text() { FORM } else { URL };
    let cancelled = request.peer_cancel.clone();
    let decision = ask(ApprovalRequest {
        call_id: id.into(),
        tool: tool.into(),
        title: server.into(),
        detail: prompt.into(),
        choices: Vec::new(),
        diff: Vec::new(),
        edit: None,
        elicitation: Some(request.clone()),
    });
    if cancelled.is_some_and(|cancel| cancel.is_cancelled()) {
        return Response::Cancelled;
    }
    match decision {
        Decision::Text(data) => request
            .payload(&data)
            .map_or(Response::Declined, Response::Answer),
        Decision::Allow if tool == URL => Response::Opened,
        Decision::Cancel => Response::Cancelled,
        _ => Response::Declined,
    }
}

pub(in crate::app::agent) fn native(
    params: &Json,
    ours: bool,
    decide: &dyn Fn(ApprovalRequest) -> Decision,
) -> Json {
    let response = if ours && let Some(request) = request(params, true, true, None, &|s| s) {
        ask(
            value(params, "itemId").unwrap_or_default(),
            value(params, "serverName").unwrap_or_default(),
            &label(value(params, "message").unwrap_or_default()),
            request,
            decide,
        )
    } else {
        Response::Declined
    };
    response.encode()
}

pub(in crate::app::agent) struct Exchange<'a> {
    pub(super) server: &'a str,
    pub(super) ask: &'a dyn Fn(ApprovalRequest) -> Decision,
    pub(super) emit: &'a dyn Fn(AgentEvent),
    requests: usize,
    urls: BTreeMap<String, String>,
    pending_form: Option<String>,
    binding: Option<(&'a Registration, &'a str)>,
    native: bool,
}

impl<'a> Exchange<'a> {
    pub(in crate::app::agent) fn new(
        server: &'a str,
        ask: &'a dyn Fn(ApprovalRequest) -> Decision,
        emit: &'a dyn Fn(AgentEvent),
    ) -> Self {
        Self {
            server,
            ask,
            emit,
            requests: 0,
            urls: BTreeMap::new(),
            pending_form: None,
            binding: None,
            native: false,
        }
    }

    pub(in crate::app::agent) fn native(mut self) -> Self {
        self.native = true;
        self
    }

    pub(super) fn bound(mut self, server: &'a Registration, identity: Option<&'a str>) -> Self {
        self.binding = identity.map(|identity| (server, identity));
        self
    }

    fn binding_is_current(&self) -> bool {
        self.binding
            .is_none_or(|(server, identity)| auth::check_binding(server, Some(identity)).is_ok())
    }

    pub(in crate::app::agent) fn prompt(
        &mut self,
        params: &Json,
        allow_url: bool,
        cancel: &Cancel,
        peer_cancel: Option<Cancel>,
        redact: &dyn Fn(String) -> String,
    ) -> Option<Json> {
        if self.requests >= MAX_REQUESTS {
            return Some(Response::Declined.encode());
        }
        let request = request(params, allow_url, self.native, peer_cancel, redact)?;
        let message = value(params, "message")?;
        let message = request.browser().map_or_else(
            || message.to_owned(),
            |browser| message.replace(browser.address(), &browser.origin),
        );
        let prompt = label(&redact(message));
        if prompt.trim().is_empty() {
            return None;
        }
        let mut fields = vec![("message", text(&prompt))];
        let tool = match &request.kind {
            Kind::Form(form) => {
                fields.push((
                    "fields",
                    Json::Array(
                        form.form
                            .fields
                            .iter()
                            .map(|field| text(&field.title))
                            .collect(),
                    ),
                ));
                FORM
            }
            Kind::JsonForm(_) => FORM,
            Kind::Url(browser) => {
                let id =
                    value(params, "elicitationId").filter(|s| !s.is_empty() && s.len() <= 1024)?;
                if self.urls.contains_key(id) {
                    return Some(Response::Declined.encode());
                }
                fields.push(("origin", text(&browser.origin)));
                URL
            }
        };
        self.requests += 1;
        let id = sessions::new_id();
        let activity = if tool == FORM {
            t!("agent-form-label")
        } else {
            t!("agent-form-browser-label")
        };
        (self.emit)(AgentEvent::McpStarted(
            ai::ToolCall {
                id: id.clone(),
                name: tool.into(),
                arguments: Json::object(fields).compact(),
            },
            ToolLabel {
                server: self.server.into(),
                name: activity.into(),
            },
        ));
        let response = if cancel.is_cancelled() || request.cancelled() || !self.binding_is_current()
        {
            Response::Cancelled
        } else {
            let response = ask(&id, self.server, &prompt, request, self.ask);
            if cancel.is_cancelled() || !self.binding_is_current() {
                Response::Cancelled
            } else {
                response
            }
        };
        match &response {
            Response::Opened => {
                self.urls.insert(value(params, "elicitationId")?.into(), id);
            }
            Response::Answer(_) => self.pending_form = Some(id),
            _ => self.finish(id, response.summary()),
        }
        Some(response.encode())
    }

    pub(in crate::app::agent) fn acknowledged(&mut self, sent: bool) {
        if let Some(id) = self.pending_form.take() {
            let outcome = if sent {
                (ToolStatus::Done, t!("agent-form-submitted"))
            } else {
                (ToolStatus::Interrupted, t!("agent-form-unconfirmed"))
            };
            self.finish(id, outcome);
        }
    }

    fn finish(&self, id: String, (status, output): (ToolStatus, &str)) {
        (self.emit)(AgentEvent::Result {
            id,
            status,
            output: output.into(),
            wire: ChatMessage::new("assistant", ""),
        });
    }

    pub(super) fn completed(&mut self, params: &Json) {
        if let Some(id) = value(params, "elicitationId").and_then(|id| self.urls.remove(id)) {
            self.finish(id, (ToolStatus::Done, t!("agent-form-browser-complete")));
        }
    }

    pub(in crate::app::agent) fn finish_urls(&mut self, cancelled: bool) {
        self.acknowledged(false);
        let summary = if cancelled {
            Response::Cancelled.summary()
        } else {
            Response::Opened.summary()
        };
        for id in std::mem::take(&mut self.urls).into_values() {
            self.finish(id, summary);
        }
    }
}

impl App {
    pub(in crate::app::agent) fn set_form_input(&mut self, draft: &str) {
        self.agent.chat.input.set_text(draft);
        self.agent.chat.input.set_caret(draft.len(), false);
        self.focus = crate::app::Focus::AgentInput;
        self.request_redraw();
    }

    pub(in crate::app::agent) fn cancel_elicitation(&mut self) {
        if self
            .agent
            .chat
            .approval
            .as_ref()
            .is_some_and(|approval| approval.elicitation.is_some())
            && let Some(approval) = self.agent.chat.approval.take()
        {
            self.agent.chat.restore_question_draft();
            settle_approval(approval.ticket, Decision::Cancel);
            self.request_redraw();
        }
    }

    pub(in crate::app::agent) fn back_elicitation(&mut self) {
        let chat = &mut self.agent.chat;
        if let Some(draft) = chat
            .approval
            .as_mut()
            .and_then(|a| a.elicitation.as_mut()?.form_mut()?.back(chat.input.text()))
        {
            self.set_form_input(&draft);
        }
    }

    pub(in crate::app::agent) fn page_elicitation_options(&mut self) {
        if let Some(editor) = self
            .agent
            .chat
            .approval
            .as_mut()
            .and_then(|a| a.elicitation.as_mut()?.form_mut())
        {
            editor.next_options();
            self.request_redraw();
        }
    }
}

impl AgentChat {
    pub(in crate::app::agent) fn dismiss_resolved_elicitation(&mut self, id: &str) {
        if self
            .approval
            .as_ref()
            .is_some_and(|a| a.call_id == id && a.elicitation.is_some())
            && let Some(approval) = self.approval.take()
        {
            self.restore_question_draft();
            settle_approval(approval.ticket, Decision::Cancel);
        }
    }
}
