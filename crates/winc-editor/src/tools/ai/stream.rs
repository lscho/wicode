//! Transport and completion boundaries for streaming model replies.
use super::*;
use std::sync::Arc;

/// A misbehaving server must not hold an Agent turn open indefinitely.
const MAX_STREAM_SECONDS: u64 = 30 * 60;
const CONNECT_SECONDS: u64 = 30;

/// Stream assistant text and provider-hosted search activity for the editor agent.
///
/// # Errors
///
/// Returns the same transport, protocol and empty-reply errors as [`chat_tools`].
pub fn stream_tools(
    endpoint: &Endpoint,
    messages: &[ChatMessage],
    tools: &[ToolDef],
    mut curl: Command,
    cancel: &Cancel,
    on_delta: std::sync::Arc<dyn Fn(&str) + Send + Sync>,
    on_hosted: Option<HostedToolObserver>,
) -> Result<Reply, AiError> {
    let config = chat_config_with(endpoint, messages, tools, true);
    let total = endpoint
        .stream_idle_timeout
        .map_or(endpoint.timeout, |_| MAX_STREAM_SECONDS);
    let idle = endpoint
        .stream_idle_timeout
        .map(|seconds| Arc::new(process::IdleTimeout::new(Duration::from_secs(seconds))));
    curl.args(RESPONSE_ARGS)
        .arg("--no-buffer")
        .args(["--connect-timeout", &CONNECT_SECONDS.to_string()])
        .args(["--max-time", &total.to_string()])
        .args(["--proto", "=http,https"])
        .args(["--config", "-"])
        .stderr(Stdio::piped());
    let timeout = Duration::from_secs(total) + TIMEOUT_GRACE;

    // 收到的字节可能把一行切开：攒在缓冲里，只在换行处解析完整的一行。
    let stream = std::sync::Arc::new(std::sync::Mutex::new(ReplyStream {
        on_hosted,
        ..Default::default()
    }));
    let watch = {
        let protocol = endpoint.protocol;
        let idle = idle.clone();
        let stream = std::sync::Arc::clone(&stream);
        let on_delta = std::sync::Arc::clone(&on_delta);
        move |chunk: &[u8]| {
            let mut stream = stream
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if stream.feed(protocol, chunk, &*on_delta)
                && let Some(idle) = &idle
            {
                idle.progress();
            }
        }
    };
    let output = process::run_with_streams(
        &mut curl,
        config.into_bytes(),
        timeout,
        cancel,
        [Some(std::sync::Arc::new(watch)), None],
        idle.as_deref(),
    )
    .map_err(|e| {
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
    if !(200..300).contains(&response.status) {
        let error = Json::parse(&String::from_utf8_lossy(&response.body));
        return Err(AiError::Status(
            response.status,
            error.as_ref().and_then(error_message),
        ));
    }
    let mut stream = stream
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    stream.feed(endpoint.protocol, b"\n", &*on_delta);
    if let Some(error) = stream.error.take() {
        return Err(AiError::Status(response.status, Some(error)));
    }
    if endpoint.protocol == AiProtocol::Interactions {
        // Some compatible services return a complete JSON response even when streaming was requested.
        if let Some(json) = std::str::from_utf8(&response.body)
            .ok()
            .and_then(Json::parse)
        {
            if let Some(error) = error_message(&json) {
                return Err(AiError::Status(response.status, Some(error)));
            }
            let reply = interactions::complete(&json)?;
            if !reply.text.is_empty() {
                on_delta(&reply.text);
            }
            return Ok(reply);
        }
        let tokens = stream.tokens;
        return stream.interactions.reply(tokens);
    }
    // An HTTP 200 with a clean EOF can still end halfway through a tool call.
    // Do not execute assembled arguments until the provider finishes the reply.
    if !stream.finished || stream.truncated {
        return Err(AiError::Incomplete);
    }
    if endpoint.protocol == AiProtocol::Messages {
        stream.items = stream.blocks.finish()?;
    }
    let calls = stream.calls.finish();
    let text = without_thinking(&stream.text).trim().to_owned();
    if text.is_empty() && calls.is_empty() {
        return Err(AiError::Empty);
    }
    Ok(Reply {
        text,
        calls,
        tokens: stream.tokens,
        response_items: std::mem::take(&mut stream.items),
    })
}

#[derive(Default)]
pub(super) struct ReplyStream {
    pending: Vec<u8>,
    finished: bool,
    truncated: bool,
    pub(super) tokens: Option<usize>,
    input_tokens: usize,
    text: String,
    pub(super) calls: Calls,
    pub(super) items: Vec<String>,
    pub(super) error: Option<String>,
    pub(super) interactions: interactions::Stream,
    pub(super) blocks: messages::Blocks,
    on_hosted: Option<HostedToolObserver>,
    hosted: std::collections::BTreeSet<String>,
}

impl ReplyStream {
    /// Pipe reads can split at any byte, including in the middle of a UTF-8 code point.
    /// Only a model event advances the idle clock. Headers, SSE comments and
    /// ping events can continue arriving even when generation has stalled.
    pub(super) fn feed(&mut self, protocol: AiProtocol, bytes: &[u8], emit: &dyn Fn(&str)) -> bool {
        let mut progress = false;
        for part in bytes.split_inclusive(|byte| *byte == b'\n') {
            self.pending.extend_from_slice(part);
            if part.last() != Some(&b'\n') {
                continue;
            }
            let data = std::str::from_utf8(&self.pending)
                .ok()
                .and_then(|line| line.strip_prefix("data:"))
                .map(str::trim);
            self.finished |= protocol == AiProtocol::ChatCompletions && data == Some("[DONE]");
            let json = data.and_then(Json::parse);
            self.pending.clear();
            let Some(json) = json else { continue };
            let event = json
                .get("type")
                .or_else(|| json.get("event_type"))
                .and_then(Json::as_str);
            if json.as_object().is_some_and(|object| !object.is_empty())
                && !matches!(
                    event,
                    Some("ping" | "keepalive" | "keep_alive" | "heartbeat")
                )
            {
                progress = true;
            }
            match protocol {
                AiProtocol::ChatCompletions => {
                    let reason = json
                        .get("choices")
                        .and_then(Json::as_array)
                        .and_then(|v| v.first())
                        .and_then(|v| v.get("finish_reason"))
                        .and_then(Json::as_str);
                    self.finished |= reason.is_some_and(|s| !s.is_empty());
                    self.truncated |= reason == Some("length");
                }
                AiProtocol::Messages => {
                    self.finished |= event == Some("message_stop");
                    self.truncated |= json
                        .get("delta")
                        .and_then(|v| v.get("stop_reason"))
                        .and_then(Json::as_str)
                        == Some("max_tokens");
                }
                AiProtocol::Responses => self.finished |= event == Some("response.completed"),
                AiProtocol::Interactions => {} // interactions::Stream checks its own completion.
            }
            if matches!(
                event,
                Some("error" | "response.failed" | "response.incomplete")
            ) || json.get("error").is_some()
            {
                let detail = json.get("response").unwrap_or(&json);
                self.error = Some(error_message(detail).unwrap_or_else(|| detail.compact()));
                continue;
            }
            let usage = json
                .get("response")
                .or_else(|| json.get("message"))
                .or_else(|| json.get("interaction"))
                .unwrap_or(&json)
                .get("usage")
                .or_else(|| json.get("usage"));
            if let Some(usage) = usage {
                let number =
                    |key: &str| usage.get(key).and_then(Json::as_number).map(|n| n as usize);
                if let Some(n) = number("input_tokens") {
                    self.input_tokens = n
                        + number("cache_read_input_tokens").unwrap_or(0)
                        + number("cache_creation_input_tokens").unwrap_or(0);
                }
                if let Some(n) = number("total_tokens")
                    .or_else(|| number("output_tokens").map(|out| self.input_tokens + out))
                {
                    self.tokens = Some(n);
                }
            }
            if event == Some("response.output_item.done")
                && let Some(item) = json.get("item")
            {
                self.items.push(item.compact());
            }
            if matches!(
                event,
                Some("response.output_item.added" | "response.output_item.done")
            ) && let Some(item) = json.get("item")
                && item.get("type").and_then(Json::as_str) == Some("web_search_call")
                && let Some(id) = item.get("id").and_then(Json::as_str)
                && let Some(observer) = &self.on_hosted
            {
                if self.hosted.insert(id.to_owned()) {
                    observer(item, false);
                }
                if event == Some("response.output_item.done") {
                    observer(item, true);
                }
            }
            if protocol == AiProtocol::Interactions {
                self.interactions.event(&json, emit);
                continue;
            }
            if protocol == AiProtocol::Messages {
                self.blocks.event(&json);
            }
            if let Some(delta) = stream_delta(protocol, &json) {
                self.text.push_str(&delta);
                emit(&delta);
            }
            self.calls.absorb(protocol, &json);
        }
        progress
    }
}
