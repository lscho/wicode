//! MCP tools for Winc's built-in model engine.
use super::*;
use sha2::{Digest, Sha256};
use winc_config::McpServer;

mod auth;
mod client;
pub(crate) mod elicitation;
mod http;
pub(crate) mod media;
pub(crate) mod resources;
#[cfg(test)]
mod tests;
mod transport;

const PREFIX: &str = "mcp__";
const MAX_TOOLS_PER_SERVER: usize = 128;
const MAX_ADVERTISED: usize = 96;
const MAX_PAGES: usize = 16;

pub(super) fn is_tool(name: &str) -> bool {
    name.starts_with(PREFIX)
}

pub(crate) fn text(value: &str) -> Json {
    Json::String(value.to_owned())
}

pub(super) enum Action {
    Inventory,
    Login(String),
    Logout(String),
    Resource(resources::Action),
}

impl Action {
    pub(super) fn from(action: Option<&commands::Request>) -> Option<Self> {
        match action? {
            commands::Request::Mcp | commands::Request::ReloadMcp => Some(Self::Inventory),
            commands::Request::McpLogin(name) => Some(Self::Login(name.clone())),
            commands::Request::McpLogout(name) => Some(Self::Logout(name.clone())),
            commands::Request::McpResource(action) => Some(Self::Resource(action.clone())),
            _ => None,
        }
    }
}

