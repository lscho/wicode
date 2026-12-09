//! User-owned MCP service settings. Project files cannot register executable services.
use super::*;

/// One optional MCP service for the built-in Agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    /// Whether this service is available to the Agent.
    pub enabled: bool,
    /// Restrict this service to the listed local project folders when set.
    pub projects: Option<Vec<PathBuf>>,
    /// Timeout for a server request, in seconds.
    pub timeout: u64,
    /// How to connect to the MCP server.
    pub transport: McpTransport,
}

/// Supported MCP transports and their connection settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpTransport {
    /// A user-configured local subprocess, communicating over standard IO.
    Stdio {
        /// Executable name on PATH or an absolute path.
        command: String,
        /// Arguments passed directly to the executable.
        args: Vec<String>,
        /// Names of environment variables to inherit in addition to platform defaults.
        env_vars: Vec<String>,
    },
    /// A Streamable HTTP endpoint.
    Http {
        /// Full MCP endpoint URL.
        url: String,
        /// Environment variable containing the service's bearer token, if configured.
        bearer_token_env_var: Option<String>,
        /// Extra request headers whose values come from named environment variables.
        header_env_vars: BTreeMap<String, String>,
        /// Client ID registered with the OAuth provider, if it requires preregistration.
        oauth_client_id: Option<String>,
        /// OAuth scopes requested by this client.
        oauth_scopes: Vec<String>,
    },
}

pub(super) fn read_servers(
    value: &Json,
    name: &str,
    problems: &mut Vec<String>,
) -> BTreeMap<String, McpServer> {
    let Some(servers) = value.as_object() else {
        problems.push(t!("config-mcp-servers-object", name = name));
        return BTreeMap::new();
    };
    servers
        .iter()
        .filter_map(|(key, value)| {
            let entry = format!("{name}.{key}");
            let value = valid_name(key)
                .then(|| McpServer::from_json(value))
                .flatten();
            if value.is_none() {
                problems.push(t!("config-mcp-server-invalid", name = entry));
            }
            value.map(|value| (key.clone(), value))
        })
        .collect()
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn string(s: &str) -> Json {
    Json::String(s.to_owned())
}

fn list(items: impl Iterator<Item = Json>) -> Json {
    Json::Array(items.collect())
}

fn parse_list(value: &Json, valid: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    value
        .as_array()?
        .iter()
        .map(|item| item.as_str().filter(|s| valid(s)).map(str::to_owned))
        .collect()
}

fn allows_text(value: &str) -> bool {
    !value.chars().any(char::is_control)
}

fn nonempty(value: &str) -> bool {
    !value.trim().is_empty() && allows_text(value)
}

fn env_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

impl McpServer {
    fn from_json(value: &Json) -> Option<Self> {
        let fields = value.as_object()?;
        let optional = |key, parse: &dyn Fn(&Json) -> Option<String>| {
            fields
                .get(key)
                .map_or(Some(None), |value| parse(value).map(Some))
        };
        let strings = |key, valid: fn(&str) -> bool| {
            fields
                .get(key)
                .map_or_else(|| Some(Vec::new()), |value| parse_list(value, valid))
        };
        let command = optional("command", &|v| {
            v.as_str().filter(|s| nonempty(s)).map(str::to_owned)
        })?;
        let url = optional("url", &|v| {
            v.as_str()
                .filter(|s| nonempty(s) && (s.starts_with("https://") || s.starts_with("http://")))
                .map(str::to_owned)
        })?;
        let transport = match (command, url) {
            (Some(command), None) => McpTransport::Stdio {
                command,
                args: strings("args", |s| !s.contains('\0'))?,
                env_vars: strings("envVars", env_name)?,
            },
            (None, Some(url)) => {
                let headers = fields.get("envHttpHeaders").map_or_else(
                    || Some(BTreeMap::new()),
                    |value| {
                        value
                            .as_object()?
                            .iter()
                            .map(|(header, value)| {
                                let variable = value.as_str().filter(|name| env_name(name))?;
                                let normalized = header.to_ascii_lowercase();
                                (Config::ai_header_valid(header, "value")
                                    && !normalized.starts_with("mcp-")
                                    && !matches!(
                                        normalized.as_str(),
                                        "host"
                                            | "connection"
                                            | "content-type"
                                            | "content-length"
                                            | "accept"
                                            | "transfer-encoding"
                                            | "authorization"
                                            | "proxy-authorization"
                                    ))
                                .then(|| (header.clone(), variable.to_owned()))
                            })
                            .collect()
                    },
                )?;
                McpTransport::Http {
                    url,
                    bearer_token_env_var: optional("bearerTokenEnvVar", &|v| {
                        v.as_str().filter(|s| env_name(s)).map(str::to_owned)
                    })?,
                    header_env_vars: headers,
                    oauth_client_id: optional("oauthClientId", &|v| {
                        v.as_str().filter(|s| nonempty(s)).map(str::to_owned)
                    })?,
                    oauth_scopes: strings("oauthScopes", nonempty)?,
                }
            }
            _ => return None,
        };
        let projects = match fields.get("projects") {
            Some(value) => Some(
                parse_list(value, |path| {
                    nonempty(path) && Path::new(path).is_absolute()
                })?
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            ),
            None => None,
        };
        let timeout = fields.get("timeout").map_or(Some(30), |value| {
            value
                .as_number()
                .filter(|n| (1.0..=600.0).contains(n) && n.fract() == 0.0)
                .map(|n| n as u64)
        })?;
        Some(Self {
            enabled: fields.get("enabled").map_or(Some(true), Json::as_bool)?,
            projects,
            timeout,
            transport,
        })
    }

    /// Serialize the settings without resolving any credential variables.
    pub fn to_json(&self) -> Json {
        let mut fields = Vec::new();
        if !self.enabled {
            fields.push(("enabled", Json::Bool(false)));
        }
        if let Some(projects) = &self.projects {
            fields.push((
                "projects",
                list(projects.iter().map(|path| string(&path.to_string_lossy()))),
            ));
        }
        if self.timeout != 30 {
            fields.push(("timeout", Json::Number(self.timeout as f64)));
        }
        match &self.transport {
            McpTransport::Stdio {
                command,
                args,
                env_vars,
            } => {
                fields.push(("command", string(command)));
                if !args.is_empty() {
                    fields.push(("args", list(args.iter().map(|arg| string(arg)))));
                }
                if !env_vars.is_empty() {
                    fields.push(("envVars", list(env_vars.iter().map(|arg| string(arg)))));
                }
            }
            McpTransport::Http {
                url,
                bearer_token_env_var,
                header_env_vars,
                oauth_client_id,
                oauth_scopes,
            } => {
                fields.push(("url", string(url)));
                if let Some(variable) = bearer_token_env_var {
                    fields.push(("bearerTokenEnvVar", string(variable)));
                }
                if !header_env_vars.is_empty() {
                    fields.push((
                        "envHttpHeaders",
                        Json::object(
                            header_env_vars
                                .iter()
                                .map(|(header, variable)| (header, string(variable))),
                        ),
                    ));
                }
                if let Some(id) = oauth_client_id {
                    fields.push(("oauthClientId", string(id)));
                }
                if !oauth_scopes.is_empty() {
                    fields.push((
                        "oauthScopes",
                        list(oauth_scopes.iter().map(|scope| string(scope))),
                    ));
                }
            }
        }
        Json::object(fields)
    }
}
