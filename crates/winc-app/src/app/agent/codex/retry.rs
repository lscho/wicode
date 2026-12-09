//! Before dispatching a GUI turn, persist its client message ID. On recovery,
//! inspect the server's latest turn before deciding whether to submit input.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone)]
pub(in crate::app::agent) enum Tracking {
    Start,
    Recover(Delivery),
}

#[derive(Debug, Clone)]
pub(crate) struct Tip {
    turn: Json,
    output: BTreeMap<String, (String, logs::Record)>,
}

impl Tip {
    pub(super) fn capture(
        mut turn: Json,
        tracking: Option<&Tracking>,
        store: Option<&checkpoint::Store>,
    ) -> Self {
        let mut output = BTreeMap::new();
        // A later turn may belong to another window. Keep local archives scoped
        // to the submission that Winc is actually recovering.
        if let Some(Tracking::Recover(delivery)) = tracking
            && delivery.matches(&turn)
            && matches!(get(&turn, "status"), "completed" | "failed" | "interrupted")
            && let Json::Object(fields) = &mut turn
            && let Some(Json::Array(items)) = fields.get_mut("items")
        {
            for item in items {
                let id = get(item, "id");
                if !id.is_empty()
                    && get(item, "type") == "commandExecution"
                    && let Some(log) = logs::snapshot(store, command_output(item))
                {
                    output.insert(id.to_owned(), log);
                    if let Json::Object(fields) = item {
                        fields.remove("aggregatedOutput");
                    }
                }
            }
        }
        Self { turn, output }
    }
}

pub(super) fn command_output(item: &Json) -> String {
    let text = get(item, "aggregatedOutput");
    match item.get("exitCode").and_then(Json::as_number) {
        Some(code) if text.is_empty() => format!("exit {}", code as i32),
        Some(code) => format!("{}\nexit {}", text.trim_end_matches('\n'), code as i32),
        None => text.to_owned(),
    }
}

#[derive(Debug)]
pub(crate) enum Submission {
    Start {
        client: String,
        input: Option<String>,
    },
    Finished,
}

#[derive(Debug, Clone)]
pub(in crate::app::agent) struct Delivery {
    client: String,
    base: Option<String>,
    pub(in crate::app::agent) turn: Option<String>,
    digest: String,
    continuation: bool,
}

#[derive(Debug, Clone)]
pub(in crate::app::agent) struct NativeRecovery {
    pub(in crate::app::agent) wire: usize,
    pub(in crate::app::agent) images: Vec<PathBuf>,
    pub(in crate::app::agent) sent: Option<Delivery>,
}

impl NativeRecovery {
    pub(in crate::app::agent) fn start_rejected(&mut self) {
        if self
            .sent
            .as_ref()
            .is_some_and(|d| !d.continuation && d.turn.is_none())
        {
            self.sent = None;
        }
    }

    pub(in crate::app::agent) fn encode(&self) -> Json {
        Json::object([
            ("wire", Json::Number(self.wire as f64)),
            (
                "images",
                Json::Array(
                    self.images
                        .iter()
                        .map(|p| s(&p.to_string_lossy()))
                        .collect(),
                ),
            ),
            (
                "sent",
                self.sent.as_ref().map_or(Json::Null, |d| {
                    Json::object([
                        ("client", s(&d.client)),
                        ("base", d.base.as_deref().map_or(Json::Null, s)),
                        ("turn", d.turn.as_deref().map_or(Json::Null, s)),
                        ("digest", s(&d.digest)),
                        ("continuation", Json::Bool(d.continuation)),
                    ])
                }),
            ),
        ])
    }

