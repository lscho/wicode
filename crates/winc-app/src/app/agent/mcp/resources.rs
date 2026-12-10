//! MCP resources are read through the configured server. The saved text can be
//! opened in the editor or selected as context for a later message.
use super::*;
use crate::app::agent::history::output;
use crate::app::agent::{Message, Role};
use winc_preview::markdown::{self, Block};

mod subscription;
mod template;
#[cfg(test)]
mod tests;

pub(crate) const LIST: &str = "mcp_list_resources";
pub(crate) const READ: &str = "mcp_read_resource";
pub(crate) const WATCH: &str = "mcp_watch_resource";
pub(crate) const FOLLOW: &str = "mcp_follow_resource";
pub(crate) const LINK: &str = "winc-mcp-resource:";
pub(in crate::app::agent) const MENTION: &str = "mcp-resource:";
const ACTIVITY_PREFIX: &str = "resource-";
pub(super) const MAX_ROWS: usize = 48;
const MAX_OUTPUT: usize = FILE_LIMIT - 1024;

#[derive(Clone)]
pub(in crate::app::agent) enum Action {
    List(Option<String>),
    Read {
        server: String,
        uri: String,
        mode: ReadMode,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app::agent) enum ReadMode {
    Once,
    Next,
    Follow,
}

pub(in crate::app::agent) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn valid_uri(uri: &str, template: bool) -> bool {
    uri.len() <= 2048
        && !uri.is_empty()
        && !uri.chars().any(|c| c.is_whitespace() || c.is_control())
        && if template && uri.contains('{') {
            true
        } else {
            !uri.contains(['{', '}'])
                && uri.split_once(':').is_some_and(|(scheme, rest)| {
                    !rest.is_empty()
                        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                        && scheme
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
                })
        }
}

impl Action {
    pub(in crate::app::agent) fn parse(args: &str) -> Option<Result<Self, String>> {
        let args = args.trim_start();
        let mut words = args.split_whitespace();
        let verb = words.next()?;
        let command = match verb {
            "resources" => {
                let server = words.next();
                (words.next().is_none() && server.is_none_or(valid_name))
                    .then(|| Self::List(server.map(str::to_owned)))
            }
            "read" | "watch" | "follow" => {
                let server = words.next().filter(|name| valid_name(name));
                let uri = words.next().filter(|uri| valid_uri(uri, false));
                match (server, uri, words.next()) {
                    (Some(server), Some(uri), None) => Some(Self::Read {
                        server: server.into(),
                        uri: uri.into(),
                        mode: match verb {
                            "watch" => ReadMode::Next,
                            "follow" => ReadMode::Follow,
                            _ => ReadMode::Once,
                        },
                    }),
                    _ => None,
                }
            }
            "template" => return Some(Self::expand_command(args["template".len()..].trim())),
            _ => return None,
        };
        Some(command.ok_or_else(|| t!("agent-mcp-resource-help").to_owned()))
    }

    fn expand_command(args: &str) -> Result<Self, String> {
        let invalid = || t!("agent-mcp-template-help").to_owned();
        let (server, rest) = args.split_once(char::is_whitespace).ok_or_else(invalid)?;
        let (address, input) = rest
            .trim_start()
            .split_once(char::is_whitespace)
            .ok_or_else(invalid)?;
        if !valid_name(server) {
            return Err(invalid());
        }
        Ok(Self::Read {
            server: server.to_owned(),
            uri: template::expand(address, input.trim())?,
            mode: ReadMode::Once,
        })
    }

    fn server(&self) -> Option<&str> {
        match self {
            Self::List(server) => server.as_deref(),
            Self::Read { server, .. } => Some(server),
        }
    }
}

#[derive(Default)]
struct Saved {
    items: Vec<Json>,
    bytes: usize,
    partial: bool,
    media: media::Media,
}

impl Saved {
    fn push(&mut self, entry: Json) {
        let size = entry.compact().len() + 1;
        if self.bytes + size > MAX_OUTPUT || self.items.len() == MAX_ROWS {
            self.partial = true;
            return;
        }
        self.bytes += size;
        self.items.push(entry);
    }

    fn encode(self) -> String {
        Json::object([
            ("items", Json::Array(self.items)),
            ("partial", Json::Bool(self.partial)),
        ])
        .compact()
    }
}

fn bounded(value: &str, limit: usize) -> &str {
    let mut end = limit.min(value.len());
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

fn field<'a>(value: &'a Json, key: &str) -> &'a str {
    value.get(key).and_then(Json::as_str).unwrap_or_default()
}