fn rpc(items: impl IntoIterator<Item = (&'static str, Json)>) -> Json {
    Json::object(std::iter::once(("jsonrpc", text("2.0"))).chain(items))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToolLabel {
    pub(crate) server: String,
    pub(crate) name: String,
}

impl ToolLabel {
    pub(crate) fn heading(&self) -> String {
        format!("{} · {}", self.server, self.name)
    }
}

#[derive(Default)]
pub(super) struct Plan {
    specs: Vec<Registration>,
    skill_tools: Option<Vec<String>>,
    recorded: Option<BTreeSet<String>>,
    pub(super) web: Option<web_search::Request>,
}

struct Registration {
    name: String,
    settings: McpServer,
    scope: Availability,
    prefix: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Availability {
    Available,
    Disabled,
    OtherProject,
}

impl Availability {
    fn for_project(settings: &McpServer, project: Option<&Path>) -> Self {
        if !settings.enabled {
            Self::Disabled
        } else if let Some(allowed) = &settings.projects
            && project.is_none_or(|project| {
                !allowed
                    .iter()
                    .any(|path| path == project || path.canonicalize().is_ok_and(|p| p == project))
            })
        {
            Self::OtherProject
        } else {
            Self::Available
        }
    }
}

impl Plan {
    pub(super) fn new(servers: &BTreeMap<String, McpServer>, project: Option<&Path>) -> Self {
        Self {
            specs: servers
                .iter()
                .map(|(name, settings)| Registration {
                    name: name.clone(),
                    settings: settings.clone(),
                    scope: Availability::for_project(settings, project),
                    prefix: format!(
                        "{PREFIX}{}__{}__",
                        model_name(name, 7),
                        fingerprint(&format!("{name}\0{}", settings.to_json().compact()))
                    ),
                })
                .collect(),
            ..Self::default()
        }
    }

    pub(super) fn permitted(
        mut self,
        skill_tools: Option<Vec<String>>,
        recorded: Option<&[String]>,
    ) -> Self {
        self.skill_tools = skill_tools;
        self.recorded =
            recorded.map(|tools| tools.iter().filter(|tool| is_tool(tool)).cloned().collect());
        self
    }

    fn candidates(&self) -> impl Iterator<Item = &Registration> {
        self.specs.iter().filter(|spec| {
            spec.scope == Availability::Available
                && self.web.as_ref().is_none_or(|web| web.server == spec.name)
                && self.recorded.as_ref().is_none_or(|recorded| {
                    self.web.is_some() && recorded.is_empty()
                        || recorded.iter().any(|name| name.starts_with(&spec.prefix))
                })
                && self.skill_tools.as_ref().is_none_or(|allowed| {
                    allowed.iter().any(|name| {
                        name.starts_with(&spec.prefix)
                            || name
                                .strip_prefix("mcp:")
                                .and_then(|value| value.split_once('/'))
                                .is_some_and(|(name, _)| name == spec.name)
                    })
                })
        })
    }

    pub(super) fn connect<'a>(
        &'a self,
        root: Option<&'a Path>,
        scope: permissions::Scope,
        shell: &'a Shell,
        cancel: &Cancel,
    ) -> Catalog<'a> {
        let mut catalog = Catalog::default();
        if let Some(root) = root.filter(|_| !scope.read_only()) {
            for server in self.candidates() {
                if cancel.is_cancelled() {
                    break;
                }
                catalog.add(server, root, shell, cancel);
            }
        }
        catalog
    }

    fn shows(&self, tool: &Entry) -> bool {
        let alias = tool.definition.name.as_ref();
        self.recorded.as_ref().is_none_or(|set| set.contains(alias))
            && self.skill_tools.as_ref().is_none_or(|list| {
                list.iter().any(|name| {
                    name == alias
                        || *name == format!("mcp:{}/{}", tool.label.server, tool.label.name)
                })
            })
    }

    pub(super) fn inventory(
        &self,
        root: Option<&Path>,
        scope: permissions::Scope,
        shell: &Shell,
        cancel: &Cancel,
    ) -> String {
        if self.specs.is_empty() {
            return t!("agent-mcp-builtin-empty").to_owned();
        }
        let catalog = self.connect(root, scope, shell, cancel);
        self.specs
            .iter()
            .map(|server| {
                let label = match server.scope {
                    Availability::Disabled => t!("agent-mcp-disabled"),
                    Availability::OtherProject => t!("agent-mcp-unavailable-project"),
                    Availability::Available if scope.read_only() => {
                        t!("agent-permissions-task-read-only")
                    }
                    Availability::Available if root.is_none() => t!("agent-workspace-needed"),
                    Availability::Available => match catalog.problems.get(&server.name) {
                        Some(problem) => problem,
                        None if catalog.clients.iter().any(|connection| {
                            connection.server.name == server.name
                                && connection
                                    .wire
                                    .as_ref()
                                    .is_some_and(|wire| wire.binding.is_some())
                        }) =>
                        {
                            t!("agent-mcp-authenticated")
                        }
                        None => t!("agent-mcp-connected"),
                    },
                };
                let tools = catalog
                    .tools
                    .values()
                    .filter(|entry| entry.label.server == server.name)
                    .map(|entry| review::plain(&entry.label.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut row = format!(
                    "**{}** · {}",
                    review::plain(&server.name),
                    review::plain(label)
                );
                if !tools.is_empty() {
                    row.push_str("\n\n");
                    row.push_str(&tools);
                } else if label == t!("agent-mcp-auth-needed") {
                    row.push_str(&format!("\n\n`/mcp login {}`", server.name));
                }
                row
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "A local MCP command uses the same cancellation and approval as a model turn"
    )]
    pub(super) fn run_action(
        &self,
        action: Action,
        root: Option<&Path>,
        scope: permissions::Scope,
        shell: &Shell,
        cancel: &Cancel,
        emit: &impl Fn(AgentEvent),
        ask: &impl Fn(ApprovalRequest) -> Decision,
        store: Option<&checkpoint::Store>,
    ) -> Result<(), String> {
        let (name, login) = match action {
            Action::Inventory => {
                let text = self.inventory(root, scope, shell, cancel);
                if !cancel.is_cancelled() {
                    emit(AgentEvent::McpInventory(text));
                }
                return Ok(());
            }
            Action::Login(name) => (name, true),
            Action::Logout(name) => (name, false),
            Action::Resource(action) => {
                return resources::run(self, &action, root, scope, shell, cancel, emit, ask, store);
            }
        };
        let id = sessions::new_id();
        let tool = if login { "mcp_login" } else { "mcp_logout" };
        emit(AgentEvent::Started(ai::ToolCall {
            id: id.clone(),
            name: tool.into(),
            arguments: Json::object([("tool", text(&name))]).compact(),
        }));
        let run = || {
            let spec = self
                .specs
                .iter()
                .find(|s| s.name == name)
                .ok_or(t!("agent-mcp-server-unknown"))?;
            if !login {
                auth::logout(spec).map_err(|e| e.to_string())?;
                return Ok(true);
            }
            let project_error = match spec.scope {
                Availability::Disabled => Some(t!("agent-mcp-disabled")),
                Availability::OtherProject => Some(t!("agent-mcp-unavailable-project")),
                Availability::Available if scope.read_only() => Some(scope.blocked_reason()),
                Availability::Available => None,
            };
            if let Some(error) = project_error {
                return Err(error.to_owned());
            }
            let root = root.ok_or(t!("agent-workspace-needed"))?;
            auth::login(spec, root, shell, &id, cancel, ask).map_err(|e| e.to_string())
        };
        let (status, output) = match run() {
            Ok(true) if login => (
                ToolStatus::Done,
                t!("agent-mcp-login-done", name = name.as_str()),
            ),
            Ok(true) => (
                ToolStatus::Done,
                t!("agent-mcp-logout-done", name = name.as_str()),
            ),
            _ if cancel.is_cancelled() => (
                ToolStatus::Interrupted,
                t!("agent-mcp-login-cancelled").to_owned(),
            ),
            Ok(false) => (
                ToolStatus::Denied,
                t!("agent-mcp-login-cancelled").to_owned(),
            ),
            Err(error) => (ToolStatus::Failed, error),
        };
        let result = if status == ToolStatus::Failed {
            Err(output.clone())
        } else {
            Ok(())
        };
        emit(AgentEvent::Result {
            id,
            status,
            wire: ChatMessage::new("assistant", ""),
            output,
        });
        result
    }
}

fn model_name(name: &str, max: usize) -> String {
    name.chars()
        .take(max)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn fingerprint(input: &str) -> String {
    format!("{:x}", Sha256::digest(input.as_bytes()))[..20].to_owned()
}

struct Entry {
    connection: usize,
    label: ToolLabel,
    definition: ToolDef,
}

#[derive(Default)]
pub(super) struct Catalog<'a> {
    pub(super) store: Option<&'a checkpoint::Store>,
    clients: Vec<Connected<'a>>,
    tools: BTreeMap<String, Entry>,
    problems: BTreeMap<String, String>,
}

struct Connected<'a> {
    server: &'a Registration,
    root: &'a Path,
    shell: &'a Shell,
    wire: Option<auth::Connection>,
}

impl Connected<'_> {
    fn for_tool(
        &mut self,
        alias: &str,
        cancel: &Cancel,
    ) -> Result<&mut auth::Connection, transport::Error> {
        if self.wire.is_none() {
            let (wire, tools) = discover(self.server, self.root, self.shell, cancel)?;
            if !tools.iter().any(|(_, tool)| tool.name == alias) {
                return Err(transport::Error::ToolChanged);
            }
            self.wire = Some(wire);
        }
        Ok(self.wire.as_mut().unwrap())
    }
}

impl<'a> Catalog<'a> {
    fn add(&mut self, server: &'a Registration, root: &'a Path, shell: &'a Shell, cancel: &Cancel) {
        match discover(server, root, shell, cancel) {
            Ok((wire, tools))
                if !tools
                    .iter()
                    .any(|(_, definition)| self.tools.contains_key(definition.name.as_ref())) =>
            {
                let connection = self.clients.len();
                self.clients.push(Connected {
                    server,
                    root,
                    shell,
                    wire: Some(wire),
                });
                self.tools
                    .extend(tools.into_iter().map(|(label, definition)| {
                        (
                            definition.name.to_string(),
                            Entry {
                                connection,
                                label,
                                definition,
                            },
                        )
                    }));
            }
            Ok(_) => {
                self.problems
                    .insert(server.name.clone(), transport::Error::Ambiguous.to_string());
            }
            Err(error) => {
                self.problems.insert(server.name.clone(), error.to_string());
            }
        }
    }

    pub(super) fn definitions(&self, plan: &Plan, window: Option<usize>) -> Vec<ToolDef> {
        if plan.web.is_some() {
            return Vec::new();
        }
        let mut left = window.unwrap_or(HISTORY_TOKENS) / 4;
        self.tools
            .values()
            .filter(|tool| plan.shows(tool))
            .filter_map(|tool| {
                let size = estimate_tokens(&tool.definition.schema.compact())
                    + estimate_tokens(&tool.definition.description)
                    + estimate_tokens(&tool.definition.name)
                    + 8;
                left = left.checked_sub(size)?;
                Some(tool.definition.clone())
            })
            .take(MAX_ADVERTISED)
            .collect()
    }

    pub(super) fn label(&self, name: &str) -> Option<ToolLabel> {
        self.tools.get(name).map(|entry| entry.label.clone())
    }

    pub(super) fn call(
        &mut self,
        call: &ai::ToolCall,
        cancel: &Cancel,
        ask: &impl Fn(ApprovalRequest) -> Decision,
        emit: &impl Fn(AgentEvent),
    ) -> (ToolStatus, String) {
        self.invoke(call, cancel, ask, emit, tool_output)
    }

    fn invoke(
        &mut self,
        call: &ai::ToolCall,
        cancel: &Cancel,
        ask: &impl Fn(ApprovalRequest) -> Decision,
        emit: &impl Fn(AgentEvent),
        format: fn(&Json) -> (ToolStatus, String),
    ) -> (ToolStatus, String) {
        let Some(tool) = self.tools.get(&call.name) else {
            return (ToolStatus::Denied, t!("agent-tool-unavailable").to_owned());
        };
        let Some(args) = Json::parse(&call.arguments).filter(|value| value.as_object().is_some())
        else {
            return (
                ToolStatus::Failed,
                t!("agent-mcp-arguments-invalid").to_owned(),
            );
        };
        let connection = &mut self.clients[tool.connection];
        let server = connection.server;
        let wire = match connection.for_tool(&call.name, cancel) {
            Ok(client) => client,
            Err(error) => return (ToolStatus::Failed, error.to_string()),
        };
        let decision = ask(ApprovalRequest {
            project_visual: false,
            command_review: None,
            call_id: call.id.clone(),
            tool: call.name.clone(),
            title: t!("agent-mcp-approve-call", tool = tool.label.heading()),
            detail: args.write(0),
            choices: Vec::new(),
            diff: Vec::new(),
            edit: None,
            elicitation: None,
        });
        match decision {
            Decision::Allow if !cancel.is_cancelled() => {}
            Decision::Error(error) => return (ToolStatus::Failed, error),
            _ => return (ToolStatus::Denied, t!("agent-tool-denied").to_owned()),
        }
        if let Err(error) = auth::check_binding(server, wire.binding.as_deref()) {
            return (ToolStatus::Blocked, error.to_string());
        }
        let mut interaction = elicitation::Exchange::new(&server.name, ask, emit)
            .bound(server, wire.binding.as_deref());
        let result = wire.client.call(
            &tool.label.name,
            args,
            cancel,
            &|progress| emit(AgentEvent::Log(call.id.clone(), progress)),
            &mut interaction,
        );
        match result {
            Ok(result) => {
                let (status, output) = format(&result);
                media::Media::capture(self.store, media::Payload::from_result(&result), |bytes| {
                    wire.client.contains_secret(bytes)
                })
                .emit(&call.id, emit);
                (status, truncate(&wire.client.redact(output)))
            }
            Err(error) => {
                use transport::Error;
                if matches!(error, Error::SessionExpired | Error::Http(401, _)) {
                    // A later request may reopen the connection. Never resend this call.
                    connection.wire = None;
                }
                let definite = matches!(
                    error,
                    Error::Rpc(-32602..=-32600, _)
                        | Error::Rpc(elicitation::URL_REQUIRED, _)
                        | Error::Http(400 | 401 | 403, _)
                        | Error::SessionExpired
                        | Error::Start
                        | Error::Settings
                );
                (
                    if definite {
                        ToolStatus::Failed
                    } else {
                        ToolStatus::Uncertain
                    },
                    error.to_string(),
                )
            }
        }
    }

    pub(super) fn search(
        &mut self,
        plan: &Plan,
        receipts: &[recovery::Receipt],
        cancel: &Cancel,
        ask: &impl Fn(ApprovalRequest) -> Decision,
        emit: &impl Fn(AgentEvent),
    ) -> Result<(String, bool), String> {
        let request = plan.web.as_ref().expect("search request");
        let selected = self
            .tools
            .values()
            .find(|entry| entry.label.server == request.server && entry.label.name == request.tool);
        let Some(entry) = selected else {
            return Err(self
                .problems
                .get(&request.server)
                .cloned()
                .unwrap_or_else(|| {
                    t!(
                        "agent-web-tool-unavailable",
                        server = request.server.as_str(),
                        tool = request.tool.as_str()
                    )
                }));
        };
        let alias = entry.definition.name.to_string();
        let label = entry.label.clone();
        if plan
            .recorded
            .as_ref()
            .is_some_and(|set| !set.is_empty() && !set.contains(&alias))
        {
            return Err(t!("agent-web-tool-changed").to_owned());
        }
        let mut call = ai::ToolCall {
            id: sessions::new_id(),
            name: web_search::TOOL.to_owned(),
            arguments: Json::object([("query", text(&request.query)), ("binding", text(&alias))])
                .compact(),
        };
        emit(AgentEvent::McpTools(vec![alias.clone()]));
        emit(AgentEvent::McpStarted(call.clone(), label));
        let receipt = recovery::Receipt::find(receipts, &call);
        let (status, output) = if let Some(receipt) = receipt {
            (receipt.status, receipt.output.clone())
        } else {
            call.name = alias;
            call.arguments = Json::object([("query", text(&request.query))]).compact();
            self.invoke(&call, cancel, ask, emit, web_search::results)
        };
        emit(AgentEvent::Result {
            id: call.id,
            status,
            wire: ChatMessage::new("assistant", ""),
            output: output.clone(),
        });
        if matches!(status, ToolStatus::Done | ToolStatus::Verified) {
            Ok((output, receipt.is_some()))
        } else {
            Err(output)
        }
    }

    pub(super) fn discovery_notice(&self) -> Option<String> {
        (!self.problems.is_empty()).then(|| {
            let details = self
                .problems
                .iter()
                .map(|(name, problem)| format!("{name} · {problem}"))
                .collect::<Vec<_>>()
                .join("\n");
            format!("{}\n{details}", t!("agent-mcp-discovery-incomplete"))
        })
    }
}

fn discover(
    server: &Registration,
    root: &Path,
    shell: &Shell,
    cancel: &Cancel,
) -> Result<(auth::Connection, Vec<(ToolLabel, ToolDef)>), transport::Error> {
    let mut connection = auth::connect(server, root, shell, cancel)?;
    let client = &mut connection.client;
    let mut tools = Vec::new();
    if client.supports_tools {
        let mut cursors = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut params = Json::Object(Default::default());
        for _ in 0..MAX_PAGES {
            let list = client.request("tools/list", params, cancel, &|_| {})?;
            let page = list
                .get("tools")
                .and_then(Json::as_array)
                .ok_or(transport::Error::Invalid)?;
            for item in page
                .iter()
                .filter_map(|item| {
                    let (label, mut definition) =
                        definition(server, connection.binding.as_deref(), item)?;
                    if client.redact(label.name.clone()) != label.name {
                        return None;
                    }
                    definition.description =
                        client.redact(definition.description.into_owned()).into();
                    let schema = definition.schema.compact();
                    if client.redact(schema.clone()) != schema {
                        return None;
                    }
                    Some((label, definition))
                })
                .take(MAX_TOOLS_PER_SERVER - tools.len())
            {
                if !names.insert(item.0.name.clone()) {
                    return Err(transport::Error::Ambiguous);
                }
                tools.push(item);
            }
            let Some(cursor) = list.get("nextCursor").and_then(Json::as_str) else {
                break;
            };
            if tools.len() == MAX_TOOLS_PER_SERVER {
                break;
            }
            if !cursors.insert(cursor.to_owned()) {
                return Err(transport::Error::Invalid);
            }
            params = Json::object([("cursor", text(cursor))]);
        }
    }
    Ok((connection, tools))
}

fn definition(
    server: &Registration,
    binding: Option<&str>,
    item: &Json,
) -> Option<(ToolLabel, ToolDef)> {
    let name = item
        .get("name")?
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))?;
    let schema = item.get("inputSchema")?;
    (schema.get("type")?.as_str()? == "object" && schema.compact().len() <= 24 << 10)
        .then_some(())?;
    let label = ToolLabel {
        server: server.name.clone(),
        name: name.to_owned(),
    };
    let alias = format!(
        "{}{}__{}",
        server.prefix,
        model_name(name, 6),
        fingerprint(&format!(
            "{name}\0{}\0{}",
            schema.compact(),
            binding.unwrap_or_default()
        ))
    );
    let description = item
        .get("description")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .chars()
        .take(1400)
        .collect::<String>();
    let description = format!("MCP tool {}. {description}", label.heading());
    Some((
        label,
        ToolDef {
            name: alias.into(),
            description: description.into(),
            schema: schema.clone(),
        },
    ))
}

