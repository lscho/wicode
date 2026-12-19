//! Provider endpoints, authentication headers and model discovery.
use super::*;
use std::collections::BTreeSet;
use winc_config::{ModelThinking, ThinkingKind};

/// Service URL and authentication options, also available before a model is selected.
pub fn service_endpoint(config: &Config) -> Endpoint {
    service_endpoint_for(config.ai_default_service())
}

/// Build an endpoint from a resolved service without requiring a selected model.
pub fn service_endpoint_for(service: AiService<'_>) -> Endpoint {
    let config = service.config;
    let protocol = service.protocol();
    let url = service
        .base_url()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(protocol.default_base_url())
        .trim_end_matches('/');
    Endpoint {
        protocol,
        provider_name: service.provider.map(|p| p.name.clone()),
        base_url: if url.contains("://") {
            url.to_owned()
        } else {
            format!("https://{url}")
        },
        model: String::new(),
        context_window: service.context_window(),
        effort: service.imported_effort().map(str::to_owned),
        api_key: service.key().map(str::to_owned),
        timeout: config.ai_timeout.unwrap_or(Config::AI_TIMEOUT),
        stream_idle_timeout: config.stream_idle_timeout(),
        verify_certificate: config.ai_verify_certificate != Some(false),
        headers: service.headers().clone(),
        thinking: service.thinking_request(),
    }
}

/// 向供应商查询模型列表。
///
/// 支持 `OpenAI` 风格的 `data[].id` 和 `Gemini` 风格的 `models[].name`（去掉 `models/` 前缀）。
///
/// # Errors
///
/// 请求未完成、服务器返回错误或响应中没有模型时返回 [`AiError`]。
pub fn fetch_models(
    config: &Config,
    curl: Command,
    cancel: &Cancel,
) -> Result<Vec<String>, AiError> {
    Ok(fetch_model_catalog(config, curl, cancel)?
        .into_iter()
        .map(|m| m.id)
        .collect())
}

/// A selectable model and any input or context limit advertised by its service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    /// Provider model ID, with a Gemini resource prefix removed.
    pub id: String,
    /// Token limit when supplied in the model listing.
    pub context_window: Option<u32>,
    /// Explicit image input capability, if advertised.
    pub vision: Option<bool>,
    /// Thinking controls reported by the service, where available.
    pub thinking: Option<ModelThinking>,
}

/// Fetch model IDs and the token limits returned alongside them.
///
/// # Errors
///
/// Returns an error for an unsuccessful request or an empty catalog.
pub fn fetch_model_catalog(
    config: &Config,
    curl: Command,
    cancel: &Cancel,
) -> Result<Vec<ModelInfo>, AiError> {
    fetch_endpoint_catalog(&service_endpoint(config), curl, cancel)
}

/// Read all pages from a service using the same endpoint and credentials.
///
/// # Errors
///
/// Returns an error for a failed page, invalid pagination, or an empty catalog.
pub fn fetch_endpoint_catalog(
    endpoint: &Endpoint,
    mut curl: Command,
    cancel: &Cancel,
) -> Result<Vec<ModelInfo>, AiError> {
    curl.args(RESPONSE_ARGS)
        .args(["--proto", "=http,https", "--config", "-"])
        .stderr(Stdio::piped());
    let start = std::time::Instant::now();
    let mut next = None;
    let mut seen = BTreeSet::new();
    let mut models: BTreeMap<String, ModelInfo> = BTreeMap::new();
    for _ in 0..100 {
        let timeout = Duration::from_secs(25).saturating_sub(start.elapsed());
        if timeout.is_zero() {
            return Err(AiError::Send(SendError::Timeout));
        }
        let reply = catalog_page(endpoint, &mut curl, timeout, next, cancel)?;
        for model in catalog(endpoint.protocol, &reply) {
            let saved = models.entry(model.id.clone()).or_insert_with(|| ModelInfo {
                id: model.id,
                context_window: None,
                vision: None,
                thinking: None,
            });
            saved.context_window = model.context_window.or(saved.context_window);
            saved.vision = model.vision.or(saved.vision);
            saved.thinking = model.thinking.or_else(|| saved.thinking.take());
        }
        let cursor = if let Some(token) = reply
            .get("nextPageToken")
            .and_then(Json::as_str)
            .filter(|token| !token.is_empty())
        {
            Some(("pageToken", token))
        } else if reply.get("has_more").and_then(Json::as_bool) == Some(true) {
            let last_id = reply
                .get("last_id")
                .and_then(Json::as_str)
                .filter(|id| !id.is_empty())
                .ok_or(AiError::Send(SendError::Invalid))?;
            Some(("after_id", last_id))
        } else {
            None
        };
        let Some((key, value)) = cursor else {
            return if models.is_empty() {
                Err(AiError::Empty)
            } else {
                Ok(models.into_values().collect())
            };
        };
        if !seen.insert((key, value.to_owned())) {
            break;
        }
        next = Some((key, value.to_owned()));
    }
    Err(AiError::Send(SendError::Invalid))
}