fn list(server: &mut client::Client, cancel: &Cancel) -> Result<Saved, transport::Error> {
    let mut saved = Saved::default();
    if !server.supports_resources {
        return Ok(saved);
    }
    for (method, key, uri_key, template) in [
        ("resources/list", "resources", "uri", false),
        (
            "resources/templates/list",
            "resourceTemplates",
            "uriTemplate",
            true,
        ),
    ] {
        let mut cursor = None;
        let mut seen = BTreeSet::new();
        let mut addresses = BTreeSet::new();
        for _ in 0..MAX_PAGES {
            let params = cursor.take().map_or_else(
                || Json::Object(Default::default()),
                |cursor| Json::object([("cursor", cursor)]),
            );
            let page = match server.request(method, params, cancel, &|_| {}) {
                Err(transport::Error::Rpc(-32601, _)) if seen.is_empty() => break,
                other => other?,
            };
            let items = page
                .get(key)
                .and_then(Json::as_array)
                .ok_or(transport::Error::Invalid)?;
            for item in items {
                let uri = field(item, uri_key);
                if !valid_uri(uri, template)
                    || !addresses.insert(uri.to_owned())
                    || server.redact(uri.to_owned()) != uri
                {
                    continue;
                }
                let title = [field(item, "title"), field(item, "name"), uri]
                    .into_iter()
                    .find(|title| !title.trim().is_empty())
                    .unwrap_or(uri);
                let title = server.redact(title.to_owned());
                let description = server.redact(field(item, "description").to_owned());
                saved.push(Json::object([
                    ("uri", text(uri)),
                    ("title", text(bounded(&title, 192))),
                    ("description", text(bounded(&description, 384))),
                    ("template", Json::Bool(template)),
                    (
                        "subscribe",
                        Json::Bool(!template && server.supports_subscriptions),
                    ),
                ]));
            }
            cursor = page
                .get("nextCursor")
                .filter(|value| value.as_str().is_some_and(|s| !s.is_empty()))
                .cloned();
            let Some(next) = &cursor else { break };
            if !seen.insert(next.compact()) {
                return Err(transport::Error::Invalid);
            }
            if saved.items.len() == MAX_ROWS {
                break;
            }
        }
        saved.partial |= cursor.is_some();
    }
    Ok(saved)
}

fn read(
    server: &mut client::Client,
    uri: &str,
    cancel: &Cancel,
    interaction: &mut elicitation::Exchange<'_>,
    store: Option<&checkpoint::Store>,
) -> Result<Saved, transport::Error> {
    if !server.supports_resources {
        return Err(transport::Error::Rpc(
            -32601,
            t!("agent-mcp-resource-unsupported").to_owned(),
        ));
    }
    let reply = server.request_with(
        "resources/read",
        Json::object([("uri", text(uri))]),
        cancel,
        &|_| {},
        Some(interaction),
    )?;
    let contents = reply
        .get("contents")
        .and_then(Json::as_array)
        .ok_or(transport::Error::Invalid)?;
    let mut saved = Saved::default();
    let mut payloads = Vec::new();
    for resource in contents {
        let uri = server.redact(field(resource, "uri").to_owned());
        if uri.is_empty() {
            return Err(transport::Error::Invalid);
        }
        let mime = server.redact(field(resource, "mimeType").to_owned());
        let contents = if let Some(value) = resource.get("text").and_then(Json::as_str) {
            let value = server.redact(value.to_owned());
            let preview = bounded(&value, 9 << 10);
            saved.partial |= preview.len() < value.len();
            text(preview)
        } else if resource.get("blob").and_then(Json::as_str).is_some() {
            Json::Null
        } else {
            return Err(transport::Error::Invalid);
        };
        let index = saved.items.len();
        saved.push(Json::object([
            ("uri", text(bounded(&uri, 2048))),
            ("mimeType", text(bounded(&mime, 160))),
            ("text", contents),
        ]));
        if saved.items.len() > index
            && let Some(mut payload) = media::Payload::from_resource(resource)
        {
            payload.resource = Some(index);
            payloads.push(payload);
        }
    }
    saved.media = media::Media::capture(store, payloads.into_iter(), |bytes| {
        server.contains_secret(bytes)
    });
    Ok(saved)
}

