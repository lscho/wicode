//! Interactive questions share the same reply channel as other pending requests.
use super::*;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) label: String,
    pub(crate) description: String,
}

pub(crate) fn detail(question: &str, choices: &[Choice]) -> String {
    let mut lines = vec![question.to_owned()];
    for choice in choices {
        if choice.description.is_empty() {
            lines.push(choice.label.clone());
        } else {
            lines.push(format!("{} — {}", choice.label, choice.description));
        }
    }
    lines.join("\n")
}

pub(super) fn ask(
    id: &str,
    question: &Json,
    respond: &dyn Fn(ApprovalRequest) -> Decision,
) -> (ToolStatus, String) {
    let text = question
        .get("question")
        .and_then(Json::as_str)
        .unwrap_or("")
        .trim();
    if text.is_empty() {
        return (ToolStatus::Failed, t!("agent-question-missing").to_owned());
    }
    let mut choices = Vec::new();
    for option in question
        .get("options")
        .and_then(Json::as_array)
        .unwrap_or(&[])
    {
        let label = option
            .as_str()
            .or_else(|| option.get("label").and_then(Json::as_str));
        if let Some(label) = label.filter(|s| !s.trim().is_empty())
            && !choices.iter().any(|c: &Choice| c.label == label)
        {
            choices.push(Choice {
                label: label.to_owned(),
                description: option
                    .get("description")
                    .and_then(Json::as_str)
                    .unwrap_or("")
                    .to_owned(),
            });
        }
    }
    let request = ApprovalRequest {
        call_id: id.to_owned(),
        tool: "request_input".into(),
        title: question
            .get("header")
            .and_then(Json::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(t!("agent-question"))
            .to_owned(),
        detail: text.to_owned(),
        choices,
        diff: vec![],
        edit: None,
        elicitation: None,
    };
    match respond(request) {
        Decision::Text(answer) if !answer.trim().is_empty() => (ToolStatus::Done, answer),
        Decision::Error(error) => (ToolStatus::Failed, error),
        _ => (ToolStatus::Denied, t!("agent-question-skipped").to_owned()),
    }
}

pub(super) fn runtime(
    params: &Json,
    ours: bool,
    emit: &dyn Fn(AgentEvent),
    respond: &dyn Fn(ApprovalRequest) -> Decision,
) -> Json {
    let mut answers = BTreeMap::new();
    if ours {
        for question in params
            .get("questions")
            .and_then(Json::as_array)
            .unwrap_or(&[])
        {
            if question.get("isSecret").and_then(Json::as_bool) == Some(true) {
                continue;
            }
            let Some(key) = question
                .get("id")
                .and_then(Json::as_str)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let id = format!("question-{}", NEXT_TICKET.fetch_add(1, Ordering::Relaxed));
            emit(AgentEvent::Started(ai::ToolCall {
                id: id.clone(),
                name: "request_user_input".into(),
                arguments: question.compact(),
            }));
            let (status, output) = ask(&id, question, respond);
            if status == ToolStatus::Done {
                answers.insert(
                    key.to_owned(),
                    Json::object([("answers", Json::Array(vec![Json::String(output.clone())]))]),
                );
            }
            emit(AgentEvent::Result {
                id,
                status,
                wire: ChatMessage::new("assistant", ""),
                output,
            });
        }
    }
    Json::object([("answers", Json::Object(answers))])
}

impl AgentChat {
    pub(super) fn restore_question_draft(&mut self) {
        if let Some(draft) = self.reply_draft.take() {
            self.input = draft;
        }
    }

    pub(crate) fn awaiting_reply(&self) -> bool {
        self.approval.as_ref().is_some_and(Approval::needs_text)
    }

    pub(crate) fn send_stops_turn(&self) -> bool {
        self.running()
            && !self.approval.as_ref().is_some_and(|approval| {
                approval
                    .elicitation
                    .as_ref()
                    .is_some_and(|request| request.form().is_some())
            })
            && (!self.awaiting_reply() || self.input.text().trim().is_empty())
    }
}

impl App {
    pub(in crate::app) fn choose_answer(&mut self, ticket: u64, index: usize) {
        let Some(approval) = self
            .agent
            .chat
            .approval
            .as_ref()
            .filter(|a| a.ticket == ticket)
        else {
            return;
        };
        if let Some(form) = approval
            .elicitation
            .as_ref()
            .and_then(|request| request.form())
        {
            if let Some(draft) = form.choose(index, self.agent.chat.input.text()) {
                self.set_form_input(&draft);
            }
            return;
        }
        if approval.tool != "request_input" {
            return;
        }
        let Some(choice) = approval.choices.get(index) else {
            return;
        };
        let reply = Decision::Text(choice.label.clone());
        self.agent.chat.approval = None;
        self.agent.chat.restore_question_draft();
        settle_approval(ticket, reply);
        self.request_redraw();
    }
}