fn catalog_page(
    endpoint: &Endpoint,
    curl: &mut Command,
    timeout: Duration,
    cursor: Option<(&str, String)>,
    cancel: &Cancel,
) -> Result<Json, AiError> {
    let mut settings = String::new();
    if !endpoint.verify_certificate {
        settings.push_str("insecure\n");
    }
    option(
        &mut settings,
        "url",
        &format!("{}/models", endpoint.base_url),
    );
    option(
        &mut settings,
        "max-time",
        &format!("{:.3}", timeout.as_secs_f64().clamp(0.001, 20.0)),
    );
    if let Some((key, value)) = cursor {
        settings.push_str("get\n");
        option(&mut settings, "data-urlencode", &format!("{key}={value}"));
    }
    option(&mut settings, "header", "Content-Type: application/json");
    for (name, value) in headers(endpoint) {
        if !endpoint
            .headers
            .keys()
            .any(|key| key.eq_ignore_ascii_case(name))
        {
            option(&mut settings, "header", &format!("{name}: {value}"));
        }
    }
    for (name, value) in &endpoint.headers {
        option(&mut settings, "header", &format!("{name}: {value}"));
    }
    let output = process::run(curl, settings.into_bytes(), timeout, cancel).map_err(|e| {
        AiError::Send(match e {
            RunError::Spawn(e) => SendError::Spawn(e),
            RunError::Timeout => SendError::Timeout,
            RunError::TooLarge => SendError::TooLarge,
            RunError::Cancelled => SendError::Cancelled,
        })
    })?;
    if !output.status.success() {
        return Err(AiError::Send(SendError::Curl {
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }));
    }
    let response = parse_response(&output.stdout).ok_or(AiError::Send(SendError::Invalid))?;
    let reply = Json::parse(&String::from_utf8_lossy(&response.body));
    if !(200..300).contains(&response.status) {
        let message = reply.as_ref().and_then(error_message);
        return Err(AiError::Status(response.status, message));
    }
    reply.ok_or(AiError::Send(SendError::Invalid))
}

fn advertised_vision(item: &Json) -> Option<bool> {
    let explicit = item
        .get("supports_vision")
        .or_else(|| item.get("capabilities")?.get("vision"))
        .and_then(Json::as_bool);
    if explicit.is_some() {
        return explicit;
    }
    let items = item
        .get("input_modalities")
        .or_else(|| item.get("architecture")?.get("input_modalities"))
        .or_else(|| item.get("inputModalities"))?
        .as_array()?;
    if items.is_empty() || !items.iter().all(|part| part.as_str().is_some()) {
        return None;
    }
    Some(
        items
            .iter()
            .filter_map(Json::as_str)
            .any(|s| s.eq_ignore_ascii_case("image")),
    )
}

fn catalog(protocol: AiProtocol, reply: &Json) -> Vec<ModelInfo> {
    let mut models = Vec::new();
    for (list, key) in [("data", "id"), ("models", "name")] {
        for item in reply.get(list).and_then(Json::as_array).unwrap_or(&[]) {
            let Some(id) = item.get(key).and_then(Json::as_str) else {
                continue;
            };
            let id = id.trim();
            let id = if list == "models" {
                id.strip_prefix("models/").unwrap_or(id)
            } else {
                id
            };
            if id.is_empty() {
                continue;
            }
            if list == "models"
                && let Some(methods) = item
                    .get("supportedGenerationMethods")
                    .and_then(Json::as_array)
                && !methods.iter().any(|value| {
                    matches!(
                        value.as_str(),
                        Some("generateContent" | "interactions" | "createInteraction")
                    )
                })
            {
                continue;
            }
            models.push(ModelInfo {
                id: id.to_owned(),
                context_window: advertised_window(item),
                vision: advertised_vision(item),
                thinking: advertised_thinking(protocol, item),
            });
        }
    }
    models
}