#[allow(
    clippy::too_many_arguments,
    reason = "Explicit resource reads share the current turn's approval channel"
)]
pub(super) fn run(
    plan: &Plan,
    action: &Action,
    root: Option<&Path>,
    scope: permissions::Scope,
    shell: &Shell,
    cancel: &Cancel,
    emit: &impl Fn(AgentEvent),
    ask: &impl Fn(ApprovalRequest) -> Decision,
    store: Option<&checkpoint::Store>,
) -> Result<(), String> {
    if scope.read_only() {
        return Err(scope.blocked_reason().to_owned());
    }
    let root = root.ok_or(t!("agent-workspace-needed"))?;
    let servers: Vec<_> = match action.server() {
        Some(name) => {
            let server = plan
                .specs
                .iter()
                .find(|s| s.name == name)
                .ok_or(t!("agent-mcp-server-unknown"))?;
            match server.scope {
                Availability::Available => vec![server],
                Availability::Disabled => return Err(t!("agent-mcp-disabled").to_owned()),
                Availability::OtherProject => {
                    return Err(t!("agent-mcp-unavailable-project").to_owned());
                }
            }
        }
        None => plan.candidates().collect(),
    };
    if servers.is_empty() {
        emit(AgentEvent::McpInventory(
            t!("agent-mcp-resource-no-servers").to_owned(),
        ));
    }
    let mut failure = None;
    for server in servers {
        if cancel.is_cancelled() {
            break;
        }
        let id = format!("{ACTIVITY_PREFIX}{}", sessions::new_id());
        let (name, parameters) = match action {
            Action::List(_) => (LIST, Json::object([("tool", text(&server.name))])),
            Action::Read { uri, mode, .. } => (
                match mode {
                    ReadMode::Once => READ,
                    ReadMode::Next => WATCH,
                    ReadMode::Follow => FOLLOW,
                },
                Json::object([("tool", text(&server.name)), ("uri", text(uri))]),
            ),
        };
        emit(AgentEvent::Started(ai::ToolCall {
            id: id.clone(),
            name: name.into(),
            arguments: parameters.compact(),
        }));
        let result = if let Action::Read {
            uri,
            mode: ReadMode::Follow,
            ..
        } = action
        {
            subscription::Subscription {
                server,
                root,
                shell,
                cancel,
                emit,
                ask,
                store,
            }
            .run(uri, &id)
        } else {
            auth::connect(server, root, shell, cancel).and_then(|mut wire| {
                auth::check_binding(server, wire.binding.as_deref())?;
                match action {
                    Action::List(_) => list(&mut wire.client, cancel),
                    Action::Read { uri, mode, .. } => {
                        if *mode == ReadMode::Next {
                            wire.client.wait_for_resource(uri, cancel, &|status| {
                                emit(AgentEvent::Log(id.clone(), status.to_owned()));
                            })?;
                            auth::check_binding(server, wire.binding.as_deref())?;
                        }
                        let mut interaction = elicitation::Exchange::new(&server.name, ask, emit)
                            .bound(server, wire.binding.as_deref());
                        read(&mut wire.client, uri, cancel, &mut interaction, store)
                    }
                }
            })
        };
        let (status, output) = match result {
            Ok(mut output) => {
                std::mem::take(&mut output.media).emit(&id, emit);
                (ToolStatus::Done, output.encode())
            }
            Err(_) if cancel.is_cancelled() => (ToolStatus::Interrupted, String::new()),
            Err(error) => {
                let error = error.to_string();
                failure.get_or_insert_with(|| error.clone());
                (ToolStatus::Failed, error)
            }
        };
        emit(AgentEvent::Result {
            id,
            status,
            wire: ChatMessage::new("assistant", ""),
            output,
        });
    }
    if action.server().is_some()
        && let Some(error) = failure
    {
        return Err(error);
    }
    Ok(())
}

fn items(data: &Json) -> Option<&[Json]> {
    data.get("items")?.as_array()
}

fn resource_text(data: &Json) -> Option<String> {
    let chunks = items(data)?
        .iter()
        .filter_map(|entry| {
            let text = entry.get("text")?.as_str()?;
            Some(format!("{}\n{text}", field(entry, "uri")))
        })
        .collect::<Vec<_>>();
    (!chunks.is_empty()).then(|| {
        let mut snapshot = chunks.join("\n\n");
        if data.get("partial").and_then(Json::as_bool) == Some(true) {
            snapshot.push_str("\n\n");
            snapshot.push_str(t!("agent-mcp-resource-partial"));
        }
        snapshot
    })
}

pub(in crate::app::agent) fn cli_output(id: &str, value: &str) -> Option<String> {
    id.strip_prefix(ACTIVITY_PREFIX)?;
    let data = Json::parse(value)?;
    Some(resource_text(&data).unwrap_or_else(|| data.write(0)))
}

