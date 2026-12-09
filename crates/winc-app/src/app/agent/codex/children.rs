//! Links from native collaboration activity to the saved child transcript.
use super::*;
use std::fmt::Write as _;

#[cfg(all(test, unix))]
mod tests;

pub(in crate::app::agent) const LINK: &str = "winc-child:";
const MAX_LINKS: usize = 32;
const RECENT_TURNS: f64 = 12.0;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Link {
    pub(in crate::app::agent) thread: String,
    name: String,
    status: String,
    pub(in crate::app::agent) note: String,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn one_line(text: &str) -> String {
    let line: String = text
        .split_whitespace()
        .flat_map(|word| word.chars().chain(std::iter::once(' ')))
        .take(160)
        .collect();
    line.trim_end().to_owned()
}

fn status_label(status: &str) -> &'static str {
    match status {
        "pendingInit" => t!("agent-child-pending"),
        "started" | "running" | "inProgress" => t!("agent-tool-running"),
        "completed" => t!("agent-tool-done"),
        "failed" | "errored" => t!("agent-tool-failed"),
        "interrupted" | "shutdown" => t!("agent-tool-stopped"),
        "notFound" => t!("agent-child-missing"),
        _ => t!("agent-child-status-unknown"),
    }
}

impl Link {
    pub(in crate::app::agent) fn from_item(item: &Json) -> Vec<Self> {
        match get(item, "type") {
            "subAgentActivity" => Self::new(
                get(item, "agentThreadId"),
                get(item, "agentPath"),
                get(item, "kind"),
                "",
            )
            .into_iter()
            .collect(),
            "collabAgentToolCall" => {
                let mut seen = BTreeSet::new();
                item.get("receiverThreadIds")
                    .and_then(Json::as_array)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Json::as_str)
                    .filter(|id| *id != get(item, "senderThreadId") && seen.insert(*id))
                    .filter_map(|id| {
                        let state = item.get("agentsStates").and_then(|states| states.get(id));
                        Self::new(
                            id,
                            "",
                            state.map_or("", |s| get(s, "status")),
                            state.map_or("", |s| get(s, "message")),
                        )
                    })
                    .take(MAX_LINKS)
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn new(thread: &str, name: &str, status: &str, note: &str) -> Option<Self> {
        valid_id(thread).then(|| Self {
            thread: thread.to_owned(),
            name: one_line(name),
            status: status.chars().take(32).collect(),
            note: one_line(note),
        })
    }

    pub(in crate::app::agent) fn encode(&self) -> Json {
        Json::object([
            ("thread", s(&self.thread)),
            ("name", s(&self.name)),
            ("status", s(&self.status)),
            ("note", s(&self.note)),
        ])
    }

    pub(in crate::app::agent) fn decode(value: &Json) -> Vec<Self> {
        value
            .as_array()
            .unwrap_or_default()
            .iter()
            .take(MAX_LINKS)
            .filter_map(|value| {
                Self::new(
                    get(value, "thread"),
                    get(value, "name"),
                    get(value, "status"),
                    get(value, "note"),
                )
            })
            .collect()
    }

    pub(in crate::app::agent) fn for_message(message: &Message) -> std::borrow::Cow<'_, [Self]> {
        let Role::Tool(tool) = &message.role else {
            return (&[][..]).into();
        };
        if !tool.history.children.is_empty() {
            return tool.history.children.as_slice().into();
        }
        if !matches!(
            tool.call.name.as_str(),
            "collabAgentToolCall" | "subAgentActivity"
        ) {
            return (&[][..]).into();
        }
        // Earlier history stored the app-server item as the arguments or result.
        for candidate in [&message.text, &tool.call.arguments] {
            if let Some(item) = Json::parse(candidate) {
                let links = Self::from_item(&item);
                if !links.is_empty() {
                    return links.into();
                }
            }
        }
        (&[][..]).into()
    }

    pub(in crate::app::agent) fn label(&self, index: usize) -> String {
        let name = if self.name.is_empty() {
            t!("agent-child-number", index = index + 1)
        } else {
            self.name.clone()
        };
        format!("{name} · {}", status_label(&self.status))
    }
}

pub(in crate::app) type Preview = (String, String);

#[derive(Debug)]
pub(in crate::app::agent) struct Load {
    id: u64,
    session: String,
    parent: String,
    cancel: Cancel,
}

impl Drop for Load {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl App {
    pub(in crate::app::agent) fn open_agent_child(&mut self, child: &str) {
        let chat = &self.agent.chat;
        let parent = chat.codex.as_ref().and_then(|s| s.thread.clone());
        let known = valid_id(child)
            && chat.messages.iter().rev().any(|message| {
                Link::for_message(message)
                    .iter()
                    .any(|link| link.thread == child)
            });
        let (Some(parent), Some(root), true) =
            (parent, self.agent_root().map(Path::to_owned), known)
        else {
            self.notify(
                crate::app::NoticeKind::Warning,
                t!("agent-child-invalid").to_owned(),
            );
            return;
        };
        let id = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let session = chat.session_id().to_owned();
        let cancel = Cancel::default();
        self.agent.child_load = Some(Load {
            id,
            session,
            parent: parent.clone(),
            cancel: cancel.clone(),
        });
        let shell = self.format.formatter.shell().clone();
        let child = child.to_owned();
        if let Some(proxy) = self.link.proxy.clone() {
            self.notify(
                crate::app::NoticeKind::Info,
                t!("agent-child-loading").to_owned(),
            );
            if let Err(error) = std::thread::Builder::new()
                .name("winc-agent-child".into())
                .spawn(move || {
                    let result = read(&root, &shell, &parent, &child, &cancel);
                    let _ = proxy.send_event(UserEvent::AgentChildReady(id, result));
                })
            {
                self.agent_child_ready(id, Err(error.to_string()));
            }
        } else {
            let result = read(&root, &shell, &parent, &child, &cancel);
            self.agent_child_ready(id, result);
        }
    }

