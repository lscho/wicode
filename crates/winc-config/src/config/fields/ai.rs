//! 调用模型的配置项的读写规则。

use super::*;

/// `ai` 一节。
pub(super) const AI: &[Field] = &[
    string_field!("baseUrl", ai_base_url),
    string_field!("apiKey", ai_api_key),
    string_field!("apiKeyRef", ai_key_reference),
    bool_field!("verifyCertificate", ai_verify_certificate),
    Field {
        key: "protocol",
        hint: Hint::String,
        read: |config, value, name, problems| {
            config.ai_protocol = (value.as_str())
                .and_then(|key| AiProtocol::ALL.into_iter().find(|p| p.key() == key));
            if config.ai_protocol.is_none() {
                problems.push(t!("config-ai-protocol-invalid", name = name));
            }
        },
        write: |config| Some(Json::String(config.ai_protocol?.key().into())),
    },
    string_field!("model", ai_model),
    string_field!("reasoningEffort", ai_reasoning_effort),
    Field {
        key: "contextWindows",
        hint: Hint::Object,
        read: |config, value, name, problems| {
            config.ai_context_windows = read_windows(value, name, problems)
        },
        write: |config| write_windows(&config.ai_context_windows),
    },
    Field {
        key: "thinking",
        hint: Hint::String,
        read: |config, value, name, problems| {
            config.ai_thinking = value.as_str().and_then(|key| {
                if key == "off" {
                    Some(ThinkingLevel::Default)
                } else {
                    ThinkingLevel::from_key(key)
                }
            });
            if config.ai_thinking.is_none() {
                problems.push(t!("config-ai-thinking-invalid", name = name));
            }
        },
        write: |config| {
            let level = config.ai_thinking?;
            Some(Json::String(level.effort().unwrap_or(level.key()).into()))
        },
    },
    Field {
        key: "timeout",
        hint: Hint::Number,
        read: |config, value, name, problems| {
            let label = t!("config-label-ai-timeout");
            config.ai_timeout = read_u64(value, name, Config::AI_TIMEOUT_RANGE, label, problems);
        },
        write: |config| config.ai_timeout.map(|secs| Json::Number(secs as f64)),
    },
    Field {
        key: "streamTimeout",
        hint: Hint::Number,
        read: |config, value, name, problems| {
            config.ai_stream_timeout = read_u64(
                value,
                name,
                Config::AI_TIMEOUT_RANGE,
                t!("config-label-ai-timeout"),
                problems,
            );
        },
        write: |config| {
            config
                .ai_stream_timeout
                .map(|secs| Json::Number(secs as f64))
        },
    },
    string_field!("provider", ai_provider),
    Field {
        key: "planning",
        hint: Hint::String,
        read: |config, value, name, problems| {
            config.ai_agent.planning = Planning::ALL
                .into_iter()
                .find(|mode| Some(mode.key()) == value.as_str());
            if config.ai_agent.planning.is_none() {
                problems.push(t!(
                    "config-agent-mode-invalid",
                    name = name,
                    options = "off, auto, always"
                ));
            }
        },
        write: |config| Some(Json::String(config.ai_agent.planning?.key().into())),
    },
    Field {
        key: "delegation",
        hint: Hint::String,
        read: |config, value, name, problems| {
            config.ai_agent.delegation = Delegation::ALL
                .into_iter()
                .find(|mode| Some(mode.key()) == value.as_str());
            if config.ai_agent.delegation.is_none() {
                problems.push(t!(
                    "config-agent-mode-invalid",
                    name = name,
                    options = "off, manual, auto, eager"
                ));
            }
        },
        write: |config| Some(Json::String(config.ai_agent.delegation?.key().into())),
    },
    Field {
        key: "maxParallelAgents",
        hint: Hint::Number,
        read: |config, value, name, problems| {
            config.ai_agent.parallel = read_u64(
                value,
                name,
                AgentOptions::PARALLEL_RANGE,
                t!("settings-ai-parallel"),
                problems,
            );
        },
        write: |config| config.ai_agent.parallel.map(|n| Json::Number(n as f64)),
    },
    Field {
        key: "autoReviewChanges",
        hint: Hint::Bool,
        read: |config, value, name, problems| {
            config.ai_agent.review_changes = read_bool(value, name, problems);
        },
        write: |config| config.ai_agent.review_changes.map(Json::Bool),
    },
    Field {
        key: "agentRetries",
        hint: Hint::Number,
        read: |config, value, name, problems| {
            config.ai_agent.retries = read_u64(
                value,
                name,
                AgentOptions::RETRY_RANGE,
                t!("settings-ai-retries"),
                problems,
            );
        },
        write: |config| config.ai_agent.retries.map(|n| Json::Number(n as f64)),
    },
    string_field!("webSearch", ai_web_search),
    Field {
        key: "projectProviders",
        hint: Hint::Object,
        read: |config, value, name, problems| {
            let Some(projects) = value.as_object() else {
                problems.push(t!("config-not-object", name = name));
                return;
            };
            for (path, value) in projects {
                if let Some(provider) = value.as_str().filter(|name| !name.trim().is_empty()) {
                    config
                        .ai_project_providers
                        .insert(path.clone(), provider.trim().to_owned());
                } else {
                    let name = format!("{name}.{path}");
                    problems.push(t!("config-ai-provider-invalid", name = name));
                }
            }
        },
        write: |config| write_model_map(&config.ai_project_providers, |provider| provider.clone()),
    },
    Field {
        key: "mcpServers",
        hint: Hint::Object,
        read: |config, value, name, problems| {
            config.ai_mcp_servers = super::super::mcp::read_servers(value, name, problems);
        },
        write: |config| {
            (!config.ai_mcp_servers.is_empty()).then(|| {
                Json::object(
                    config
                        .ai_mcp_servers
                        .iter()
                        .map(|(name, server)| (name, server.to_json())),
                )
            })
        },
    },
    Field {
        key: "providers",
        hint: Hint::Array,
        read: |config, value, name, problems| {
            let Some(items) = value.as_array() else {
                problems.push(t!("config-not-array", name = name));
                return;
            };
            for (index, item) in items.iter().enumerate() {
                let problems = &mut problems.index(index);
                let entry = format!("{name}[{index}]");
                let Some(provider_name) = item.get("name").and_then(Json::as_str) else {
                    problems.push(t!("config-ai-provider-invalid", name = entry));
                    continue;
                };
                let provider_name = provider_name.trim();
                if provider_name.is_empty()
                    || config.ai_providers.iter().any(|p| p.name == provider_name)
                {
                    problems.push(t!("config-ai-provider-invalid", name = entry));
                    continue;
                }
                let protocol = item
                    .get("protocol")
                    .and_then(Json::as_str)
                    .and_then(|key| AiProtocol::ALL.into_iter().find(|p| p.key() == key))
                    .unwrap_or_default();
                let base_url = item
                    .get("baseUrl")
                    .and_then(Json::as_str)
                    .map(str::trim)
                    .unwrap_or_default()
                    .to_owned();
                let api_key = item
                    .get("apiKey")
                    .and_then(Json::as_str)
                    .map(str::trim)
                    .filter(|key| !key.is_empty())
                    .map(str::to_owned);
                let mut models = item
                    .get("models")
                    .and_then(Json::as_array)
                    .map(|models| {
                        models
                            .iter()
                            .filter_map(Json::as_str)
                            .map(str::trim)
                            .filter(|model| !model.is_empty())
                            .fold(Vec::new(), |mut list, model| {
                                if !list.iter().any(|known| known == model) {
                                    list.push(model.to_owned());
                                }
                                list
                            })
                    })
                    .unwrap_or_default();
                let model = item
                    .get("model")
                    .and_then(Json::as_str)
                    .map(str::trim)
                    .filter(|model| !model.is_empty())
                    .map(str::to_owned);
                if let Some(model) = &model
                    && !models.contains(model)
                {
                    models.push(model.clone());
                }
                let thinking = item
                    .get("thinking")
                    .and_then(Json::as_str)
                    .and_then(ThinkingLevel::from_key);
                let mut headers = BTreeMap::new();
                if let Some(values) = item.get("headers").and_then(Json::as_object) {
                    for (key, value) in values {
                        if let Some(value) =
                            value.as_str().filter(|v| Config::ai_header_valid(key, v))
                        {
                            headers.insert(key.clone(), value.to_owned());
                        } else {
                            let name = format!("{entry}.headers.{key}");
                            problems.push(t!("config-ai-header-invalid", name = name));
                        }
                    }
                }
                config.ai_providers.push(AiProvider {
                    name: provider_name.to_owned(),
                    protocol,
                    base_url,
                    api_key,
                    key_reference: item
                        .get("apiKeyRef")
                        .and_then(Json::as_str)
                        .filter(|v| !v.is_empty())
                        .map(str::to_owned),
                    headers,
                    models,
                    agent_roles: read_agent_roles(item, &entry, problems),
                    context_windows: item
                        .get("contextWindows")
                        .map(|v| read_windows(v, &format!("{entry}.contextWindows"), problems))
                        .unwrap_or_default(),
                    reported_windows: item
                        .get("reportedContextWindows")
                        .map(|v| {
                            read_windows(v, &format!("{entry}.reportedContextWindows"), problems)
                        })
                        .unwrap_or_default(),
                    model_thinking: read_model_map(
                        item,
                        "modelThinking",
                        &entry,
                        problems,
                        |value| ModelThinking::parse(value, protocol),
                    ),
                    reported_vision: read_model_map(
                        item,
                        "reportedVision",
                        &entry,
                        problems,
                        |value| value.parse::<bool>().ok(),
                    ),
                    reported_thinking: read_model_map(
                        item,
                        "reportedThinking",
                        &entry,
                        problems,
                        |value| ModelThinking::parse(value, protocol),
                    ),
                    model_efforts: read_model_map(
                        item,
                        "modelEfforts",
                        &entry,
                        problems,
                        ThinkingLevel::from_key,
                    ),
                    imported_efforts: read_model_map(
                        item,
                        "importedEfforts",
                        &entry,
                        problems,
                        |value| (!value.trim().is_empty()).then(|| value.trim().to_owned()),
                    ),
                    model,
                    thinking,
                });
            }
        },
        write: |config| {
            (!config.ai_providers.is_empty()).then(|| {
                let items = config.ai_providers.iter().map(|provider| {
                    let mut fields = vec![
                        ("name", Json::String(provider.name.clone())),
                        ("protocol", Json::String(provider.protocol.key().into())),
                    ];
                    if !provider.base_url.is_empty() {
                        fields.push(("baseUrl", Json::String(provider.base_url.clone())));
                    }
                    if let Some(key) = &provider.api_key {
                        fields.push(("apiKey", Json::String(key.clone())));
                    }
                    if let Some(reference) = &provider.key_reference {
                        fields.push(("apiKeyRef", Json::String(reference.clone())));
                    }
                    if !provider.headers.is_empty() {
                        fields.push((
                            "headers",
                            Json::object(
                                provider.headers.iter().map(|(key, value)| {
                                    (key.as_str(), Json::String(value.clone()))
                                }),
                            ),
                        ));
                    }
                    if !provider.models.is_empty() {
                        let models = provider.models.iter().map(|m| Json::String(m.clone()));
                        fields.push(("models", Json::Array(models.collect())));
                    }
                    if let Some(value) = write_model_map(&provider.agent_roles, Clone::clone) {
                        fields.push(("agentRoles", value));
                    }
                    if let Some(value) = write_windows(&provider.context_windows) {
                        fields.push(("contextWindows", value));
                    }
                    if let Some(value) =
                        write_model_map(&provider.reported_vision, ToString::to_string)
                    {
                        fields.push(("reportedVision", value));
                    }
                    if let Some(value) = write_windows(&provider.reported_windows) {
                        fields.push(("reportedContextWindows", value));
                    }
                    if let Some(value) =
                        write_model_map(&provider.model_thinking, ToString::to_string)
                    {
                        fields.push(("modelThinking", value));
                    }
                    if let Some(value) =
                        write_model_map(&provider.reported_thinking, ToString::to_string)
                    {
                        fields.push(("reportedThinking", value));
                    }
                    if let Some(value) =
                        write_model_map(&provider.model_efforts, |level| level.key().to_owned())
                    {
                        fields.push(("modelEfforts", value));
                    }
                    if let Some(value) = write_model_map(&provider.imported_efforts, Clone::clone) {
                        fields.push(("importedEfforts", value));
                    }
                    if let Some(model) = &provider.model {
                        fields.push(("model", Json::String(model.clone())));
                    }
                    if let Some(thinking) = provider.thinking {
                        fields.push(("thinking", Json::String(thinking.key().into())));
                    }
                    Json::object(fields)
                });
                Json::Array(items.collect())
            })
        },
    },
    Field {
        key: "headers",
        hint: Hint::Object,
        read: |config, value, name, problems| {
            let Some(headers) = value.as_object() else {
                problems.push(t!("config-not-object", name = name));
                return;
            };
            for (header, value) in headers {
                let problems = &mut problems.key(header);
                match value.as_str().map(str::trim) {
                    Some(value) if Config::ai_header_valid(header, value) => {
                        config.ai_headers.insert(header.clone(), value.to_owned());
                    }
                    _ => {
                        let name = format!("{name}.{header}");
                        problems.push(t!("config-ai-header-invalid", name = name));
                    }
                }
            }
        },
        write: |config| {
            let headers = &config.ai_headers;
            let pairs =
                (headers.iter()).map(|(name, value)| (name.as_str(), Json::String(value.clone())));
            (!headers.is_empty()).then(|| Json::object(pairs))
        },
    },
];