fn advertised_window(item: &Json) -> Option<u32> {
    fn tokens(value: &Json) -> Option<u32> {
        if let Some(s) = value.as_str() {
            return s.trim().parse::<u32>().ok().filter(|n| *n > 0);
        }
        let n = value.as_number()?;
        (n.fract() == 0.0 && (1.0..=f64::from(u32::MAX)).contains(&n)).then_some(n as u32)
    }

    // Prefer the full window to an input-only limit. Never infer it from max_tokens
    // or outputTokenLimit, which commonly describe the maximum reply size.
    let fields = |keys: &[&str]| {
        [
            Some(item),
            item.get("top_provider"),
            item.get("capabilities"),
        ]
        .into_iter()
        .flatten()
        .find_map(|node| keys.iter().find_map(|key| tokens(node.get(key)?)))
    };
    fields(&[
        "context_window",
        "contextWindow",
        "context_length",
        "contextLength",
        "max_context_length",
        "maxContextLength",
        "max_model_len",
        "maxModelLen",
    ])
    .or_else(|| tokens(item.get("limit")?.get("context")?))
    .or_else(|| {
        fields(&[
            "max_input_tokens",
            "maxInputTokens",
            "inputTokenLimit",
            "input_token_limit",
        ])
    })
}

#[cfg(test)]
#[test]
fn context_window_accepts_catalog_formats_and_rejects_invalid_or_output_limits() {
    let reply = Json::parse(r#"{"data":[
        {"id":"a","contextWindow":"1000000","max_input_tokens":64},
        {"id":"b","top_provider":{"context_length":65536}},
        {"id":"c","capabilities":{"maxInputTokens":" 128000 "}},
        {"id":"d","limit":{"context":8192,"output":2048}},
        {"id":"e","context_length":0,"max_model_len":1.5,"maxInputTokens":"4294967296","max_tokens":100},
        {"id":"f","context_length":-1,"input_token_limit":8192}
    ],"models":[{"name":"models/g","inputTokenLimit":1048576,"outputTokenLimit":128},
                  {"name":"models/h","outputTokenLimit":256}]}"#).unwrap();
    let models = catalog(AiProtocol::ChatCompletions, &reply);
    assert_eq!(models[6].id, "g");
    assert_eq!(
        models.iter().map(|m| m.context_window).collect::<Vec<_>>(),
        [
            Some(1_000_000),
            Some(65536),
            Some(128000),
            Some(8192),
            None,
            Some(8192),
            Some(1_048_576),
            None
        ]
    );
}

