//! 调用模型生成文本：按配置的协议构造单轮对话的请求，用 `curl` 发送，从响应中取出文本。
//!
//! 支持 Chat Completions、Responses、Messages、Interactions 四种协议及流式工具调用。网址、
//! 请求头和正文以 `curl` 配置的形式从标准输入传入，密钥和正文不出现在进程的命令行参数中。

use std::collections::BTreeMap;
use std::process::{Command, Stdio};
use std::time::Duration;

use winc_config::{AiProtocol, AiService, Config, Json, ThinkingLevel, ThinkingRequest};

use super::http::{RESPONSE_ARGS, SendError, curl_option as option, parse_response};
use super::shell::Cancel;
use super::shell::process::{self, RunError};

mod interactions;
mod messages;
mod replay;
mod service;
mod stream;
pub use service::{
    ModelInfo, fetch_endpoint_catalog, fetch_model_catalog, fetch_models, service_endpoint,
    service_endpoint_for,
};
#[cfg(test)]
use stream::ReplyStream;
pub use stream::{ModelActivity, ToolObservers, stream_tools, stream_tools_observed};

/// 进程超时比 `curl` 自身时限多出的时间：`curl` 先按自身时限退出并给出原因。
const TIMEOUT_GRACE: Duration = Duration::from_secs(5);

/// Messages 协议必填的输出上限（token）。
///
/// 取自调参：为推理留出余量；部分兼容接口不接受大于 8192 的值。
const MAX_TOKENS: f64 = 8192.0;

/// Messages 协议的版本。
const ANTHROPIC_VERSION: &str = "2026-10-21";

/// 调用模型所需的设置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// Local provider identity for private tool continuation data.
    pub provider_name: Option<String>,
    /// 接口协议。
    pub protocol: AiProtocol,
    /// 接口地址，包含版本路径，末尾没有 `/`。
    pub base_url: String,
    /// 模型名。
    pub model: String,
    /// Configured or discovered window for the selected model, in tokens.
    pub context_window: Option<usize>,
    /// Upstream `ai.reasoningEffort` when the model has no explicit thinking selection.
    pub effort: Option<String>,
    /// 密钥；为 `None` 时不发送认证请求头。
    pub api_key: Option<String>,
    /// Total timeout for ordinary requests and legacy streams, in seconds.
    pub timeout: u64,
    /// Stream idle timeout. None preserves the explicit total timeout.
    pub stream_idle_timeout: Option<u64>,
    /// 是否验证模型服务的证书。
    pub verify_certificate: bool,
    /// 配置的请求头（`ai.headers`）。
    pub headers: BTreeMap<String, String>,
    /// Explicit model-specific thinking request. None follows the service default.
    pub thinking: Option<ThinkingRequest>,
}

impl Endpoint {
    /// Output space to leave in an agent request. Messages also sends this limit on the wire.
    pub fn output_allowance(&self) -> usize {
        let normal = self.context_window.map_or(MAX_TOKENS as usize, |w| {
            (w / 4).clamp(1, MAX_TOKENS as usize)
        });
        if let Some(ThinkingRequest::Budget(Some(budget))) = self.thinking {
            return normal.max(budget as usize + 1024);
        }
        normal
    }

    /// 由配置 `config` 创建；未设置模型时返回 `None`。
    pub fn from_config(config: &Config) -> Option<Endpoint> {
        Self::from_service(config.ai_default_service())
    }

    /// Build an endpoint for a resolved service, including its selected model.
    pub fn from_service(service: AiService<'_>) -> Option<Endpoint> {
        let model = service.model()?.trim();
        if model.is_empty() {
            return None;
        }
        let mut endpoint = service_endpoint_for(service);
        endpoint.model = model.to_owned();
        Some(endpoint)
    }
}

/// 模型可调用的一个工具：名称、说明和参数的 JSON Schema。
///
/// 内置工具可以借用静态文字，外部服务可以提供运行时的名称和说明。
#[derive(Debug, Clone, PartialEq)]
pub struct ToolDef {
    /// 工具名，模型在调用时原样使用。
    pub name: std::borrow::Cow<'static, str>,
    /// 给模型看的说明：什么时候用、参数含义。
    pub description: std::borrow::Cow<'static, str>,
    /// 参数的 JSON Schema（`{"type":"object","properties":…,"required":…}`）。
    pub schema: Json,
}

/// 模型在一次回答中请求的一次工具调用。
///
/// `id` 由模型（或兼容接口）给出，回传结果时原样带回；`arguments` 是 JSON 文本，按协议原样转写，
/// 这里不解析——解析失败由调用方给出错误结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    /// 调用编号。
    pub id: String,
    /// 工具名。
    pub name: String,
    /// 参数的 JSON 文本。
    pub arguments: String,
}

/// 一轮回答：文字和请求的工具。
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Reply {
    /// 生成的文字（可能为空，只有工具调用）。
    pub text: String,
    /// 请求的工具调用，按模型给出的顺序。
    pub calls: Vec<ToolCall>,
    /// Most recent request size reported by the provider, including generated tokens.
    pub tokens: Option<usize>,
    /// Provider output items needed to continue a stateless Responses request.
    pub response_items: Vec<String>,
}

