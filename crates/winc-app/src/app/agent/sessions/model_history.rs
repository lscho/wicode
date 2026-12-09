//! Read model-side records separately from the visible conversation.
use super::*;

#[derive(Default, Debug)]
struct Records {
    ids: Vec<Json>,
    tail: Vec<Json>,
}

impl Records {
    fn take(fields: &mut BTreeMap<String, Json>, ids: &str, tail: &str) -> io::Result<Self> {
        let ids = match fields.remove(ids) {
            Some(Json::Array(ids))
                if ids
                    .iter()
                    .all(|id| id.as_str().is_some_and(Blocks::valid_id)) =>
            {
                ids
            }
            None => Vec::new(),
            _ => return Err(invalid()),
        };
        let Some(Json::Array(tail)) = fields.remove(tail) else {
            return Err(invalid());
        };
        Ok(Self { ids, tail })
    }

    fn needs_loading(&self) -> bool {
        // Recent manifests have at most one small tail. Older manifests can store the whole
        // transcript inline, including large individual images and tool results.
        !self.ids.is_empty()
            || self.tail.len() >= 24
            || self.tail.iter().any(|row| {
                let text = string(row, "text").map_or(0, str::len);
                let strings = |field| {
                    row.get(field)
                        .and_then(Json::as_array)
                        .unwrap_or(&[])
                        .iter()
                        .filter_map(Json::as_str)
                        .map(str::len)
                        .sum::<usize>()
                };
                text + strings("images") + strings("items") >= 16 * 1024
            })
    }

    fn saved(&self) -> (Json, Json) {
        (
            Json::Array(self.ids.clone()),
            Json::Array(self.tail.clone()),
        )
    }

    fn read(&self, dir: &Path, cancel: Option<&Cancel>) -> io::Result<(Blocks, Vec<ChatMessage>)> {
        Blocks::load_parts(dir, &self.ids, &self.tail, read_wire, cancel)
    }
}

#[derive(Debug)]
pub(in crate::app::agent) struct StoredModelHistory {
    dir: PathBuf,
    current: Records,
    archived: Records,
}

pub(in crate::app::agent) struct ModelHistory {
    current: (Blocks, Vec<ChatMessage>),
    archived: (Blocks, Vec<ChatMessage>),
}

impl StoredModelHistory {
    pub(in crate::app::agent) fn read(&self, cancel: Option<&Cancel>) -> io::Result<ModelHistory> {
        let mut current = self.current.read(&self.dir, cancel)?;
        transcript::close_pending(&mut current.1);
        Ok(ModelHistory {
            current,
            archived: self.archived.read(&self.dir, cancel)?,
        })
    }
}

impl AgentChat {
    pub(super) fn restore_model_history(&mut self, body: &mut Json) -> io::Result<()> {
        let dir = self.sessions.directory.clone().ok_or_else(invalid)?;
        let Json::Object(fields) = body else {
            return Err(invalid());
        };
        let current = Records::take(fields, "wire_blocks", "wire")?;
        let archived = if fields.contains_key("archived_wire") {
            Records::take(fields, "archived_wire_blocks", "archived_wire")?
        } else {
            Records::default()
        };
        let stored = StoredModelHistory {
            dir,
            current,
            archived,
        };
        if stored.current.needs_loading() || stored.archived.needs_loading() {
            self.sessions.deferred_wire = Some(Arc::new(stored));
        } else {
            self.install_model_history(stored.read(None)?);
        }
        Ok(())
    }

    pub(in crate::app::agent) fn deferred_wire(&self) -> Option<&Arc<StoredModelHistory>> {
        self.sessions.deferred_wire.as_ref()
    }

    pub(in crate::app::agent) fn install_model_history(&mut self, history: ModelHistory) {
        (self.sessions.wire_blocks, self.wire) = history.current;
        (self.sessions.archived_wire_blocks, self.branches.archived) = history.archived;
        self.sessions.deferred_wire = None;
    }
}

pub(super) fn save_records(
    book: &mut Sessions,
    dir: &Path,
    wire: &[ChatMessage],
    archived: &[ChatMessage],
) -> io::Result<[(Json, Json); 2]> {
    if let Some(stored) = &book.deferred_wire {
        debug_assert!(wire.is_empty() && archived.is_empty());
        return Ok([stored.current.saved(), stored.archived.saved()]);
    }
    Ok([
        book.wire_blocks
            .save(dir, wire, wire.len(), blocks::wire_bytes, write_wire)?,
        book.archived_wire_blocks.save(
            dir,
            archived,
            archived.len(),
            blocks::wire_bytes,
            write_wire,
        )?,
    ])
}

fn write_wire(m: &ChatMessage) -> Json {
    Json::object([
        ("role", json_text(m.role)),
        ("text", json_text(&m.content)),
        (
            "calls",
            Json::Array(m.calls.iter().map(write_call).collect()),
        ),
        (
            "images",
            Json::Array(m.images.iter().map(|s| json_text(s)).collect()),
        ),
        (
            "id",
            m.tool_call_id.as_deref().map_or(Json::Null, json_text),
        ),
        ("protocol", json_text(m.replay_protocol.key())),
        (
            "items",
            Json::Array(m.response_items.iter().map(|i| json_text(i)).collect()),
        ),
    ])
}
fn read_wire(value: &Json) -> Option<ChatMessage> {
    let role = match string(value, "role")? {
        "user" => "user",
        "assistant" => "assistant",
        "tool" => "tool",
        _ => return None,
    };
    let mut m = ChatMessage::new(role, string(value, "text")?);
    m.calls = value
        .get("calls")?
        .as_array()?
        .iter()
        .map(read_call)
        .collect::<Option<_>>()?;
    m.images = value
        .get("images")
        .and_then(Json::as_array)
        .unwrap_or(&[])
        .iter()
        .filter_map(|v| v.as_str().map(Arc::from))
        .collect();
    m.tool_call_id = string(value, "id").map(str::to_owned);
    m.replay_protocol = winc_config::AiProtocol::ALL
        .into_iter()
        .find(|p| Some(p.key()) == string(value, "protocol"))
        .unwrap_or(winc_config::AiProtocol::Responses);
    m.response_items = value
        .get("items")?
        .as_array()?
        .iter()
        .map(|v| Some(v.as_str()?.to_owned()))
        .collect::<Option<_>>()?;
    Some(m)
}