fn advertised_thinking(protocol: AiProtocol, item: &Json) -> Option<ModelThinking> {
    let supported = |value: Option<&Json>| {
        value.and_then(|value| {
            value
                .as_bool()
                .or_else(|| value.get("supported")?.as_bool())
        })
    };
    // Catalogs can place these fields directly on a model or under capabilities.
    // A malformed list is inconclusive, not a declaration of no controls.
    let field = |name: &str| {
        item.get(name)
            .or_else(|| item.get("capabilities")?.get(name))
    };
    let named = |kind, levels: &Json| {
        let array = levels.as_array()?;
        if array.is_empty() {
            return Some(ModelThinking::default());
        }
        let options = array.iter().filter_map(|level| {
            let key = level
                .as_str()
                .or_else(|| level.get("reasoningEffort")?.as_str())
                .or_else(|| level.get("reasoning_effort")?.as_str())?;
            ThinkingLevel::from_key(&key.trim().to_ascii_lowercase())
        });
        let profile = ModelThinking::named(kind, options);
        let usable = profile.levels().nth(1).is_some();
        usable.then_some(profile)
    };
    let deepseek = |kind| {
        let effort = field("effort")?;
        let levels = effort
            .get("supported_levels")
            .or_else(|| effort.get("supportedLevels"))?;
        let profile = named(kind, levels)?;
        if profile.kind == ThinkingKind::None {
            return Some(profile);
        }
        // This catalog lists enabled efforts. The API also accepts turning thinking off.
        Some(ModelThinking::named(
            kind,
            profile.levels().chain([ThinkingLevel::Off]),
        ))
    };
    if ["thinking", "reasoning"]
        .into_iter()
        .any(|key| supported(field(key)) == Some(false))
    {
        return Some(ModelThinking::default());
    }
    match protocol {
        AiProtocol::Messages => {
            let Some(capabilities) = item.get("capabilities") else {
                return deepseek(ThinkingKind::Adaptive);
            };
            let Some(thinking) = capabilities.get("thinking") else {
                return deepseek(ThinkingKind::Adaptive);
            };
            let types = thinking.get("types");
            let has = |name| supported(types.and_then(|v| v.get(name))) == Some(true);
            if has("adaptive") {
                let effort = capabilities.get("effort");
                let levels = ThinkingLevel::ALL.into_iter().filter(|level| match level {
                    ThinkingLevel::Off => has("disabled"),
                    ThinkingLevel::BetweenTools => has("between_tools"),
                    ThinkingLevel::Default | ThinkingLevel::On => false,
                    other => supported(effort.and_then(|v| v.get(other.key()))) == Some(true),
                });
                return Some(ModelThinking::named(
                    ThinkingKind::Adaptive,
                    levels.chain([ThinkingLevel::On]),
                ));
            }
            if has("enabled") {
                return Some(ModelThinking::manual_budget(has("disabled")));
            }
            deepseek(ThinkingKind::Adaptive)
        }
        AiProtocol::ChatCompletions | AiProtocol::Responses => {
            ["supportedReasoningEfforts", "supported_reasoning_efforts"]
                .into_iter()
                .find_map(|key| named(ThinkingKind::Effort, field(key)?))
                .or_else(|| deepseek(ThinkingKind::Effort))
                .or_else(|| {
                    // A bare "reasoning: true" doesn't identify a wire parameter.
                    (protocol == AiProtocol::ChatCompletions
                        && (field("enable_thinking").and_then(|v| v.get("supported")?.as_bool())
                            == Some(true)
                            || field("supported_parameters")
                                .and_then(Json::as_array)
                                .is_some_and(|params| {
                                    params.iter().any(|p| p.as_str() == Some("enable_thinking"))
                                })))
                    .then(|| {
                        ModelThinking::named(
                            ThinkingKind::Toggle,
                            [ThinkingLevel::Off, ThinkingLevel::On],
                        )
                    })
                })
        }
        AiProtocol::Interactions => ["supportedThinkingLevels", "supported_thinking_levels"]
            .into_iter()
            .find_map(|key| named(ThinkingKind::Level, field(key)?)),
    }
}

