//! Stateless Gemini Interactions. Keep signed steps in provider order across tool calls.
use super::*;

fn text(value: &str) -> Json {
    Json::String(value.into())
}

fn field<'a>(value: &'a Json, key: &str) -> &'a str {
    value.get(key).and_then(Json::as_str).unwrap_or_default()
}

pub(super) fn request(
    endpoint: &Endpoint,
    messages: &[ChatMessage],
    tools: &[ToolDef],
    stream: bool,
) -> Json {
    let mut input = Vec::new();
    let mut system = Vec::new();
    let mut names = BTreeMap::new();
    for message in messages {
        for call in &message.calls {
            names.insert(call.id.as_str(), call.name.as_str());
        }
        match message.role {
            "system" => system.push(message.content.as_str()),
            "tool" => {
                let id = message.tool_call_id.as_deref().unwrap_or_default();
                input.push(Json::object([
                    ("type", text("function_result")),
                    ("call_id", text(id)),
                    ("name", text(names.get(id).copied().unwrap_or_default())),
                    (
                        "result",
                        Json::Array(vec![Json::object([
                            ("type", text("text")),
                            ("text", text(&message.content)),
                        ])]),
                    ),
                ]));
            }
            "assistant"
                if message.replay_protocol == AiProtocol::Interactions
                    && !message.response_items.is_empty() =>
            {
                input.extend(
                    message
                        .response_items
                        .iter()
                        .filter_map(|item| Json::parse(item)),
                );
            }
            role => {
                if !message.content.is_empty() || !message.images.is_empty() {
                    let kind = if role == "assistant" {
                        "model_output"
                    } else {
                        "user_input"
                    };
                    input.push(Json::object([
                        ("type", text(kind)),
                        (
                            "content",
                            Json::Array(message_parts(message, AiProtocol::Interactions)),
                        ),
                    ]));
                }
                input.extend(message.calls.iter().map(|call| {
                    Json::object([
                        ("type", text("function_call")),
                        ("id", text(&call.id)),
                        ("name", text(&call.name)),
                        ("arguments", tool_input(&call.arguments)),
                    ])
                }));
            }
        }
    }
    let mut fields = vec![
        ("model", text(&endpoint.model)),
        ("input", Json::Array(input)),
        ("store", Json::Bool(false)),
    ];
    if !system.is_empty() {
        fields.push(("system_instruction", text(&system.join("\n\n"))));
    }
    if !tools.is_empty() {
        fields.push((
            "tools",
            Json::Array(
                tools
                    .iter()
                    .map(|tool| {
                        Json::object([
                            ("type", text("function")),
                            ("name", text(&tool.name)),
                            ("description", text(&tool.description)),
                            ("parameters", tool.schema.clone()),
                        ])
                    })
                    .collect(),
            ),
        ));
    }
    fields.extend(thinking_fields(endpoint));
    if stream {
        fields.push(("stream", Json::Bool(true)));
    }
    Json::object(fields)
}

fn from_steps(steps: &[Json], tokens: Option<usize>) -> Result<Reply, AiError> {
    let mut reply = Reply {
        tokens,
        ..Reply::default()
    };
    for step in steps {
        match field(step, "type") {
            "function_call" => reply.calls.push(ToolCall {
                id: field(step, "id").into(),
                name: field(step, "name").into(),
                arguments: step
                    .get("arguments")
                    .map_or_else(|| "{}".into(), Json::compact),
            }),
            "model_output" => {
                for part in items(step, "content", "text") {
                    reply.text.push_str(field(part, "text"));
                }
            }
            "user_input" => continue,
            _ => {}
        }
        reply.response_items.push(step.compact());
    }
    if reply.text.is_empty() && reply.calls.is_empty() {
        return Err(AiError::Empty);
    }
    Ok(reply)
}

pub(super) fn complete(value: &Json) -> Result<Reply, AiError> {
    let tokens = value
        .get("usage")
        .and_then(|v| v.get("total_tokens"))
        .and_then(Json::as_number)
        .map(|v| v as usize);
    if let Some(steps) = value.get("steps").and_then(Json::as_array) {
        return from_steps(steps, tokens);
    }
    let content = reply_text(AiProtocol::Interactions, value).ok_or(AiError::Empty)?;
    Ok(Reply {
        text: content,
        tokens,
        ..Reply::default()
    })
}

struct Step {
    fields: BTreeMap<String, Json>,
    content: String,
    arguments: String,
}

#[derive(Default)]
pub(super) struct Stream {
    steps: BTreeMap<usize, Step>,
    complete: bool,
}

impl Stream {
    pub(super) fn event(&mut self, json: &Json, emit: &dyn Fn(&str)) {
        let index = json.get("index").and_then(Json::as_number).unwrap_or(0.0) as usize;
        match field(json, "event_type") {
            "step.start" => {
                if let Some(fields) = json.get("step").and_then(Json::as_object) {
                    self.steps.insert(
                        index,
                        Step {
                            fields: fields.clone(),
                            content: String::new(),
                            arguments: String::new(),
                        },
                    );
                }
            }
            "step.delta" => {
                if let (Some(step), Some(delta)) = (self.steps.get_mut(&index), json.get("delta")) {
                    match field(delta, "type") {
                        "text" => {
                            let part = field(delta, "text");
                            step.content.push_str(part);
                            emit(part);
                        }
                        "arguments_delta" => step.arguments.push_str(field(delta, "arguments")),
                        "thought_signature" => {
                            step.fields
                                .insert("signature".into(), text(field(delta, "signature")));
                        }
                        "thought_summary" => {
                            if let Some(part) = delta.get("content") {
                                let summary = step
                                    .fields
                                    .entry("summary".into())
                                    .or_insert_with(|| Json::Array(Vec::new()));
                                if let Json::Array(parts) = summary {
                                    parts.push(part.clone());
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            "interaction.completed" | "interaction.requires_action" => self.complete = true,
            _ => {}
        }
    }

    pub(super) fn reply(&mut self, tokens: Option<usize>) -> Result<Reply, AiError> {
        if !self.complete {
            return Err(AiError::Incomplete);
        }
        let mut result = Vec::new();
        for mut step in std::mem::take(&mut self.steps).into_values() {
            if !step.content.is_empty() {
                step.fields.insert(
                    "content".into(),
                    Json::Array(vec![Json::object([
                        ("type", text("text")),
                        ("text", Json::String(step.content)),
                    ])]),
                );
            }
            if !step.arguments.is_empty() {
                let arguments =
                    Json::parse(&step.arguments).ok_or(AiError::Send(SendError::Invalid))?;
                step.fields.insert("arguments".into(), arguments);
            }
            result.push(Json::Object(step.fields));
        }
        from_steps(&result, tokens)
    }
}