    pub(in crate::app::agent) fn decode(v: &Json) -> Option<Self> {
        let sent = match v.get("sent")? {
            Json::Null => None,
            d => Some(Delivery {
                client: d.get("client")?.as_str()?.into(),
                base: d.get("base")?.as_str().map(str::to_owned),
                turn: d.get("turn")?.as_str().map(str::to_owned),
                digest: d.get("digest")?.as_str()?.into(),
                continuation: d.get("continuation")?.as_bool()?,
            }),
        };
        Some(Self {
            wire: v.get("wire")?.as_number()? as usize,
            images: v
                .get("images")?
                .as_array()?
                .iter()
                .map(|p| Some(PathBuf::from(p.as_str()?)))
                .collect::<Option<_>>()?,
            sent,
        })
    }
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

impl Delivery {
    fn matches(&self, tip: &Json) -> bool {
        if self.turn.as_deref() == Some(get(tip, "id")) {
            return true;
        }
        if self.base.as_deref() == Some(get(tip, "id")) {
            return false;
        }
        let Some(user) = tip
            .get("items")
            .and_then(Json::as_array)
            .and_then(|items| items.iter().find(|i| get(i, "type") == "userMessage"))
        else {
            return false;
        };
        if let Some(client) = user.get("clientId").and_then(Json::as_str) {
            return client == self.client;
        }
        // Older recordings have no clientId. Match the actual submitted text
        // and require a different turn from the tip before this submission.
        user.get("content")
            .and_then(Json::as_array)
            .and_then(|v| v.iter().find(|v| get(v, "type") == "text"))
            .is_some_and(|v| digest(get(v, "text")) == self.digest)
    }
}

fn final_answer(items: &[Json]) -> bool {
    items
        .iter()
        .rev()
        .find(|v| !matches!(get(v, "type"), "reasoning" | "hookPrompt"))
        .is_some_and(|v| {
            get(v, "type") == "agentMessage"
                && get(v, "phase") != "commentary"
                && !get(v, "text").is_empty()
        })
}

#[test]
fn a_changed_or_still_running_native_turn_cannot_receive_retried_input() {
    let mut chat = AgentChat {
        codex: Some(Session::default()),
        ..Default::default()
    };
    chat.messages.push(Message {
        role: Role::User,
        text: "same question".into(),
    });
    chat.wire.push(ChatMessage::new("user", "same question"));
    let mut r = recovery::Recovery::new(1, String::new(), &[]);
    r.native = Some(NativeRecovery {
        wire: 0,
        images: vec![],
        sent: Some(Delivery {
            client: "this-client".into(),
            base: None,
            turn: Some("our-turn".into()),
            digest: digest("same question"),
            continuation: false,
        }),
    });
    chat.recovery = Some(r);
    let tip = |id, client, status| Tip {
        turn: Json::object([
            ("id", s(id)),
            ("status", s(status)),
            (
                "items",
                Json::Array(vec![Json::object([
                    ("type", s("userMessage")),
                    ("clientId", s(client)),
                    ("content", input("same question", &[])),
                ])]),
            ),
        ]),
        output: BTreeMap::new(),
    };
    assert!(
        chat.prepare_codex_submission(Some(&tip("other-turn", "other-client", "completed")))
            .is_err()
    );
    assert!(
        chat.prepare_codex_submission(Some(&tip("our-turn", "this-client", "inProgress")))
            .is_err()
    );
    assert!(chat.prepare_codex_submission(None).is_err());
    assert_eq!(chat.messages.len(), 1);
    assert_eq!(
        chat.recovery.unwrap().native.unwrap().sent.unwrap().client,
        "this-client"
    );
}

#[test]
fn recovered_native_output_is_archived_only_for_the_disconnected_submission() {
    let mut chat = AgentChat {
        codex: Some(Session::default()),
        ..Default::default()
    };
    let prompt = "Check the build";
    chat.messages.push(Message {
        role: Role::User,
        text: prompt.into(),
    });
    chat.wire.push(ChatMessage::new("user", prompt));
    chat.begin();
    let delivery = Delivery {
        client: "client".into(),
        base: None,
        turn: Some("ours".into()),
        digest: digest(prompt),
        continuation: false,
    };
    let mut r = recovery::Recovery::new(chat.turn_start, String::new(), &[]);
    r.native = Some(NativeRecovery {
        wire: 0,
        images: Vec::new(),
        sent: Some(delivery.clone()),
    });
    chat.recovery = Some(r);
    let tracking = Tracking::Recover(delivery);
    let store = chat.checkpoint_store().unwrap();
    let filler = "checking package\n".repeat(5_000);
    let text = format!("{filler}needle from disconnected command\n{filler}");
    let turn = |id| {
        Json::object([
            ("id", s(id)),
            ("status", s("completed")),
            (
                "items",
                Json::Array(vec![
                    Json::object([
                        ("type", s("commandExecution")),
                        ("id", s("command")),
                        ("command", s("cargo check")),
                        ("aggregatedOutput", s(&text)),
                        ("exitCode", Json::Number(0.0)),
                        ("status", s("completed")),
                    ]),
                    Json::object([
                        ("type", s("agentMessage")),
                        ("id", s("answer")),
                        ("text", s("Build checked.")),
                    ]),
                ]),
            ),
        ])
    };
    let other = Tip::capture(turn("other"), Some(&tracking), Some(&store));
    assert!(other.output.is_empty());
    assert!(chat.prepare_codex_submission(Some(&other)).is_err());
    let tip = Tip::capture(turn("ours"), Some(&tracking), Some(&store));
    assert!(
        !tip.turn
            .compact()
            .contains("needle from disconnected command")
    );
    assert!(matches!(
        chat.prepare_codex_submission(Some(&tip)).unwrap(),
        Submission::Finished
    ));
    let command = &chat.messages[1];
    assert!(
        command.text.len() < FILE_LIMIT
            && !command.text.contains("needle from disconnected command")
    );
    assert!(matches!(&command.role, Role::Tool(t) if t.status == ToolStatus::Done));
    let object = command.command_log().unwrap().object.as_ref().unwrap();
    assert_eq!(
        object.read(&store, &Cancel::default()).unwrap(),
        format!("{text}exit 0")
    );
}

impl AgentChat {
    pub(in crate::app::agent) fn prepare_codex_submission(
        &mut self,
        tip: Option<&Tip>,
    ) -> Result<Submission, String> {
        let unavailable = || t!("agent-retry-runtime-history").to_owned();
        let r = self.recovery.as_ref().ok_or_else(unavailable)?;
        let start = r.start;
        let native = r.native.as_ref().ok_or_else(unavailable)?;
        let original = self
            .wire
            .get(native.wire)
            .filter(|m| m.role == "user")
            .ok_or_else(unavailable)?
            .content
            .clone();
        let mut continuing = false;
        let mut include_original = false;
        let mut base = self.branches.last_codex.as_ref().map(|b| b.turn.clone());
        if let Some(sent) = &native.sent {
            base = tip.map(|t| get(&t.turn, "id").to_owned());
            if let Some(tip) = tip.filter(|t| sent.matches(&t.turn)) {
                let t = &tip.turn;
                let items = t
                    .get("items")
                    .and_then(Json::as_array)
                    .ok_or_else(unavailable)?;
                let status = get(t, "status");
                if status == "inProgress" {
                    return Err(t!("agent-retry-runtime-active").to_owned());
                }
                if !matches!(status, "completed" | "failed" | "interrupted") {
                    return Err(unavailable());
                }
                self.reconcile_codex_items(start, items, &tip.output);
                self.record_codex_boundary(get(t, "id").into());
                if status == "completed" && final_answer(items) {
                    return Ok(Submission::Finished);
                }
                continuing = true;
            } else if sent.turn.is_some() || base != sent.base {
                // A later turn can belong to another window. Never append the
                // original prompt or claim the later answer belongs to this one.
                return Err(unavailable());
            } else {
                continuing = sent.continuation
                    || self.messages[start..]
                        .iter()
                        .any(|m| matches!(m.role, Role::Tool(_)));
                include_original = continuing;
            }
        }
        let r = self.recovery.as_mut().unwrap();
        if let Some((offset, _)) = self.messages[start..].iter().enumerate().find(|(i, m)| {
            matches!(&m.role, Role::Tool(t) if matches!(t.status, ToolStatus::Running | ToolStatus::Interrupted | ToolStatus::Uncertain)
                && !matches!(t.call.name.as_str(), "web_search" | "compact_context" | "request_user_input"))
                && !r.effects.contains(&(start + i))
        }) {
            r.pending = Some(start + offset);
            return Err(t!("agent-retry-runtime-unknown").to_owned());
        }
        let input = continuing.then(|| {
            use std::fmt::Write;
            let mut text = String::from("Continue the interrupted request from its recorded results. Verify the current state of any partially completed operation before acting.\n");
            if include_original { let _ = writeln!(text, "\nOriginal request: {original}"); }
            // Native history is authoritative. Include local outcomes as well:
            // some servers omit the failed turn's items from the next model request.
            for m in &self.messages[start..] {
                match &m.role {
                    Role::Tool(t) => { let _ = writeln!(text, "\nRecorded {} ({:?}): {}\n{}", t.call.name, t.status, t.call.arguments, m.text); }
                    Role::User | Role::UserWithImages(_) => { let _ = writeln!(text, "\nUser update: {}", m.text); }
                    _ => {}
                }
            }
            truncate(&text)
        });
        let client = sessions::new_id();
        r.native.as_mut().unwrap().sent = Some(Delivery {
            client: client.clone(),
            base,
            turn: None,
            digest: digest(input.as_deref().unwrap_or(&original)),
            continuation: continuing,
        });
        Ok(Submission::Start { client, input })
    }

