//! MCP initialization, request IDs, progress and session lifetime.
use super::transport::{Error, Peer, Stdio};
use super::{Json, rpc, text};
use super::{elicitation, http};
use ::http::Uri;
use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, Instant};
use winc_config::{McpServer, McpTransport};
use winc_editor::shell::{Cancel, Shell};
use winc_i18n::t;

pub(super) mod watch;

const PROTOCOLS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const SHUTDOWN: Duration = Duration::from_millis(500);

struct Http {
    uri: Uri,
    headers: Vec<(String, String)>,
    session: OnceCell<String>,
}

impl Http {
    fn headers(&self, protocol: Option<&str>) -> Vec<(String, String)> {
        let mut headers = self.headers.clone();
        if let Some(session) = self.session.get() {
            headers.push(("Mcp-Session-Id".into(), session.clone()));
        }
        if let Some(version) = protocol {
            headers.push(("MCP-Protocol-Version".into(), version.into()));
        }
        headers
    }

    fn post(
        &self,
        message: &Json,
        protocol: Option<&str>,
        timeout: Duration,
        cancel: &Cancel,
        interactive: bool,
    ) -> Result<http::Response, Error> {
        let mut headers = self.headers(protocol);
        headers.extend([
            (
                "Accept".into(),
                "application/json, text/event-stream".into(),
            ),
            ("Content-Type".into(), "application/json".into()),
        ]);
        let reply = http::request_with(
            "POST",
            &self.uri,
            &headers,
            Some(&message.compact()),
            timeout,
            cancel,
            interactive,
        )?;
        if reply.headers.status == 404 && self.session.get().is_some() {
            return Err(Error::SessionExpired);
        }
        reply.headers.check()?;
        Ok(reply)
    }
}

enum Wire {
    Stdio(Stdio),
    Http(Http),
}

enum Incoming<'a> {
    Stdio(&'a Stdio),
    Http(http::Response),
}

impl Incoming<'_> {
    fn next(&self, cancel: &Cancel, until: Instant) -> Result<Json, Error> {
        match self {
            Self::Stdio(stdio) => stdio.receive(cancel, until),
            Self::Http(reply) => reply.message_before(cancel, until),
        }
    }

    fn peer(&self) -> &Peer {
        match self {
            Self::Stdio(stdio) => &stdio.peer,
            Self::Http(reply) => &reply.peer,
        }
    }
}

pub(super) struct Client {
    wire: Wire,
    version: Option<&'static str>,
    deadline: Duration,
    next_id: u32,
    pub(super) supports_tools: bool,
    pub(super) supports_resources: bool,
    pub(super) supports_subscriptions: bool,
    resource_watch: Option<watch::Change>,
    redactions: Vec<String>,
}

impl Client {
    pub(super) fn contains_secret(&self, bytes: &[u8]) -> bool {
        self.redactions.iter().any(|secret| {
            !secret.is_empty()
                && bytes
                    .windows(secret.len())
                    .any(|part| part == secret.as_bytes())
        })
    }

    pub(super) fn redact(&self, mut text: String) -> String {
        for secret in &self.redactions {
            if text.contains(secret) {
                text = text.replace(secret, crate::credentials::SAVED_AI_KEY);
            }
        }
        text
    }

