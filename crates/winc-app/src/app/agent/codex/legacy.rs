//! Locate an older Winc prompt in the native thread before its turn IDs were
//! recorded locally. Match the whole input prefix, including repeated prompts.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug)]
pub(in crate::app::agent) struct LegacyFork {
    pub(in crate::app::agent) thread: String,
    pub(in crate::app::agent) inputs: Vec<String>,
}

impl LegacyFork {
    pub(in crate::app::agent) fn new(thread: String, inputs: &[ChatMessage]) -> Self {
        Self {
            thread,
            inputs: inputs
                .iter()
                .filter(|m| m.role == "user" && m.tool_call_id.is_none())
                .map(|m| digest(&m.content))
                .collect(),
        }
    }

    pub(super) fn request(&self, rpc: &mut Connection, cursor: Option<&str>) -> Result<(), String> {
        let mut params = vec![
            ("threadId", s(&self.thread)),
            ("sortDirection", s("asc")),
            ("limit", Json::Number(25.0)),
            ("itemsView", s("full")),
        ];
        if let Some(c) = cursor {
            params.push(("cursor", s(c)));
        }
        rpc.request(11, "thread/turns/list", Json::object(params))
    }
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

#[derive(Default)]
pub(super) struct Lookup {
    matched: usize,
    previous: Option<String>,
}

pub(super) enum Page<'a> {
    Native(Option<String>),
    More(&'a str),
    Replay,
}

impl Lookup {
    pub(super) fn page<'a>(&mut self, legacy: &LegacyFork, res: &'a Json) -> Page<'a> {
        let Some(turns) = res.get("data").and_then(Json::as_array) else {
            return Page::Replay;
        };
        for turn in turns {
            let Some(items) = turn.get("items").and_then(Json::as_array) else {
                return Page::Replay;
            };
            let mut first_input = true;
            for item in items.iter().filter(|v| get(v, "type") == "userMessage") {
                let text = item
                    .get("content")
                    .and_then(Json::as_array)
                    .and_then(|a| a.iter().find(|v| get(v, "type") == "text"))
                    .and_then(|v| v.get("text"))
                    .and_then(Json::as_str);
                let Some(expected) = legacy.inputs.get(self.matched) else {
                    return Page::Replay;
                };
                if text.is_none_or(|s| &digest(s) != expected) {
                    return Page::Replay;
                }
                self.matched += 1;
                if self.matched == legacy.inputs.len() {
                    return if first_input {
                        Page::Native(self.previous.clone())
                    } else {
                        Page::Replay
                    };
                }
                first_input = false;
            }
            let id = get(turn, "id");
            if id.is_empty() || get(turn, "status") == "inProgress" {
                return Page::Replay;
            }
            self.previous = Some(id.to_owned());
        }
        res.get("nextCursor")
            .and_then(Json::as_str)
            .map_or(Page::Replay, Page::More)
    }
}

#[cfg(test)]
#[test]
fn legacy_history_checks_duplicate_prompts_across_pages_and_steering_inside_a_turn() {
    let legacy = LegacyFork::new(
        "source".into(),
        &[
            ChatMessage::new("user", "same"),
            ChatMessage::new("user", "same"),
        ],
    );
    let page = |id: &str, texts: &[&str], cursor: Json| {
        let items = texts
            .iter()
            .map(|text| {
                Json::object([
                    ("type", s("userMessage")),
                    (
                        "content",
                        Json::Array(vec![Json::object([("type", s("text")), ("text", s(text))])]),
                    ),
                ])
            })
            .collect();
        Json::object([
            (
                "data",
                Json::Array(vec![Json::object([
                    ("id", s(id)),
                    ("items", Json::Array(items)),
                    ("status", s("completed")),
                ])]),
            ),
            ("nextCursor", cursor),
        ])
    };
    let first = page("one", &["same"], s("next"));
    let mut search = Lookup::default();
    assert!(matches!(search.page(&legacy, &first), Page::More("next")));
    assert!(
        matches!(search.page(&legacy,&page("two",&["same"],Json::Null)),Page::Native(Some(id)) if id=="one")
    );
    assert!(matches!(
        Lookup::default().page(&legacy, &page("one", &["same", "same"], Json::Null)),
        Page::Replay
    ));
    assert!(matches!(
        Lookup::default().page(&legacy, &page("one", &["different"], Json::Null)),
        Page::Replay
    ));
}
