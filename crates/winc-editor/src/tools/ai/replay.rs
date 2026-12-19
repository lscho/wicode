//! Opaque tool continuation items. Never render these as an assistant message.
use super::{AiProtocol, ChatMessage, Endpoint, Json, Reply};
use sha2::{Digest, Sha256};
use std::fmt;

fn scope(endpoint: &Endpoint) -> String {
    let mut hash = Sha256::new();
    for component in [
        endpoint.provider_name.as_deref().unwrap_or_default(),
        &endpoint.base_url,
        &endpoint.model,
    ] {
        hash.update((component.len() as u64).to_le_bytes());
        hash.update(component.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

pub(super) fn encode(endpoint: &Endpoint, value: &str) -> String {
    Json::object([
        ("scope", Json::String(scope(endpoint))),
        ("continuation", Json::String(value.to_owned())),
    ])
    .compact()
}

pub(super) fn reasoning(endpoint: &Endpoint, message: &ChatMessage) -> Option<String> {
    if message.replay_protocol != AiProtocol::ChatCompletions
        || endpoint.protocol != message.replay_protocol
    {
        return None;
    }
    let [raw] = message.response_items.as_slice() else {
        return None;
    };
    let item = Json::parse(raw)?;
    (item.get("scope")?.as_str()? == scope(endpoint)).then_some(())?;
    Some(item.get("continuation")?.as_str()?.to_owned())
}

impl fmt::Debug for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reply")
            .field("text", &self.text)
            .field("calls", &self.calls)
            .field("tokens", &self.tokens)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for ChatMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatMessage")
            .field("role", &self.role)
            .field("content", &self.content)
            .field("calls", &self.calls)
            .field("tool_call_id", &self.tool_call_id)
            .field("images", &self.images.len())
            .field("replay_protocol", &self.replay_protocol)
            .finish_non_exhaustive()
    }
}