    pub(super) fn connect(
        server: &McpServer,
        root: &Path,
        shell: &Shell,
        token: Option<&str>,
        cancel: &Cancel,
    ) -> Result<Self, Error> {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut redactions = Vec::new();
        let wire = match &server.transport {
            McpTransport::Http {
                url,
                bearer_token_env_var,
                header_env_vars,
                ..
            } => {
                let uri = http::endpoint(url)?;
                let vars = shell.command(Path::new(""));
                let value = |name: &str| {
                    vars.get_envs()
                        .find(|(key, _)| env_matches(key, name))
                        .and_then(|(_, value)| value)
                        .and_then(OsStr::to_str)
                        .filter(|value| !value.is_empty() && !value.chars().any(char::is_control))
                        .ok_or(Error::Credentials)
                };
                let mut headers = header_env_vars
                    .iter()
                    .map(|(header, name)| Ok((header.clone(), value(name)?.to_owned())))
                    .collect::<Result<Vec<_>, Error>>()?;
                let token = bearer_token_env_var
                    .as_deref()
                    .map_or(Ok(token), |name| value(name).map(Some))?;
                if let Some(token) = token {
                    headers.push(("Authorization".into(), format!("Bearer {token}")));
                }
                if !headers.is_empty() && !http::protected_endpoint(&uri) {
                    return Err(Error::Settings);
                }
                redactions.extend(headers.iter().map(|(name, value)| {
                    if name.eq_ignore_ascii_case("Authorization") {
                        value.strip_prefix("Bearer ").unwrap_or(value).to_owned()
                    } else {
                        value.clone()
                    }
                }));
                Wire::Http(Http {
                    uri,
                    headers,
                    session: OnceCell::new(),
                })
            }
            McpTransport::Stdio {
                command,
                args,
                env_vars,
            } => {
                let executable = Path::new(command);
                let executable = if executable.is_absolute() {
                    executable.to_owned()
                } else if executable
                    .file_name()
                    .is_some_and(|file| file == executable.as_os_str())
                {
                    shell
                        .find(command)
                        .filter(|path| path.is_absolute())
                        .ok_or(Error::Start)?
                } else {
                    return Err(Error::Settings);
                };
                let mut cmd = shell.command(&executable);
                let inherited: Vec<_> = cmd
                    .get_envs()
                    .filter_map(|(name, value)| {
                        let allowed = [
                            "PATH",
                            "HOME",
                            "USERPROFILE",
                            "SystemRoot",
                            "COMSPEC",
                            "TEMP",
                            "TMP",
                            "TMPDIR",
                            "LANG",
                            "LC_ALL",
                            "PATHEXT",
                            "LOCALAPPDATA",
                            "APPDATA",
                            "NO_COLOR",
                        ];
                        (allowed.iter().any(|key| env_matches(name, key))
                            || env_vars.iter().any(|key| env_matches(name, key)))
                        .then(|| Some((name.to_owned(), value?.to_owned())))
                        .flatten()
                    })
                    .collect();
                redactions.extend(inherited.iter().filter_map(|(key, value)| {
                    env_vars
                        .iter()
                        .any(|declared| env_matches(key, declared))
                        .then(|| value.to_str())
                        .flatten()
                        .map(str::to_owned)
                }));
                cmd.env_clear().envs(inherited).current_dir(root).args(args);
                Wire::Stdio(Stdio::open(&mut cmd)?)
            }
        };
        redactions.retain(|secret| !secret.is_empty());
        redactions.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        let mut client = Self {
            wire,
            version: None,
            deadline: Duration::from_secs(server.timeout),
            next_id: 0,
            supports_tools: false,
            supports_resources: false,
            supports_subscriptions: false,
            resource_watch: None,
            redactions,
        };
        let result = client.request(
            "initialize",
            Json::object([
                ("protocolVersion", text(PROTOCOLS[0])),
                (
                    "capabilities",
                    Json::object([(
                        "elicitation",
                        Json::object([
                            ("form", Json::Object(Default::default())),
                            ("url", Json::Object(Default::default())),
                        ]),
                    )]),
                ),
                (
                    "clientInfo",
                    Json::object([
                        ("name", text(winc_version::COMMAND_NAME)),
                        ("version", text(winc_version::VERSION)),
                    ]),
                ),
            ]),
            cancel,
            &|_| {},
        )?;
        client.version = PROTOCOLS
            .iter()
            .copied()
            .find(|version| result.get("protocolVersion").and_then(Json::as_str) == Some(version));
        if client.version.is_none()
            || result
                .get("capabilities")
                .and_then(Json::as_object)
                .is_none()
        {
            return Err(Error::Invalid);
        }
        client.supports_tools = result
            .get("capabilities")
            .and_then(|caps| caps.get("tools"))
            .and_then(Json::as_object)
            .is_some();
        client.supports_resources = result
            .get("capabilities")
            .and_then(|caps| caps.get("resources"))
            .and_then(Json::as_object)
            .is_some();
        client.supports_subscriptions = result
            .get("capabilities")
            .and_then(|caps| caps.get("resources"))
            .and_then(|resources| resources.get("subscribe"))
            .and_then(Json::as_bool)
            == Some(true);
        client.send(
            &rpc([("method", text("notifications/initialized"))]),
            cancel,
            client.deadline,
        )?;
        Ok(client)
    }

    fn send(&self, message: &Json, cancel: &Cancel, timeout: Duration) -> Result<(), Error> {
        match &self.wire {
            Wire::Stdio(stdio) => stdio.send(message),
            Wire::Http(http) => http
                .post(message, self.version, timeout, cancel, false)
                .map(|_| ()),
        }
    }