/// 调用模型失败的原因。
#[derive(Debug)]
pub enum AiError {
    /// 请求未完成：无法运行 `curl`、超时、已取消或连接失败。
    Send(SendError),
    /// 服务器返回错误：状态码，以及响应中的说明（响应中有说明时）。
    Status(u16, Option<String>),
    /// 响应中没有生成的文本。
    Empty,
    /// The stream ended before the provider completed the reply and tool arguments.
    Incomplete,
}

/// 以 `system` 为指示、`input` 为用户消息请求一次回答，返回生成的文本，去掉首尾空白和推理
/// 模型写在正文开头的 `<think>` 段。
///
/// `curl` 是已设好代理等选项的命令。会等待网络，应在后台线程调用，最长等待
/// [`Endpoint::timeout`] 秒，可经 `cancel` 取消。
///
/// # Errors
///
/// 请求未完成、服务器返回错误或响应中没有文本时返回 [`AiError`]。
pub fn complete(
    endpoint: &Endpoint,
    system: &str,
    input: &str,
    mut curl: Command,
    cancel: &Cancel,
) -> Result<String, AiError> {
    let config = curl_config(endpoint, system, input);

    curl.args(RESPONSE_ARGS)
        .args(["--max-time", &endpoint.timeout.to_string()])
        .args(["--proto", "=http,https"])
        .args(["--config", "-"])
        .stderr(Stdio::piped());
    let timeout = Duration::from_secs(endpoint.timeout) + TIMEOUT_GRACE;
    let output = process::run(&mut curl, config.into_bytes(), timeout, cancel).map_err(|e| {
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
    let text = reply
        .as_ref()
        .and_then(|r| reply_text(endpoint.protocol, r));
    let text = without_thinking(&text.unwrap_or_default())
        .trim()
        .to_owned();
    if text.is_empty() {
        return Err(AiError::Empty);
    }
    Ok(text)
}

/// 构造经标准输入传给 `curl` 的请求选项。配置的请求头代替同名（不分大小写）的内置请求头。
fn curl_config(endpoint: &Endpoint, system: &str, input: &str) -> String {
    let (path, body) = request(endpoint, system, input);
    let mut config = String::new();
    if !endpoint.verify_certificate {
        config.push_str("insecure\n");
    }
    option(&mut config, "url", &format!("{}{path}", endpoint.base_url));
    let configured = |name: &str| {
        endpoint
            .headers
            .keys()
            .any(|n| n.eq_ignore_ascii_case(name))
    };
    let builtin = [("Content-Type", "application/json".to_owned())]
        .into_iter()
        .chain(headers(endpoint))
        .filter(|(name, _)| !configured(name));
    let custom = (endpoint.headers.iter()).map(|(name, value)| (name.as_str(), value.clone()));
    for (name, value) in builtin.chain(custom) {
        option(&mut config, "header", &format!("{name}: {value}"));
    }
    option(&mut config, "data-binary", &body.compact());
    config
}

/// Build a multimodal data URL from supported image bytes, validating the media signature.
pub fn image_data(bytes: &[u8]) -> Option<std::sync::Arc<str>> {
    use base64ct::{Base64, Encoding};
    let mime = image_mime(bytes)?;
    Some(format!("data:{mime};base64,{}", Base64::encode_string(bytes)).into())
}

/// Supported image format from the bytes, independent of file extension.
pub fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "image/gif"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        return None;
    };
    Some(mime)
}

fn message_parts(message: &ChatMessage, protocol: AiProtocol) -> Vec<Json> {
    let text = |s: &str| Json::String(s.to_owned());
    let kind = if protocol == AiProtocol::Responses {
        "input_text"
    } else {
        "text"
    };
    let mut parts = vec![Json::object([
        ("type", text(kind)),
        ("text", text(&message.content)),
    ])];
    for uri in &message.images {
        let Some((mime, data)) = uri
            .strip_prefix("data:")
            .and_then(|s| s.split_once(";base64,"))
        else {
            continue;
        };
        parts.push(match protocol {
            AiProtocol::ChatCompletions => Json::object([
                ("type", text("image_url")),
                ("image_url", Json::object([("url", text(uri))])),
            ]),
            AiProtocol::Messages => Json::object([
                ("type", text("image")),
                (
                    "source",
                    Json::object([
                        ("type", text("base64")),
                        ("media_type", text(mime)),
                        ("data", text(data)),
                    ]),
                ),
            ]),
            AiProtocol::Responses => {
                Json::object([("type", text("input_image")), ("image_url", text(uri))])
            }
            AiProtocol::Interactions => Json::object([
                ("type", text("image")),
                ("mime_type", text(mime)),
                ("data", text(data)),
            ]),
        });
    }
    parts
}

/// 对话中的一条消息。
#[derive(Clone, PartialEq, Eq)]
pub struct ChatMessage {
    /// 角色：`system`、`user`、`assistant` 或 `tool`。
    pub role: &'static str,
    /// 消息文字。
    pub content: String,
    /// 助手消息请求的工具调用；其他角色为空。
    pub calls: Vec<ToolCall>,
    /// 工具结果对应的调用编号（`role == "tool"`）。
    pub tool_call_id: Option<String>,
    /// Immutable, explicitly attached image data URLs for multimodal providers.
    pub images: Vec<std::sync::Arc<str>>,
    /// Protocol that produced the replay items. Older sessions used Responses exclusively.
    pub replay_protocol: AiProtocol,
    /// Provider-native items required for a stateless follow-up.
    pub response_items: Vec<String>,
}