    pub(in crate::app) fn agent_child_ready(&mut self, id: u64, result: Result<Preview, String>) {
        if self
            .agent
            .child_load
            .as_ref()
            .is_none_or(|load| load.id != id)
        {
            return;
        }
        let request = self.agent.child_load.take().unwrap();
        let chat = &self.agent.chat;
        if request.session != chat.session_id()
            || chat.codex.as_ref().and_then(|s| s.thread.as_deref()) != Some(&request.parent)
        {
            return;
        }
        match result {
            Ok((title, content)) => self.show_agent_detail(&title, &content, "child-agent.txt"),
            Err(error) => self.notify(crate::app::NoticeKind::Warning, error),
        }
    }
}

pub(in crate::app::agent) fn read(
    root: &Path,
    shell: &Shell,
    parent: &str,
    child: &str,
    cancel: &Cancel,
) -> Result<Preview, String> {
    let mut command = server_command(root, shell, false)?;
    exchange(&mut command, parent, child, cancel)
}

fn exchange(
    command: &mut std::process::Command,
    parent: &str,
    child: &str,
    cancel: &Cancel,
) -> Result<Preview, String> {
    let invalid = || t!("agent-child-invalid").to_owned();
    let mut rpc = Connection::start(command, cancel)?;
    let deadline = Instant::now() + Duration::from_secs(20);
    rpc.initialize(false)?;
    wait(&rpc, 1, deadline, cancel)?;
    rpc.send(Json::object([("method", s("initialized"))]))?;
    rpc.request(
        2,
        "thread/read",
        Json::object([("threadId", s(child)), ("includeTurns", Json::Bool(false))]),
    )?;
    let metadata = wait(&rpc, 2, deadline, cancel)?;
    let thread = metadata.get("thread").ok_or_else(invalid)?;
    let actual_parent = thread
        .get("parentThreadId")
        .and_then(Json::as_str)
        .or_else(|| {
            thread
                .get("source")?
                .get("subAgent")?
                .get("thread_spawn")?
                .get("parent_thread_id")?
                .as_str()
        });
    if get(thread, "id") != child || actual_parent != Some(parent) {
        return Err(invalid());
    }
    rpc.request(
        3,
        "thread/turns/list",
        Json::object([
            ("threadId", s(child)),
            ("itemsView", s("full")),
            ("sortDirection", s("desc")),
            ("limit", Json::Number(RECENT_TURNS)),
        ]),
    )?;
    let page = wait(&rpc, 3, deadline, cancel)?;
    let turns = page
        .get("data")
        .and_then(Json::as_array)
        .ok_or_else(invalid)?;
    let name = [
        get(thread, "agentNickname"),
        get(thread, "name"),
        get(thread, "agentRole"),
    ]
    .into_iter()
    .find(|name| !name.trim().is_empty())
    .unwrap_or(child);
    let title = format!("{} · {}", t!("agent-subagent"), one_line(name));
    let mut text = String::new();
    if let Some(turn) = turns.first() {
        let _ = writeln!(text, "{}\n", status_label(get(turn, "status")));
    }
    if page.get("nextCursor").and_then(Json::as_str).is_some() {
        let _ = writeln!(text, "{}\n", t!("agent-child-recent"));
    }
    for turn in turns.iter().rev() {
        for item in turn
            .get("items")
            .and_then(Json::as_array)
            .unwrap_or_default()
        {
            let (heading, body) = match get(item, "type") {
                "userMessage" => (
                    t!("agent-role-user"),
                    item.get("content")
                        .and_then(Json::as_array)
                        .unwrap_or_default()
                        .iter()
                        .filter(|i| get(i, "type") == "text")
                        .map(|i| get(i, "text"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
                "agentMessage" => (t!("agent-subagent"), get(item, "text").to_owned()),
                "plan" => (t!("agent-plan-action"), get(item, "text").to_owned()),
                "commandExecution" => (
                    t!("agent-run"),
                    format!(
                        "{}\n{}",
                        get(item, "command"),
                        get(item, "aggregatedOutput")
                    ),
                ),
                _ => continue,
            };
            if !body.trim().is_empty() {
                let _ = writeln!(text, "{heading}\n{}\n", truncate(&body));
            }
            if text.len() >= FILE_LIMIT {
                return Ok((title, truncate(&text)));
            }
        }
    }
    if text.trim().is_empty() {
        text = t!("agent-child-no-history").to_owned();
    }
    Ok((title, text))
}

fn wait(rpc: &Connection, id: u32, deadline: Instant, cancel: &Cancel) -> Result<Json, String> {
    while !cancel.is_cancelled() && Instant::now() < deadline {
        let Some(response) = rpc.poll()? else {
            continue;
        };
        if response.get("id").and_then(Json::as_number) != Some(f64::from(id))
            || response.get("method").is_some()
        {
            continue;
        }
        if let Some(error) = response.get("error") {
            let message = get(error, "message");
            return Err(if message.is_empty() {
                t!("agent-child-unavailable").to_owned()
            } else {
                truncate(message)
            });
        }
        return response
            .get("result")
            .cloned()
            .ok_or_else(|| t!("agent-child-unavailable").to_owned());
    }
    Err(t!("agent-child-unavailable").to_owned())
}