pub(in crate::app::agent) fn blocks(tool: &Activity, value: &str) -> Option<Vec<Block>> {
    if tool.call.name == FOLLOW {
        let mut blocks = Vec::new();
        if !value.is_empty() {
            blocks.push(super::super::history::literal(value));
        }
        if matches!(tool.status, ToolStatus::Interrupted | ToolStatus::Failed) {
            let label = t!("agent-mcp-follow-resume");
            blocks.extend(
                markdown::parse(&format!("[{label}]({LINK}{}/follow)", tool.call.id)).blocks,
            );
        }
        return Some(blocks);
    }
    let data = Json::parse(value)?;
    let items = items(&data)?;
    let mut blocks = Vec::new();
    if items.is_empty() {
        blocks.extend(markdown::parse(t!("agent-mcp-resource-empty")).blocks);
    }
    let id = &tool.call.id;
    if tool.call.name == LIST {
        for (i, item) in items.iter().enumerate() {
            let title = review::plain(field(item, "title"));
            let detail = review::plain(field(item, "description"));
            let uri = field(item, "uri");
            let address = if uri.contains('`') {
                review::plain(uri)
            } else {
                format!("`{uri}`")
            };
            let mut line = if item.get("template").and_then(Json::as_bool) == Some(true) {
                let label = if template::parameters(uri).is_some() {
                    format!(
                        "[{}]({LINK}{id}/template/{i})",
                        t!("agent-mcp-template-fill")
                    )
                } else {
                    t!("agent-mcp-resource-template").to_owned()
                };
                format!(
                    "**{title}** · {label} · [{}]({LINK}{id}/copy/{i})",
                    t!("agent-mcp-resource-copy-uri"),
                )
            } else {
                format!("[{title}]({LINK}{id}/read/{i})")
            };
            if item.get("subscribe").and_then(Json::as_bool) == Some(true) {
                use std::fmt::Write as _;
                let _ = write!(
                    line,
                    " · [{}]({LINK}{id}/follow/{i})",
                    t!("agent-mcp-follow-action")
                );
            }
            blocks.extend(markdown::parse(&format!("{line}\n\n{address}\n\n{detail}")).blocks);
        }
    } else {
        if resource_text(&data).is_some() {
            blocks.extend(
                markdown::parse(&format!(
                    "[{}]({LINK}{id}/open) · [{}]({LINK}{id}/attach)",
                    t!("agent-history-open-editor"),
                    t!("agent-mcp-resource-attach")
                ))
                .blocks,
            );
        }
        for (index, item) in items.iter().enumerate() {
            let uri = field(item, "uri");
            blocks.extend(markdown::parse(&review::plain(uri)).blocks);
            let mime = field(item, "mimeType");
            if let Some(text) = item.get("text").and_then(Json::as_str) {
                let lang = match mime.split(';').next().unwrap_or_default() {
                    "application/json" => "json",
                    "text/markdown" => "markdown",
                    "text/x-rust" => "rust",
                    _ => winc_syntax::detect(uri.rsplit('/').next().unwrap_or(uri)).id,
                };
                blocks.push(output(text, lang));
            } else if let Some(preview) = tool
                .history
                .media
                .as_ref()
                .and_then(|media| media.resource_blocks(index))
            {
                blocks.extend(preview);
            } else {
                let detail = t!("agent-mcp-media", mime = review::plain(mime));
                blocks.extend(markdown::parse(&detail).blocks);
            }
        }
        blocks.extend(
            tool.history
                .media
                .as_ref()
                .and_then(|media| media.omission()),
        );
    }
    if data.get("partial").and_then(Json::as_bool) == Some(true) {
        blocks.extend(markdown::parse(t!("agent-mcp-resource-partial")).blocks);
    }
    Some(blocks)
}

pub(crate) fn owns_link(message: &Message, url: &str) -> bool {
    let Some((id, operation)) = url.strip_prefix(LINK).and_then(|link| link.split_once('/')) else {
        return false;
    };
    matches!(&message.role, Role::Tool(tool) if tool.call.id == id && (
        tool.status == ToolStatus::Done && (
            (tool.call.name == LIST && (operation.starts_with("read/") || operation.starts_with("copy/") || operation.starts_with("follow/") || operation.starts_with("template/")))
            || (matches!(tool.call.name.as_str(), READ | WATCH) && matches!(operation, "open" | "attach"))
        ) || tool.call.name == FOLLOW
            && matches!(tool.status, ToolStatus::Interrupted | ToolStatus::Failed)
            && operation == "follow"
    ))
}