#[cfg(test)]
#[test]
fn model_listings_keep_limits_per_id_and_accept_names_without_metadata() {
    let j = Json::parse(r#"{"data":[{"id":"a"},{"id":"a","max_model_len":4096},{"id":"b","context_length":-1}],"models":[{"name":"models/c","inputTokenLimit":65536}]}"#).unwrap();
    let entries = catalog(AiProtocol::ChatCompletions, &j);
    assert_eq!(
        entries
            .iter()
            .map(|m| (m.id.as_str(), m.context_window))
            .collect::<Vec<_>>(),
        [
            ("a", None),
            ("a", Some(4096)),
            ("b", None),
            ("c", Some(65536))
        ]
    );
}

#[cfg(test)]
#[test]
fn advertised_deepseek_effort_survives_reload_and_uses_the_selected_protocol() {
    use AiProtocol::{ChatCompletions, Messages, Responses};
    use ThinkingLevel::{Default, High, Max, Off, Ultra};
    use winc_config::AiProvider;

    let reply = Json::parse(
        r#"{"data":[
            {"id":"deepseek-flash","effort":{"supported_levels":["high","max"],"default_level":"high"}},
            {"id":"workbuddy/deepseek-v4.1-flash","supported_reasoning_efforts":["none","ultra"],
                "effort":{"supported_levels":["low","high"]}}
        ]}"#,
    )
    .unwrap();
    for (protocol, field, value) in [
        (ChatCompletions, "reasoning_effort", r#""max""#),
        (Responses, "reasoning", r#"{"effort":"max"}"#),
        (Messages, "output_config", r#"{"effort":"max"}"#),
    ] {
        let catalog = catalog(protocol, &reply);
        let mut provider = AiProvider::new("Gateway".into(), protocol, "http://localhost".into());
        for model in catalog {
            provider.models.push(model.id.clone());
            provider
                .reported_thinking
                .insert(model.id, model.thinking.unwrap());
        }
        provider.select_model(Some("deepseek-flash".into()));
        let mut config = Config {
            ai_providers: vec![provider],
            ..Config::default()
        };
        let service = config.ai_default_service();
        assert_eq!(
            service.thinking_profile().levels().collect::<Vec<_>>(),
            [Default, Off, High, Max]
        );
        let implicit = Endpoint::from_service(service).unwrap();
        assert!(request(&implicit, "", "Hi").1.get(field).is_none());
        config.ai_providers[0].select_thinking(Max);
        let (saved, problems) = Config::parse(&config.to_json());
        assert!(problems.is_empty(), "{problems:?}");
        let service = saved.ai_default_service();
        let endpoint = Endpoint::from_service(service).unwrap();
        let (_, body) = chat_request_with(&endpoint, &[ChatMessage::new("user", "Hi")], &[], true);
        assert_eq!(body.get(field), Json::parse(value).as_ref());

        if protocol == ChatCompletions {
            let model = "workbuddy/deepseek-v4.1-flash";
            config.ai_providers[0].set_model_thinking(model, Ultra);
            let service = config.ai_default_service().for_model(model).unwrap();
            assert_eq!(
                service.thinking_profile().levels().collect::<Vec<_>>(),
                [Default, Off, Ultra]
            );
            let endpoint = Endpoint::from_service(service).unwrap();
            let (_, body) = request(&endpoint, "", "Hi");
            assert_eq!(body.get("model").and_then(Json::as_str), Some(model));
            assert_eq!(body.get(field).and_then(Json::as_str), Some("ultra"));
        }
    }
}

#[cfg(test)]
#[test]
fn catalog_distinguishes_missing_disabled_and_protocol_specific_thinking() {
    use AiProtocol::{ChatCompletions, Interactions, Responses};
    let read = |protocol, json| advertised_thinking(protocol, &Json::parse(json).unwrap());
    for body in [
        r#"{"reasoning":true}"#,
        r#"{"supportedReasoningEfforts":["future"]}"#,
        r#"{"effort":{"supported_levels":["?"]}}"#,
    ] {
        assert!(read(ChatCompletions, body).is_none());
    }
    for body in [
        r#"{"capabilities":{"thinking":{"supported":false}}}"#,
        r#"{"supported_reasoning_efforts":[]}"#,
    ] {
        assert_eq!(read(Responses, body), Some(ModelThinking::default()));
    }
    let toggle = r#"{"supported_parameters":["temperature","enable_thinking"]}"#;
    assert_eq!(
        read(ChatCompletions, toggle).unwrap().kind,
        ThinkingKind::Toggle
    );
    assert!(read(Responses, toggle).is_none());
    let effort = r#"{"capabilities":{"supportedReasoningEfforts":[{"reasoning_effort":"HIGH"}]}}"#;
    assert_eq!(
        read(Responses, effort).unwrap().levels().nth(1),
        Some(ThinkingLevel::High)
    );
    assert!(read(Interactions, effort).is_none());
    assert_eq!(
        read(
            Interactions,
            r#"{"capabilities":{"supported_thinking_levels":["LOW"]}}"#
        )
        .unwrap()
        .kind,
        ThinkingKind::Level
    );
}

#[test]
fn image_input_is_detected_only_from_explicit_capabilities() {
    for (json, expect) in [
        (r#"{"input_modalities":["text"]}"#, Some(false)),
        (
            r#"{"architecture":{"input_modalities":["text","image"]}}"#,
            Some(true),
        ),
        (r#"{"capabilities":{"vision":false}}"#, Some(false)),
        (r#"{"inputModalities":["TEXT","IMAGE"]}"#, Some(true)),
        (r#"{"input_modalities":[]}"#, None),
        (r#"{"output_modalities":["image"]}"#, None),
    ] {
        assert_eq!(advertised_vision(&Json::parse(json).unwrap()), expect);
    }
}