    fn reconcile_codex_items(
        &mut self,
        start: usize,
        items: &[Json],
        output: &BTreeMap<String, (String, logs::Record)>,
    ) {
        // Apply persisted native outputs that arrived after Winc disconnected.
        // Only touch the current turn and leave locally verified results intact.
        let mut known = BTreeMap::new();
        let mut assistant_cursor = start;
        let store = self.object_store();
        for item in items {
            let events = std::cell::RefCell::new(Vec::new());
            item_event(
                item,
                false,
                &mut known,
                &|e| events.borrow_mut().push(e),
                store.as_ref(),
            );
            for event in events.into_inner() {
                match &event {
                    AgentEvent::Result { id, .. }
                    | AgentEvent::CommandResult(logs::CommandResult { id, .. })
                        if let Some((preview, record)) = output.get(id)
                            && let Some(message) = self.running_tool(id)
                            && let Role::Tool(tool) = &mut message.role
                            && tool.history.log.as_ref().is_none_or(|current| {
                                current.stored_bytes() < record.stored_bytes()
                            }) =>
                    {
                        message.text = preview.clone();
                        tool.history.log = Some(Arc::new(record.clone()));
                    }
                    AgentEvent::Started(call) | AgentEvent::McpStarted(call, _) => {
                        if let Some(i) = self.messages[start..]
                            .iter()
                            .rposition(|m| matches!(&m.role, Role::Tool(t) if t.call.id == call.id))
                        {
                            let i = start + i;
                            if self
                                .recovery
                                .as_ref()
                                .is_some_and(|r| r.effects.contains(&i))
                            {
                                continue;
                            }
                            if let Role::Tool(t) = &mut self.messages[i].role {
                                t.status = ToolStatus::Running;
                                if let AgentEvent::McpStarted(_, label) = &event {
                                    t.history.mcp = Some(label.clone());
                                }
                            }
                            self.layout.content_changed(i);
                            continue;
                        }
                    }
                    AgentEvent::Answer(answer) => {
                        let from = assistant_cursor.min(self.messages.len());
                        if let Some(i) = self.messages[from..].iter().position(|m| {
                            m.role == Role::Assistant && m.text == answer.content
                                || m.role == Role::Partial
                                    && !m.text.is_empty()
                                    && answer.content.starts_with(&m.text)
                        }) {
                            let i = from + i;
                            if self.messages[i].role == Role::Partial {
                                self.messages[i] = Message {
                                    role: Role::Assistant,
                                    text: visible_text(&answer.content, false),
                                };
                                self.wire.push(answer.clone());
                                self.layout.content_changed(i);
                            }
                            assistant_cursor = i + 1;
                            continue;
                        }
                        assistant_cursor = self.messages.len() + 1;
                    }
                    _ => {}
                }
                self.update(event);
            }
        }
        self.invalidate_recovered_history();
    }
}