impl App {
    pub(in crate::app::agent) fn follow_mcp_resource(&mut self, url: &str) {
        let Some((id, operation)) = url.strip_prefix(LINK).and_then(|link| link.split_once('/'))
        else {
            return;
        };
        let Some(row) = self
            .agent
            .chat
            .messages
            .iter()
            .find(|row| owns_link(row, url))
        else {
            return;
        };
        let Role::Tool(tool) = &row.role else { return };
        let server = tool.detail();
        if tool.call.name == FOLLOW && operation == "follow" {
            let args = ToolArgs::parse(&tool.call);
            if valid_name(&server)
                && let Some(uri) = args.string("uri").filter(|uri| valid_uri(uri, false))
            {
                self.start_agent_action(&format!("/mcp follow {server} {uri}"));
            }
            return;
        }
        let Ok(text) = self.agent.chat.read_body(row) else {
            self.notify(
                crate::app::NoticeKind::Warning,
                t!("agent-history-body-unavailable").to_owned(),
            );
            return;
        };
        let Some(data) = Json::parse(&text) else {
            return;
        };
        if let Some((verb, index)) = operation
            .split_once('/')
            .and_then(|(verb, index)| Some((verb, index.parse::<usize>().ok()?)))
        {
            let Some(item) = items(&data).and_then(|items| items.get(index)) else {
                return;
            };
            let uri = field(item, "uri");
            if verb == "copy" {
                self.finish_agent_copy(uri.to_owned());
            } else if verb == "template"
                && valid_name(&server)
                && item.get("template").and_then(Json::as_bool) == Some(true)
                && let Some(parameters) = template::parameters(uri)
            {
                let mut field = crate::app::TextField::default();
                field.set_text(&parameters.compact());
                field.select_all();
                self.open_prompt(
                    crate::app::PromptKind::AgentMcpTemplate {
                        session: self.agent.chat.session_id().to_owned(),
                        server,
                        address: uri.to_owned(),
                    },
                    field,
                );
            } else if valid_name(&server)
                && valid_uri(uri, false)
                && item.get("template").and_then(Json::as_bool) == Some(false)
                && (verb == "read"
                    || verb == "follow"
                        && item.get("subscribe").and_then(Json::as_bool) == Some(true))
            {
                self.start_agent_action(&format!("/mcp {verb} {server} {uri}"));
            }
        } else if let Some(content) = resource_text(&data) {
            if operation == "open" {
                self.show_agent_detail(
                    &format!("{} · {server}", t!("agent-mcp-resource-read")),
                    &content,
                    "text.txt",
                );
            } else {
                // Preserve the draft and pin this snapshot by its activity ID.
                let input = &mut self.agent.chat.input;
                let mention = format!("{MENTION}{id} {server}");
                if !context::mentions(input.text()).contains(&mention.as_str()) {
                    let prefix =
                        if input.text().ends_with(char::is_whitespace) || input.text().is_empty() {
                            ""
                        } else {
                            " "
                        };
                    input.set_caret(input.text().len(), false);
                    input.insert(&format!("{prefix}@\"{mention}\""));
                }
                self.set_focus(crate::app::Focus::AgentInput);
                self.save_agent_chat();
            }
        }
    }

    pub(in crate::app) fn submit_mcp_template(
        &mut self,
        session: String,
        server: String,
        address: String,
        input: &str,
    ) {
        if session != self.agent.chat.session_id() || !valid_name(&server) {
            return;
        }
        match template::expand(&address, input.trim()) {
            Ok(uri) => self.start_agent_action(&format!("/mcp read {server} {uri}")),
            Err(error) => {
                self.notify(crate::app::NoticeKind::Warning, error);
                let mut field = crate::app::TextField::default();
                field.set_text(input);
                self.open_prompt(
                    crate::app::PromptKind::AgentMcpTemplate {
                        session,
                        server,
                        address,
                    },
                    field,
                );
            }
        }
    }

    pub(in crate::app::agent) fn saved_mcp_resource(&self, reference: &str) -> Option<String> {
        let (id, _) = reference.split_once(' ')?;
        let link = format!("{LINK}{id}/attach");
        let row = self
            .agent
            .chat
            .messages
            .iter()
            .find(|row| owns_link(row, &link))?;
        resource_text(&Json::parse(&self.agent.chat.read_body(row).ok()?)?)
    }
}