    pub(super) fn request(
        &mut self,
        method: &str,
        params: Json,
        cancel: &Cancel,
        progress: &dyn Fn(String),
    ) -> Result<Json, Error> {
        self.request_with(method, params, cancel, progress, None)
    }

    pub(super) fn request_with(
        &mut self,
        method: &str,
        params: Json,
        cancel: &Cancel,
        progress: &dyn Fn(String),
        mut exchange: Option<&mut elicitation::Exchange<'_>>,
    ) -> Result<Json, Error> {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        self.next_id += 1;
        let id = Json::Number(self.next_id.into());
        let message = rpc([
            ("id", id.clone()),
            ("method", text(method)),
            ("params", params),
        ]);
        let until = Instant::now() + self.deadline;
        let interactive = exchange.is_some() && self.version.is_some_and(|v| v >= "2025-06-18");
        let incoming = match &self.wire {
            Wire::Stdio(stdio) => stdio.send(&message).map(|()| Incoming::Stdio(stdio)),
            Wire::Http(http) => http
                .post(&message, self.version, self.deadline, cancel, interactive)
                .and_then(|response| {
                    if method == "initialize"
                        && let Some(session) = response.headers.first("mcp-session-id")
                    {
                        if session.is_empty()
                            || !session.bytes().all(|b| (0x21..=0x7e).contains(&b))
                        {
                            return Err(Error::Invalid);
                        }
                        http.session
                            .set(session.to_owned())
                            .map_err(|_| Error::Invalid)?;
                    }
                    Ok(Incoming::Http(response))
                }),
        };
        let result = incoming.and_then(|incoming| {
            self.receive(
                &incoming,
                &id,
                cancel,
                progress,
                until,
                exchange.as_deref_mut(),
            )
        });
        if let Some(exchange) = exchange {
            exchange.finish_urls(cancel.is_cancelled());
        }
        if matches!(result, Err(Error::Cancelled | Error::TimedOut)) && method != "initialize" {
            let cancelled = rpc([
                ("method", text("notifications/cancelled")),
                ("params", Json::object([("requestId", id)])),
            ]);
            let _ = self.send(&cancelled, &Cancel::default(), SHUTDOWN);
        }
        result
    }