pub(super) fn tool_output(result: &Json) -> (ToolStatus, String) {
    let failed = result.get("isError").and_then(Json::as_bool) == Some(true);
    let structured = result
        .get("structuredContent")
        .filter(|value| **value != Json::Null);
    let Some(content) = result.get("content").and_then(Json::as_array) else {
        return (
            ToolStatus::Uncertain,
            t!("agent-mcp-invalid-response").to_owned(),
        );
    };
    let mut parts: Vec<_> = content
        .iter()
        .filter_map(|item| match item.get("type").and_then(Json::as_str)? {
            "text" => {
                let text = item.get("text")?.as_str()?;
                if structured.is_some() && Json::parse(text).as_ref() == structured {
                    return None;
                }
                Some(text.to_owned())
            }
            "resource" => {
                let resource = item.get("resource")?;
                resource
                    .get("text")
                    .and_then(Json::as_str)
                    .map(str::to_owned)
                    .or_else(|| {
                        resource
                            .get("uri")
                            .and_then(Json::as_str)
                            .map(str::to_owned)
                    })
            }
            "resource_link" => item.get("uri").and_then(Json::as_str).map(str::to_owned),
            "image" | "audio" => Some(t!(
                "agent-mcp-media",
                mime = item
                    .get("mimeType")
                    .and_then(Json::as_str)
                    .unwrap_or_default()
            )),
            _ => None,
        })
        .collect();
    if let Some(data) = structured {
        parts.push(data.write(0));
    }
    (
        if failed {
            ToolStatus::Failed
        } else {
            ToolStatus::Done
        },
        parts.join("\n\n"),
    )
}