fn read_agent_roles(item: &Json, entry: &str, problems: &mut Problems) -> BTreeMap<String, String> {
    let Some(value) = item.get("agentRoles") else {
        return BTreeMap::new();
    };
    let name = format!("{entry}.agentRoles");
    let Some(values) = value.as_object() else {
        problems.push(t!("config-not-string-map", name = name));
        return BTreeMap::new();
    };
    let mut roles = BTreeMap::new();
    for (role, model) in values {
        let role = role.trim();
        if let Some(model) = model
            .as_str()
            .map(str::trim)
            .filter(|model| !model.is_empty())
            && !role.is_empty()
            && !role.chars().any(char::is_control)
            && !roles.contains_key(role)
        {
            roles.insert(role.to_owned(), model.to_owned());
        } else {
            let name = format!("{name}.{role}");
            problems.push(t!("config-ai-role-invalid", name = name));
        }
    }
    roles
}

fn read_model_map<T>(
    item: &Json,
    key: &str,
    entry: &str,
    problems: &mut Problems,
    parse: impl Fn(&str) -> Option<T>,
) -> BTreeMap<String, T> {
    let Some(value) = item.get(key) else {
        return BTreeMap::new();
    };
    let Some(map) = value.as_object() else {
        let name = format!("{entry}.{key}");
        problems.push(t!("config-not-object", name = name));
        return BTreeMap::new();
    };
    map.iter()
        .filter_map(|(model, value)| match value.as_str().and_then(&parse) {
            Some(value) => Some((model.clone(), value)),
            None => {
                let name = format!("{entry}.{key}.{model}");
                problems.push(t!("config-ai-thinking-invalid", name = name));
                None
            }
        })
        .collect()
}