    fn receive(
        &self,
        source: &Incoming<'_>,
        id: &Json,
        cancel: &Cancel,
        progress: &dyn Fn(String),
        mut until: Instant,
        mut exchange: Option<&mut elicitation::Exchange<'_>>,
    ) -> Result<Json, Error> {
        let mut requests = BTreeSet::new();
        let allow_form = self.version.is_some_and(|v| v >= "2025-06-18");
        let allow_url = self.version.is_some_and(|v| v >= "2025-11-25");
        let redact = |text| self.redact(text);
        loop {
            let message = source.next(cancel, until)?;
            if message.get("jsonrpc").and_then(Json::as_str) != Some("2.0") {
                return Err(Error::Invalid);
            }
            if let Some(method) = message.get("method").and_then(Json::as_str) {
                if let Some(server_id) = message.get("id") {
                    if server_id.as_number().is_none()
                        && !server_id.as_str().is_some_and(|id| id.len() <= 1024)
                    {
                        return Err(Error::Invalid);
                    }
                    if method == elicitation::CREATE && allow_form {
                        let watch = source.peer().watch(server_id);
                        let waiting = Instant::now();
                        let response = if !requests.insert(server_id.compact()) {
                            rpc_error(-32600, "Repeated server request ID")
                        } else if let Some(exchange) = exchange.as_deref_mut() {
                            message
                                .get("params")
                                .and_then(|params| {
                                    exchange.prompt(
                                        params,
                                        allow_url,
                                        cancel,
                                        Some(watch.cancel.clone()),
                                        &redact,
                                    )
                                })
                                .map_or_else(
                                    || rpc_error(-32602, "Unsupported elicitation parameters"),
                                    |result| ("result", result),
                                )
                        } else {
                            ("result", Json::object([("action", text("decline"))]))
                        };
                        until += waiting.elapsed();
                        if !watch.cancel.is_cancelled() {
                            let reply = rpc([("id", server_id.clone()), response]);
                            if cancel.is_cancelled() {
                                let _ = self.send(&reply, &Cancel::default(), SHUTDOWN);
                                return Err(Error::Cancelled);
                            }
                            let sent = self.send(&reply, cancel, self.deadline);
                            if let Some(exchange) = exchange.as_deref_mut() {
                                exchange.acknowledged(sent.is_ok());
                            }
                            sent?;
                        } else if let Some(exchange) = exchange.as_deref_mut() {
                            exchange.acknowledged(false);
                        }
                        continue;
                    }
                    let reply = if method == "ping" {
                        ("result", Json::Object(Default::default()))
                    } else {
                        rpc_error(-32601, "Unsupported client method")
                    };
                    self.send(
                        &rpc([("id", server_id.clone()), reply]),
                        cancel,
                        self.deadline,
                    )?;
                } else if method == elicitation::COMPLETE
                    && allow_url
                    && let Some(exchange) = exchange.as_deref_mut()
                    && let Some(params) = message.get("params")
                {
                    exchange.completed(params);
                } else if let Some(watch) = &self.resource_watch
                    && method == watch::UPDATED
                {
                    watch.observe(&message);
                } else if method == "notifications/progress"
                    && let Some(params) = message.get("params")
                    && params.get("progressToken") == Some(id)
                {
                    if let Some(message) = params
                        .get("message")
                        .and_then(Json::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        progress(
                            self.redact(message.to_owned())
                                .chars()
                                .filter(|c| !c.is_control())
                                .take(240)
                                .collect(),
                        );
                    } else if let Some(current) = params.get("progress").and_then(Json::as_number) {
                        let detail = params.get("total").and_then(Json::as_number).map_or_else(
                            || current.to_string(),
                            |total| format!("{current}/{total}"),
                        );
                        progress(detail);
                    }
                }
                continue;
            }
            if message.get("id") != Some(id) {
                continue;
            }
            if let Some(error) = message.get("error") {
                let code = error
                    .get("code")
                    .and_then(Json::as_number)
                    .ok_or(Error::Invalid)? as i64;
                if code == elicitation::URL_REQUIRED
                    && allow_url
                    && let Some(exchange) = exchange.as_deref_mut()
                    && let Some(requests) = error
                        .get("data")
                        .and_then(|data| data.get("elicitations"))
                        .and_then(Json::as_array)
                {
                    let mut opened = false;
                    for params in requests
                        .iter()
                        .take(8)
                        .filter(|p| p.get("mode").and_then(Json::as_str) == Some("url"))
                    {
                        if cancel.is_cancelled() {
                            return Err(Error::Cancelled);
                        }
                        opened |= exchange
                            .prompt(params, true, cancel, None, &redact)
                            .is_some_and(|reply| {
                                reply.get("action").and_then(Json::as_str) == Some("accept")
                            });
                    }
                    if opened {
                        return Err(Error::Rpc(code, t!("agent-form-browser-retry").to_owned()));
                    }
                }
                let detail = self
                    .redact(
                        error
                            .get("message")
                            .and_then(Json::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    )
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(240)
                    .collect();
                return Err(Error::Rpc(code, detail));
            }
            return message.get("result").cloned().ok_or(Error::Invalid);
        }
    }

    pub(super) fn call(
        &mut self,
        name: &str,
        arguments: Json,
        cancel: &Cancel,
        progress: &dyn Fn(String),
        exchange: &mut elicitation::Exchange<'_>,
    ) -> Result<Json, Error> {
        let token = Json::Number(f64::from(self.next_id + 1));
        self.request_with(
            "tools/call",
            Json::object([
                ("name", text(name)),
                ("arguments", arguments),
                ("_meta", Json::object([("progressToken", token)])),
            ]),
            cancel,
            progress,
            Some(exchange),
        )
    }
}

fn rpc_error(code: i32, message: &str) -> (&'static str, Json) {
    (
        "error",
        Json::object([
            ("code", Json::Number(code.into())),
            ("message", text(message)),
        ]),
    )
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Wire::Http(http) = &self.wire
            && http.session.get().is_some()
        {
            let _ = http::request(
                "DELETE",
                &http.uri,
                &http.headers(self.version),
                None,
                SHUTDOWN,
                &Cancel::default(),
            );
        }
    }
}

fn env_matches(key: &OsStr, name: &str) -> bool {
    key == OsStr::new(name) || cfg!(windows) && key.eq_ignore_ascii_case(name)
}