impl ChatMessage {
    /// 创建一条消息。
    pub fn new(role: &'static str, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            calls: Vec::new(),
            tool_call_id: None,
            replay_protocol: AiProtocol::Responses,
            response_items: Vec::new(),
            images: Vec::new(),
        }
    }

    /// 创建一条请求了工具的助手消息：文字可能为空。
    pub fn assistant_calls(content: impl Into<String>, calls: Vec<ToolCall>) -> Self {
        Self {
            role: "assistant",
            content: content.into(),
            calls,
            tool_call_id: None,
            replay_protocol: AiProtocol::Responses,
            response_items: Vec::new(),
            images: Vec::new(),
        }
    }

    /// 创建一条工具结果消息，对应编号 `id` 的调用。
    pub fn tool_result(id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: "tool",
            content: content.into(),
            calls: Vec::new(),
            tool_call_id: Some(id.into()),
            replay_protocol: AiProtocol::Responses,
            response_items: Vec::new(),
            images: Vec::new(),
        }
    }
}

/// 以多轮对话请求模型，返回最后一轮生成的文本。
///
/// 与 [`complete`] 一样通过 `curl` 发送，网址、请求头和正文经标准输入传入，密钥不出现在命令行。
/// 会等待网络，应在后台线程调用，可经 `cancel` 取消。四种协议都接受多条消息：Chat Completions
/// 和 Messages 使用角色消息，Responses 和 Interactions 使用各自的原生条目。
///
/// # Errors
///
/// 请求未完成、服务器返回错误或响应中没有文本时返回 [`AiError`]。
pub fn chat(
    endpoint: &Endpoint,
    messages: &[ChatMessage],
    mut curl: Command,
    cancel: &Cancel,
) -> Result<String, AiError> {
    let config = chat_config(endpoint, messages);
    curl.args(RESPONSE_ARGS)
        .args(["--max-time", &endpoint.timeout.to_string()])
        .args(["--proto", "=http,https"])
        .args(["--config", "-"])
        .stderr(Stdio::piped());
    let timeout = Duration::from_secs(endpoint.timeout) + TIMEOUT_GRACE;
    let output = process::run(&mut curl, config.into_bytes(), timeout, cancel).map_err(|e| {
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
    let text = reply
        .as_ref()
        .and_then(|r| reply_text(endpoint.protocol, r));
    let text = without_thinking(&text.unwrap_or_default())
        .trim()
        .to_owned();
    if text.is_empty() {
        return Err(AiError::Empty);
    }
    Ok(text)
}

/// 以流式响应的方式请求模型，生成途中每收到一段文本就调用一次 `on_delta`，返回完整文本。
///
/// 与 [`chat`] 相同，只是正文里要求服务器按 SSE 逐段返回，并用 `curl --no-buffer` 立即读出。
///
/// # Errors
///
/// 同 [`chat`]。
pub fn chat_stream(
    endpoint: &Endpoint,
    messages: &[ChatMessage],
    curl: Command,
    cancel: &Cancel,
    on_delta: std::sync::Arc<dyn Fn(&str) + Send + Sync>,
) -> Result<String, AiError> {
    Ok(chat_tools(endpoint, messages, &[], curl, cancel, on_delta)?.text)
}

/// 以流式响应的方式请求模型，同时接受模型请求的工具调用，返回文字和调用列表。
///
/// 工具按协议各自的写法发送：Chat Completions 的 `tools[].function`、Messages 的
/// `tools[].input_schema`、Responses 的 `tools[].parameters`。调用在流式事件里逐段到达，按到达的
/// 顺序拼成完整的参数 JSON。Interactions 通过有序步骤回放签名、函数调用和结果。
///
/// # Errors
///
/// 请求未完成、服务器返回错误，或既没有文字也没有工具调用时返回 [`AiError`]。
pub fn chat_tools(
    endpoint: &Endpoint,
    messages: &[ChatMessage],
    tools: &[ToolDef],
    curl: Command,
    cancel: &Cancel,
    on_delta: std::sync::Arc<dyn Fn(&str) + Send + Sync>,
) -> Result<Reply, AiError> {
    stream_tools(endpoint, messages, tools, curl, cancel, on_delta, None)
}

/// Observer for a provider-hosted tool item and its completion flag.
pub type HostedToolObserver = std::sync::Arc<dyn Fn(&Json, bool) + Send + Sync>;

/// 流式事件里拼装中的一次工具调用。
#[derive(Debug, Default)]
struct CallSlot {
    /// 区分各次调用的键：Chat Completions 和 Messages 用块的序号，Responses 用条目编号。
    key: String,
    /// 调用编号。
    id: String,
    /// 工具名。
    name: String,
    /// 参数的 JSON 文本，逐段拼接。
    arguments: String,
}

/// 拼装中的工具调用：按首次出现的顺序保存。
#[derive(Debug, Default)]
struct Calls {
    slots: Vec<CallSlot>,
}

impl Calls {
    /// 取出 `key` 对应的调用，没有时新建一个排在末尾。
    fn slot(&mut self, key: &str) -> &mut CallSlot {
        let at = self.slots.iter().position(|slot| slot.key == key);
        let at = match at {
            Some(at) => at,
            None => {
                self.slots.push(CallSlot {
                    key: key.to_owned(),
                    ..CallSlot::default()
                });
                self.slots.len() - 1
            }
        };
        &mut self.slots[at]
    }

    /// 从一条流式事件中吸收工具调用的增量。
    fn absorb(&mut self, protocol: AiProtocol, json: &Json) {
        let text = |value: &Json| value.as_str().map(str::to_owned).unwrap_or_default();
        match protocol {
            // 增量在 `choices[0].delta.tool_calls[]` 里：第一段带编号和名称，之后只带参数的片段。
            AiProtocol::ChatCompletions => {
                let Some(choice) = json
                    .get("choices")
                    .and_then(Json::as_array)
                    .and_then(|choices| choices.first())
                else {
                    return;
                };
                let Some(list) = choice
                    .get("delta")
                    .and_then(|delta| delta.get("tool_calls"))
                    .and_then(Json::as_array)
                else {
                    return;
                };
                for call in list {
                    let index = call
                        .get("index")
                        .and_then(Json::as_number)
                        .map_or(0, |index| index.max(0.0) as u64);
                    let slot = self.slot(&format!("index:{index}"));
                    if let Some(id) = call.get("id").and_then(Json::as_str) {
                        slot.id = id.to_owned();
                    }
                    let Some(function) = call.get("function") else {
                        continue;
                    };
                    if let Some(name) = function.get("name").and_then(Json::as_str)
                        && slot.name.is_empty()
                    {
                        slot.name = name.to_owned();
                    }
                    if let Some(arguments) = function.get("arguments") {
                        slot.arguments.push_str(&match arguments.as_str() {
                            Some(arguments) => arguments.to_owned(),
                            None => arguments.compact(),
                        });
                    }
                }
            }
            // `content_block_start` 带编号和名称，`content_block_delta` 带参数的片段。
            AiProtocol::Messages => match json.get("type").and_then(Json::as_str) {
                Some("content_block_start") => {
                    let Some(block) = json.get("content_block") else {
                        return;
                    };
                    if block.get("type").and_then(Json::as_str) != Some("tool_use") {
                        return;
                    }
                    let index = json
                        .get("index")
                        .and_then(Json::as_number)
                        .map_or(0, |index| index.max(0.0) as u64);
                    let slot = self.slot(&format!("index:{index}"));
                    slot.id = block
                        .get("id")
                        .and_then(Json::as_str)
                        .map_or_else(|| slot.id.clone(), str::to_owned);
                    slot.name = block
                        .get("name")
                        .and_then(Json::as_str)
                        .map_or_else(|| slot.name.clone(), str::to_owned);
                    // 少数接口在这里就给出完整参数：只在流式片段还没到时作为起点。
                    if let Some(input @ Json::Object(_)) = block.get("input")
                        && input.compact() != "{}"
                    {
                        slot.arguments = input.compact();
                    }
                }
                Some("content_block_delta") => {
                    let Some(delta) = json.get("delta") else {
                        return;
                    };
                    if delta.get("type").and_then(Json::as_str) != Some("input_json_delta") {
                        return;
                    }
                    let index = json
                        .get("index")
                        .and_then(Json::as_number)
                        .map_or(0, |index| index.max(0.0) as u64);
                    let partial = delta
                        .get("partial_json")
                        .and_then(Json::as_str)
                        .unwrap_or("");
                    if partial.is_empty() {
                        return;
                    }
                    self.slot(&format!("index:{index}"))
                        .arguments
                        .push_str(partial);
                }
                _ => {}
            },
            // `output_item.added` 给出条目，`function_call_arguments.delta` 按条目编号给出片段。
            AiProtocol::Responses => match json.get("type").and_then(Json::as_str) {
                Some("response.output_item.added") => {
                    let Some(item) = json.get("item") else {
                        return;
                    };
                    if item.get("type").and_then(Json::as_str) != Some("function_call") {
                        return;
                    }
                    let key = item
                        .get("id")
                        .and_then(Json::as_str)
                        .or_else(|| item.get("call_id").and_then(Json::as_str))
                        .unwrap_or_default()
                        .to_owned();
                    let slot = self.slot(&key);
                    slot.id = item
                        .get("call_id")
                        .and_then(Json::as_str)
                        .or_else(|| item.get("id").and_then(Json::as_str))
                        .map_or_else(|| slot.id.clone(), str::to_owned);
                    slot.name = item
                        .get("name")
                        .and_then(Json::as_str)
                        .map_or_else(|| slot.name.clone(), str::to_owned);
                    if let Some(arguments) = item.get("arguments") {
                        slot.arguments.push_str(&text(arguments));
                    }
                }
                Some("response.function_call_arguments.delta") => {
                    let Some(key) = json.get("item_id").and_then(Json::as_str) else {
                        return;
                    };
                    let Some(delta) = json.get("delta").and_then(Json::as_str) else {
                        return;
                    };
                    self.slot(key).arguments.push_str(delta);
                }
                Some("response.output_item.done") => {
                    // 结束时给出完整的参数：以它为准，覆盖逐段拼出的结果。
                    let Some(item) = json.get("item") else {
                        return;
                    };
                    if item.get("type").and_then(Json::as_str) != Some("function_call") {
                        return;
                    }
                    let key = item
                        .get("id")
                        .and_then(Json::as_str)
                        .or_else(|| item.get("call_id").and_then(Json::as_str))
                        .unwrap_or_default()
                        .to_owned();
                    if let Some(arguments) = item.get("arguments").and_then(Json::as_str) {
                        self.slot(&key).arguments = arguments.to_owned();
                    }
                }
                _ => {}
            },
            AiProtocol::Interactions => {}
        }
    }

    /// 返回拼好的调用，跳过没有名称的（多为非工具事件）。
    fn finish(&self) -> Vec<ToolCall> {
        self.slots
            .iter()
            .filter(|slot| !slot.name.is_empty())
            .enumerate()
            .map(|(index, slot)| ToolCall {
                id: match slot.id.is_empty() {
                    true => format!("call_{index}"),
                    false => slot.id.clone(),
                },
                name: slot.name.clone(),
                arguments: match slot.arguments.trim().is_empty() {
                    true => "{}".to_owned(),
                    false => slot.arguments.clone(),
                },
            })
            .collect()
    }
}

/// 从一条流式事件中取出增量文本；不是文本增量时返回 `None`。
fn stream_delta(protocol: AiProtocol, json: &Json) -> Option<String> {
    let parts: Vec<&str> = match protocol {
        AiProtocol::ChatCompletions => {
            let choice = json.get("choices")?.as_array()?.first()?;
            let delta = choice.get("delta")?;
            match delta.get("content")?.as_str() {
                Some(text) => vec![text],
                None => delta
                    .get("content")?
                    .as_array()?
                    .iter()
                    .filter_map(|part| part.get("text")?.as_str())
                    .collect(),
            }
        }
        AiProtocol::Messages => {
            if json.get("type").and_then(Json::as_str) != Some("content_block_delta") {
                return None;
            }
            vec![json.get("delta")?.get("text")?.as_str()?]
        }
        AiProtocol::Responses => {
            if json.get("type").and_then(Json::as_str) != Some("response.output_text.delta") {
                return None;
            }
            vec![json.get("delta")?.as_str()?]
        }
        AiProtocol::Interactions => return None,
    };
    let text = parts.concat();
    (!text.is_empty()).then_some(text)
}

/// 构造多轮对话的 `curl` 配置。
fn chat_config(endpoint: &Endpoint, messages: &[ChatMessage]) -> String {
    chat_config_with(endpoint, messages, &[], false)
}

/// 构造多轮对话的 `curl` 配置；`stream` 为真时正文里要求流式响应，`tools` 是允许模型调用的工具。
fn chat_config_with(
    endpoint: &Endpoint,
    messages: &[ChatMessage],
    tools: &[ToolDef],
    stream: bool,
) -> String {
    let (path, body) = chat_request_with(endpoint, messages, tools, stream);
    let mut config = String::new();
    if !endpoint.verify_certificate {
        config.push_str("insecure\n");
    }
    option(&mut config, "url", &format!("{}{path}", endpoint.base_url));
    let configured = |name: &str| {
        endpoint
            .headers
            .keys()
            .any(|n| n.eq_ignore_ascii_case(name))
    };
    let builtin = [("Content-Type", "application/json".to_owned())]
        .into_iter()
        .chain(headers(endpoint))
        .filter(|(name, _)| !configured(name));
    let custom = (endpoint.headers.iter()).map(|(name, value)| (name.as_str(), value.clone()));
    for (name, value) in builtin.chain(custom) {
        option(&mut config, "header", &format!("{name}: {value}"));
    }
    option(&mut config, "data-binary", &body.compact());
    config
}

/// 返回多轮对话请求的路径和正文；`stream` 为真时要求服务器按 SSE 分段返回，`tools` 为空时不发送
/// 工具定义（模型只能按文本约定请求工具）。
fn chat_request_with(
    endpoint: &Endpoint,
    messages: &[ChatMessage],
    tools: &[ToolDef],
    stream: bool,
) -> (&'static str, Json) {
    let text = |s: &str| Json::String(s.to_owned());
    let model = ("model", text(&endpoint.model));
    match endpoint.protocol {
        AiProtocol::ChatCompletions => {
            let list = Json::Array(
                messages
                    .iter()
                    .map(|m| openai_message(endpoint, m))
                    .collect(),
            );
            let mut fields = vec![model, ("messages", list)];
            if !tools.is_empty() {
                fields.push((
                    "tools",
                    Json::Array(tools.iter().map(openai_tool).collect()),
                ));
            }
            fields.extend(thinking_fields(endpoint));
            if stream {
                fields.push((
                    "stream_options",
                    Json::object([("include_usage", Json::Bool(true))]),
                ));
                fields.push(("stream", Json::Bool(true)));
            }
            ("/chat/completions", Json::object(fields))
        }
        AiProtocol::Messages => {
            let system = messages
                .iter()
                .filter(|m| m.role == "system")
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n\n");
            let list = Json::Array(
                messages
                    .iter()
                    .filter(|m| m.role != "system")
                    .map(anthropic_message)
                    .collect(),
            );
            let max_tokens = endpoint.output_allowance() as f64;
            let mut fields = vec![
                model,
                ("max_tokens", Json::Number(max_tokens)),
                ("system", text(&system)),
                ("messages", list),
            ];
            if !tools.is_empty() {
                fields.push((
                    "tools",
                    Json::Array(tools.iter().map(anthropic_tool).collect()),
                ));
            }
            fields.extend(thinking_fields(endpoint));
            if stream {
                fields.push(("stream", Json::Bool(true)));
            }
            ("/messages", Json::object(fields))
        }
        AiProtocol::Responses => {
            // 有工具调用时 `input` 按条目数组发送：消息、函数调用和函数结果各自成条。
            let items = messages.iter().flat_map(responses_item).collect::<Vec<_>>();
            let mut fields = vec![
                model,
                ("input", Json::Array(items)),
                ("store", Json::Bool(false)),
                (
                    "include",
                    Json::Array(if tools.iter().any(|t| t.name == "web_search") {
                        vec![
                            text("reasoning.encrypted_content"),
                            text("web_search_call.action.sources"),
                        ]
                    } else {
                        vec![text("reasoning.encrypted_content")]
                    }),
                ),
            ];
            if !tools.is_empty() {
                fields.push((
                    "tools",
                    Json::Array(tools.iter().map(responses_tool).collect()),
                ));
            }
            fields.extend(thinking_fields(endpoint));
            if stream {
                fields.push(("stream", Json::Bool(true)));
            }
            ("/responses", Json::object(fields))
        }
        AiProtocol::Interactions => (
            "/interactions",
            interactions::request(endpoint, messages, tools, stream),
        ),
    }
}

/// Chat Completions 协议里的一条消息：工具结果带调用编号，助手消息带 `tool_calls`。
fn openai_message(endpoint: &Endpoint, message: &ChatMessage) -> Json {
    let text = |s: &str| Json::String(s.to_owned());
    let role = ("role", text(message.role));
    match message.role {
        "tool" => Json::object([
            role,
            (
                "tool_call_id",
                text(message.tool_call_id.as_deref().unwrap_or("")),
            ),
            ("content", text(&message.content)),
        ]),
        "assistant" if !message.calls.is_empty() => {
            let calls = message
                .calls
                .iter()
                .map(|call| {
                    Json::object([
                        ("id", text(&call.id)),
                        ("type", text("function")),
                        (
                            "function",
                            Json::object([
                                ("name", text(&call.name)),
                                ("arguments", text(&call.arguments)),
                            ]),
                        ),
                    ])
                })
                .collect::<Vec<_>>();
            let mut fields = vec![
                role,
                ("content", text(&message.content)),
                ("tool_calls", Json::Array(calls)),
            ];
            if let Some(value) = replay::reasoning(endpoint, message) {
                fields.push(("reasoning_content", Json::String(value)));
            }
            Json::object(fields)
        }
        "user" if !message.images.is_empty() => Json::object([
            role,
            (
                "content",
                Json::Array(message_parts(message, AiProtocol::ChatCompletions)),
            ),
        ]),
        _ => Json::object([role, ("content", text(&message.content))]),
    }
}

/// Chat Completions 协议的工具定义。
fn openai_tool(tool: &ToolDef) -> Json {
    let text = |s: &str| Json::String(s.to_owned());
    Json::object([
        ("type", text("function")),
        (
            "function",
            Json::object([
                ("name", text(&tool.name)),
                ("description", text(&tool.description)),
                ("parameters", tool.schema.clone()),
            ]),
        ),
    ])
}

/// Messages 协议里的一条消息：工具结果和 `tool_use` 都写成内容块，角色归到 user 或 assistant。
fn anthropic_message(message: &ChatMessage) -> Json {
    let text = |s: &str| Json::String(s.to_owned());
    let role = match message.role {
        "assistant" => "assistant",
        _ => "user",
    };
    if role == "assistant"
        && message.replay_protocol == AiProtocol::Messages
        && !message.response_items.is_empty()
    {
        return Json::object([
            ("role", text(role)),
            (
                "content",
                Json::Array(
                    message
                        .response_items
                        .iter()
                        .filter_map(|item| Json::parse(item))
                        .collect(),
                ),
            ),
        ]);
    }
    if role == "user" && !message.images.is_empty() {
        return Json::object([
            ("role", text(role)),
            (
                "content",
                Json::Array(message_parts(message, AiProtocol::Messages)),
            ),
        ]);
    }
    let mut blocks = Vec::new();
    if message.role == "tool" {
        blocks.push(Json::object([
            ("type", text("tool_result")),
            (
                "tool_use_id",
                text(message.tool_call_id.as_deref().unwrap_or("")),
            ),
            ("content", text(&message.content)),
        ]));
    } else {
        if !message.content.is_empty() {
            blocks.push(Json::object([
                ("type", text("text")),
                ("text", text(&message.content)),
            ]));
        }
        for call in &message.calls {
            blocks.push(Json::object([
                ("type", text("tool_use")),
                ("id", text(&call.id)),
                ("name", text(&call.name)),
                ("input", tool_input(&call.arguments)),
            ]));
        }
    }
    Json::object([("role", text(role)), ("content", Json::Array(blocks))])
}

/// Messages 协议的工具定义：参数的 Schema 写在 `input_schema` 里。
fn anthropic_tool(tool: &ToolDef) -> Json {
    let text = |s: &str| Json::String(s.to_owned());
    Json::object([
        ("name", text(&tool.name)),
        ("description", text(&tool.description)),
        ("input_schema", tool.schema.clone()),
    ])
}

/// Responses 协议里的一条消息展开成的输入条目。
fn responses_item(message: &ChatMessage) -> Vec<Json> {
    if message.role == "user" && !message.images.is_empty() {
        return vec![Json::object([
            ("role", Json::String("user".into())),
            (
                "content",
                Json::Array(message_parts(message, AiProtocol::Responses)),
            ),
        ])];
    }
    if message.replay_protocol == AiProtocol::Responses && !message.response_items.is_empty() {
        return message
            .response_items
            .iter()
            .filter_map(|item| Json::parse(item))
            .collect();
    }
    let text = |s: &str| Json::String(s.to_owned());
    if message.role == "tool" {
        return vec![Json::object([
            ("type", text("function_call_output")),
            (
                "call_id",
                text(message.tool_call_id.as_deref().unwrap_or("")),
            ),
            ("output", text(&message.content)),
        ])];
    }
    let mut items = Vec::new();
    // 助手请求工具的那一轮：文字单独一条，每次调用以 `function_call` 回放，参数原样带上。
    for call in &message.calls {
        items.push(Json::object([
            ("type", text("function_call")),
            ("call_id", text(&call.id)),
            ("name", text(&call.name)),
            ("arguments", text(&call.arguments)),
        ]));
    }
    let role = match message.role {
        "assistant" => "assistant",
        "system" => "system",
        _ => "user",
    };
    if !message.content.is_empty() || items.is_empty() {
        let kind = if role == "assistant" {
            "output_text"
        } else {
            "input_text"
        };
        items.insert(
            0,
            Json::object([
                ("type", text("message")),
                ("role", text(role)),
                (
                    "content",
                    Json::Array(vec![Json::object([
                        ("type", text(kind)),
                        ("text", text(&message.content)),
                    ])]),
                ),
            ]),
        );
    }
    items
}

/// Responses 协议的工具定义。
fn responses_tool(tool: &ToolDef) -> Json {
    if tool.name == "web_search" {
        return Json::object([("type", Json::String("web_search".into()))]);
    }
    let text = |s: &str| Json::String(s.to_owned());
    Json::object([
        ("type", text("function")),
        ("name", text(&tool.name)),
        ("description", text(&tool.description)),
        ("parameters", tool.schema.clone()),
        ("strict", Json::Bool(false)),
    ])
}

/// 把工具调用的参数文本换成 JSON 对象；解析不出对象时给一个空对象，由工具报告缺少参数。
fn tool_input(arguments: &str) -> Json {
    match Json::parse(arguments) {
        Some(value @ Json::Object(_)) => value,
        _ => Json::object(std::iter::empty::<(&str, Json)>()),
    }
}

/// 返回请求的路径（接在接口地址之后）和正文；`system` 为空时不带系统指示。
fn request(endpoint: &Endpoint, system: &str, input: &str) -> (&'static str, Json) {
    let text = |s: &str| Json::String(s.to_owned());
    let model = ("model", text(&endpoint.model));
    let message = |role: &str, content: &str| {
        Json::object([("role", text(role)), ("content", text(content))])
    };
    let instruction = |key| (!system.is_empty()).then(|| (key, text(system)));
    let (path, mut fields) = match endpoint.protocol {
        AiProtocol::ChatCompletions => {
            let messages = (!system.is_empty()).then(|| message("system", system));
            let messages = Json::Array(
                messages
                    .into_iter()
                    .chain([message("user", input)])
                    .collect(),
            );
            ("/chat/completions", vec![model, ("messages", messages)])
        }
        AiProtocol::Responses => {
            // 不要求服务器保存对话：只请求一次，保存的内容只有仓库的改动。
            let mut fields = vec![model, ("input", text(input)), ("store", Json::Bool(false))];
            fields.extend(instruction("instructions"));
            ("/responses", fields)
        }
        AiProtocol::Messages => {
            let max_tokens = endpoint.output_allowance() as f64;
            let mut fields = vec![
                model,
                ("max_tokens", Json::Number(max_tokens)),
                ("messages", Json::Array(vec![message("user", input)])),
            ];
            fields.extend(instruction("system"));
            ("/messages", fields)
        }
        AiProtocol::Interactions => {
            let mut fields = vec![model, ("input", text(input))];
            fields.extend(instruction("system_instruction"));
            ("/interactions", fields)
        }
    };
    fields.extend(thinking_fields(endpoint));
    (path, Json::object(fields))
}

fn thinking_fields(endpoint: &Endpoint) -> Vec<(&'static str, Json)> {
    let text = |s: &str| Json::String(s.to_owned());
    let mut fields = Vec::new();
    match endpoint.thinking {
        None => {
            if let Some(effort) = endpoint.effort.as_deref() {
                fields.push(match endpoint.protocol {
                    AiProtocol::ChatCompletions => ("reasoning_effort", text(effort)),
                    AiProtocol::Responses => {
                        ("reasoning", Json::object([("effort", text(effort))]))
                    }
                    AiProtocol::Messages => {
                        ("output_config", Json::object([("effort", text(effort))]))
                    }
                    AiProtocol::Interactions => (
                        "generation_config",
                        Json::object([("thinking_level", text(effort))]),
                    ),
                });
            }
        }
        Some(ThinkingRequest::Effort(level)) => {
            if endpoint.protocol == AiProtocol::ChatCompletions
                && winc_config::ModelThinking::deepseek_switch(&endpoint.model)
            {
                let kind = if level == ThinkingLevel::Off {
                    "disabled"
                } else {
                    "enabled"
                };
                fields.push(("thinking", Json::object([("type", text(kind))])));
                if level == ThinkingLevel::Off {
                    return fields;
                }
            }
            if let Some(effort) = level.effort() {
                fields.push(if endpoint.protocol == AiProtocol::Responses {
                    ("reasoning", Json::object([("effort", text(effort))]))
                } else {
                    ("reasoning_effort", text(effort))
                });
            }
        }
        Some(ThinkingRequest::Adaptive(level)) => {
            let kind = match level {
                ThinkingLevel::Off => "disabled",
                ThinkingLevel::BetweenTools => "between_tools",
                _ => "adaptive",
            };
            fields.push(("thinking", Json::object([("type", text(kind))])));
            if kind == "adaptive"
                && let Some(effort) = level.effort()
            {
                fields.push(("output_config", Json::object([("effort", text(effort))])));
            }
        }
        Some(ThinkingRequest::Budget(budget)) => {
            let thinking = match budget {
                Some(tokens) => Json::object([
                    ("type", text("enabled")),
                    ("budget_tokens", Json::Number(f64::from(tokens))),
                ]),
                None => Json::object([("type", text("disabled"))]),
            };
            fields.push(("thinking", thinking));
        }
        Some(ThinkingRequest::Level(level)) => fields.push((
            "generation_config",
            Json::object([("thinking_level", text(level.key()))]),
        )),
        Some(ThinkingRequest::Toggle(on)) => fields.push(("enable_thinking", Json::Bool(on))),
    }
    fields
}

/// 返回随协议而定的请求头；没有密钥时不包含认证请求头。
fn headers(endpoint: &Endpoint) -> Vec<(&'static str, String)> {
    let key = endpoint.api_key.clone().filter(|key| !key.is_empty());
    match endpoint.protocol {
        AiProtocol::ChatCompletions | AiProtocol::Responses => key
            .map(|key| ("Authorization", format!("Bearer {key}")))
            .into_iter()
            .collect(),
        AiProtocol::Messages => {
            let version = ("anthropic-version", ANTHROPIC_VERSION.to_owned());
            key.map(|key| ("x-api-key", key))
                .into_iter()
                .chain([version])
                .collect()
        }
        AiProtocol::Interactions => key.map(|key| ("x-goog-api-key", key)).into_iter().collect(),
    }
}

/// 从成功的响应中取出生成的文本；分为多段时按顺序拼接。
fn reply_text(protocol: AiProtocol, reply: &Json) -> Option<String> {
    let parts: Vec<&str> = match protocol {
        // 内容通常是字符串，部分兼容接口以分段的数组返回。
        AiProtocol::ChatCompletions => {
            let choice = reply.get("choices")?.as_array()?.first()?;
            let content = choice.get("message")?.get("content")?;
            match content.as_str() {
                Some(text) => vec![text],
                None => items(choice.get("message")?, "content", "text")
                    .filter_map(|part| part.get("text")?.as_str())
                    .collect(),
            }
        }
        AiProtocol::Responses => items(reply, "output", "message")
            .flat_map(|message| items(message, "content", "output_text"))
            .filter_map(|part| part.get("text")?.as_str())
            .collect(),
        AiProtocol::Messages => items(reply, "content", "text")
            .filter_map(|part| part.get("text")?.as_str())
            .collect(),
        // 文本在 `model_output` 步骤的内容中；早期版本的响应直接放在 `outputs` 中。
        AiProtocol::Interactions => items(reply, "steps", "model_output")
            .flat_map(|step| items(step, "content", "text"))
            .chain(items(reply, "outputs", "text"))
            .filter_map(|part| part.get("text")?.as_str())
            .collect(),
    };
    Some(parts.concat())
}

/// 返回 `json` 的数组 `key` 中 `type` 为 `kind` 的各项。
fn items<'a>(json: &'a Json, key: &str, kind: &'a str) -> impl Iterator<Item = &'a Json> {
    let list = json.get(key).and_then(Json::as_array).unwrap_or_default();
    list.iter()
        .filter(move |item| item.get("type").and_then(Json::as_str) == Some(kind))
}

/// 返回错误响应中的说明：四种协议都写在 `error.message`，部分兼容接口写在顶层的 `message`。
fn error_message(reply: &Json) -> Option<String> {
    let message = (reply.get("error").and_then(|e| e.get("message")))
        .or_else(|| reply.get("message"))?
        .as_str()?
        .trim();
    (!message.is_empty()).then(|| message.to_owned())
}

/// 去掉推理模型写在正文开头的 `<think>…</think>` 段。
pub fn without_thinking(text: &str) -> &str {
    let trimmed = text.trim_start();
    match trimmed.strip_prefix("<think>") {
        Some(rest) => rest
            .find("</think>")
            .map_or("", |end| &rest[end + "</think>".len()..]),
        None => text,
    }
}

/// 在 `curl` 配置 `out` 的末尾写入一行选项 `name = "value"`：值中的 `\`、`"` 和换行按配置文件
/// 的规则转义。
#[cfg(test)]
mod tests;

/// Extract HTTP citations from search results and provider output annotations.
pub fn web_sources(item: &Json) -> Vec<(String, String)> {
    fn visit(value: &Json, out: &mut Vec<(String, String)>) {
        if out.len() >= 24 {
            return;
        }
        match value {
            Json::Array(list) => {
                for v in list {
                    visit(v, out);
                }
            }
            Json::Object(map) => {
                if let Some(url) = map
                    .get("url")
                    .and_then(Json::as_str)
                    .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
                    && !out.iter().any(|(_, u)| u == url)
                {
                    let title = map.get("title").and_then(Json::as_str).unwrap_or(url);
                    out.push((title.to_owned(), url.to_owned()));
                }
                for key in [
                    "content",
                    "annotations",
                    "action",
                    "sources",
                    "results",
                    "url_citation",
                ] {
                    if let Some(v) = map.get(key) {
                        visit(v, out);
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    visit(item, &mut out);
    out
}