fn write_model_map<T>(values: &BTreeMap<String, T>, write: impl Fn(&T) -> String) -> Option<Json> {
    (!values.is_empty()).then(|| {
        Json::object(
            values
                .iter()
                .map(|(key, value)| (key, Json::String(write(value)))),
        )
    })
}

fn read_windows(value: &Json, name: &str, problems: &mut Problems) -> BTreeMap<String, u32> {
    let mut windows = BTreeMap::new();
    let Some(models) = value.as_object() else {
        problems.push(t!("config-not-object", name = name));
        return windows;
    };
    for (model, v) in models {
        if !model.trim().is_empty()
            && let Some(n) = v.as_number()
            && n.fract() == 0.0
            && (1.0..=f64::from(u32::MAX)).contains(&n)
        {
            windows.insert(model.clone(), n as u32);
        } else {
            problems.push(t!(
                "config-ai-context-window-invalid",
                name = format!("{name}.{model}")
            ));
        }
    }
    windows
}

fn write_windows(windows: &BTreeMap<String, u32>) -> Option<Json> {
    (!windows.is_empty()).then(|| {
        Json::object(
            windows
                .iter()
                .map(|(m, n)| (m.as_str(), Json::Number(f64::from(*n)))),
        )
    })
}

impl Config {
    /// 请求头 `name: value` 能否发送：名称只含 HTTP 规定的记号字符（RFC 9110 §5.6.2），值不为
    /// 空且不含控制字符。
    pub fn ai_header_valid(name: &str, value: &str) -> bool {
        let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
        !name.is_empty()
            && name.bytes().all(token)
            && !value.trim().is_empty()
            && !value.chars().any(char::is_control)
    }
}
