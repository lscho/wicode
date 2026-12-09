//! Preserve the order and signatures of Claude content blocks across tool calls.
use super::*;

#[derive(Default)]
pub(super) struct Blocks {
    blocks: BTreeMap<usize, BTreeMap<String, Json>>,
    arguments: BTreeMap<usize, String>,
}

impl Blocks {
    pub(super) fn event(&mut self, event: &Json) {
        let Some(index) = event
            .get("index")
            .and_then(Json::as_number)
            .map(|n| n as usize)
        else {
            return;
        };
        match event.get("type").and_then(Json::as_str) {
            Some("content_block_start") => {
                if let Some(block) = event.get("content_block").and_then(Json::as_object) {
                    self.blocks.insert(index, block.clone());
                }
            }
            Some("content_block_delta") => {
                let Some(delta) = event.get("delta") else {
                    return;
                };
                let key = match delta.get("type").and_then(Json::as_str) {
                    Some("text_delta") => "text",
                    Some("thinking_delta") => "thinking",
                    Some("signature_delta") => "signature",
                    Some("input_json_delta") => {
                        if let Some(part) = delta.get("partial_json").and_then(Json::as_str) {
                            self.arguments.entry(index).or_default().push_str(part);
                        }
                        return;
                    }
                    _ => return,
                };
                if let Some(block) = self.blocks.get_mut(&index)
                    && let Some(part) = delta.get(key).and_then(Json::as_str)
                    && let Json::String(text) = block
                        .entry(key.into())
                        .or_insert_with(|| Json::String(String::new()))
                {
                    text.push_str(part);
                }
            }
            _ => {}
        }
    }

    pub(super) fn finish(&mut self) -> Result<Vec<String>, AiError> {
        let mut items = Vec::new();
        for (index, mut block) in std::mem::take(&mut self.blocks) {
            if let Some(raw) = self.arguments.remove(&index).filter(|s| !s.is_empty()) {
                block.insert(
                    "input".into(),
                    Json::parse(&raw).ok_or(AiError::Send(SendError::Invalid))?,
                );
            }
            items.push(Json::Object(block).compact());
        }
        Ok(items)
    }
}
