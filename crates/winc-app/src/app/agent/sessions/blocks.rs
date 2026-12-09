//! Immutable transcript blocks shared by forks. Small tails stay in the atomic chat file.
use super::*;

const ROWS: usize = 24;
const BYTES: usize = 16 * 1024;

#[derive(Default, Debug, Clone)]
pub(super) struct Blocks {
    ids: Vec<String>,
    len: usize,
}

impl Blocks {
    pub(super) fn save<T>(
        &mut self,
        dir: &Path,
        rows: &[T],
        stable: usize,
        size: fn(&T) -> usize,
        encode: fn(&T) -> Json,
    ) -> io::Result<(Json, Json)> {
        self.save_with(dir, rows, stable, size, |row, _| Ok(encode(row)))
    }

    pub(super) fn save_with<T>(
        &mut self,
        dir: &Path,
        rows: &[T],
        stable: usize,
        size: fn(&T) -> usize,
        mut encode: impl FnMut(&T, bool) -> io::Result<Json>,
    ) -> io::Result<(Json, Json)> {
        let dir = dir.join("blocks");
        while self.len < stable {
            let mut end = self.len;
            let mut bytes = 0;
            while end < stable && end - self.len < ROWS && bytes < BYTES {
                bytes += size(&rows[end]);
                end += 1;
            }
            if end - self.len < ROWS && bytes < BYTES {
                break;
            }
            let block = rows[self.len..end]
                .iter()
                .map(|row| encode(row, true))
                .collect::<io::Result<Vec<_>>>()?;
            let block = Json::Array(block).compact();
            let id = format!("{:x}", Sha256::digest(block.as_bytes()));
            if !dir.join(&id).is_file() {
                fs::create_dir_all(&dir)?;
                atomic(&dir, &id, block.as_bytes())?;
            }
            self.ids.push(id);
            self.len = end;
        }
        let tail = rows[self.len..]
            .iter()
            .map(|row| encode(row, false))
            .collect::<io::Result<Vec<_>>>()?;
        Ok((
            Json::Array(self.ids.iter().map(|k| json_text(k)).collect()),
            Json::Array(tail),
        ))
    }

    pub(super) fn valid_id(id: &str) -> bool {
        id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit())
    }

    fn read(dir: &Path, id: &str) -> io::Result<Vec<Json>> {
        if !Self::valid_id(id) {
            return Err(invalid());
        }
        let buf = fs::read(dir.join("blocks").join(id))?;
        if format!("{:x}", Sha256::digest(&buf)) != id {
            return Err(invalid());
        }
        match std::str::from_utf8(&buf).ok().and_then(Json::parse) {
            Some(Json::Array(items)) => Ok(items),
            _ => Err(invalid()),
        }
    }

    pub(super) fn load<T>(
        dir: &Path,
        body: &Json,
        key: &str,
        tail: &str,
        decode: fn(&Json) -> Option<T>,
    ) -> io::Result<(Self, Vec<T>)> {
        let ids = body
            .get(key)
            .map_or(Ok(&[][..]), |ids| ids.as_array().ok_or_else(invalid))?;
        let tail = body
            .get(tail)
            .and_then(Json::as_array)
            .ok_or_else(invalid)?;
        Self::load_parts(dir, ids, tail, decode, None)
    }

    pub(super) fn load_parts<T>(
        dir: &Path,
        ids: &[Json],
        tail: &[Json],
        decode: fn(&Json) -> Option<T>,
        cancel: Option<&Cancel>,
    ) -> io::Result<(Self, Vec<T>)> {
        let check = || -> io::Result<()> {
            if cancel.is_some_and(Cancel::is_cancelled) {
                Err(io::ErrorKind::Interrupted.into())
            } else {
                Ok(())
            }
        };
        let mut saved = Self::default();
        let mut rows = Vec::new();
        for id in ids {
            check()?;
            let id = id.as_str().ok_or_else(invalid)?;
            let batch = Self::read(dir, id)?;
            for row in &batch {
                rows.push(decode(row).ok_or_else(invalid)?);
            }
            saved.ids.push(id.to_owned());
        }
        saved.len = rows.len();
        for row in tail {
            check()?;
            rows.push(decode(row).ok_or_else(invalid)?);
        }
        check()?;
        Ok((saved, rows))
    }
}

pub(super) struct MatchIndex<'a> {
    dir: &'a Path,
    query: &'a str,
    cancel: &'a Cancel,
    store: checkpoint::Store,
    pattern: Option<winc_search::Matcher>,
    blocks: BTreeMap<String, bool>,
    logs: BTreeMap<logs::Object, Option<bool>>,
    bodies: BTreeMap<logs::Object, bool>,
}

impl<'a> MatchIndex<'a> {
    pub(super) fn new(dir: &'a Path, query: &'a str, cancel: &'a Cancel) -> Self {
        Self {
            dir,
            query,
            cancel,
            store: checkpoint::Store(dir.join("objects")),
            pattern: (!query.is_empty())
                .then(|| history::matcher(query))
                .flatten(),
            blocks: BTreeMap::new(),
            logs: BTreeMap::new(),
            bodies: BTreeMap::new(),
        }
    }

    fn contains(&mut self, row: &Json) -> bool {
        let Some(message) = read_message(row) else {
            return false;
        };
        if let Role::Tool(tool) = &message.role
            && (tool.call.name.to_lowercase().contains(self.query)
                || tool.call.arguments.to_lowercase().contains(self.query))
        {
            return true;
        }
        if let Some(object) = message.command_log().and_then(|log| log.object.as_ref())
            && let Some(pattern) = &self.pattern
            && !self.cancel.is_cancelled()
            && let Some(found) = *self.logs.entry(object.clone()).or_insert_with(|| {
                object
                    .read(&self.store, self.cancel)
                    .ok()
                    .map(|text| history::nth_match(pattern, &text, 0).is_some())
            })
        {
            return found;
        }
        if message.text.to_lowercase().contains(self.query) {
            return true;
        }
        let Some(object) = message.text.object() else {
            return false;
        };
        *self.bodies.entry(object.clone()).or_insert_with(|| {
            message
                .text
                .read(Some(&self.store), self.cancel)
                .is_ok_and(|text| text.to_lowercase().contains(self.query))
        })
    }

    pub(super) fn matches(&mut self, body: &Json) -> bool {
        if body
            .get("messages")
            .and_then(Json::as_array)
            .is_some_and(|rows| rows.iter().any(|row| self.contains(row)))
        {
            return true;
        }
        body.get("history_blocks")
            .and_then(Json::as_array)
            .unwrap_or(&[])
            .iter()
            .filter_map(Json::as_str)
            .any(|id| {
                if let Some(&matched) = self.blocks.get(id) {
                    return matched;
                }
                let matched = !self.cancel.is_cancelled()
                    && Blocks::read(self.dir, id)
                        .is_ok_and(|rows| rows.iter().any(|row| self.contains(row)));
                self.blocks.insert(id.to_owned(), matched);
                matched
            })
    }
}

pub(super) fn wire_bytes(m: &ChatMessage) -> usize {
    m.content.len()
        + m.images.iter().map(|s| s.len()).sum::<usize>()
        + m.response_items.iter().map(String::len).sum::<usize>()
        + m.calls
            .iter()
            .map(|c| c.arguments.len() + c.name.len())
            .sum::<usize>()
}

pub(super) fn visible_bytes(m: &Message) -> usize {
    let bytes = m.text.len()
        + match &m.role {
            Role::Tool(t) => {
                t.call.arguments.len()
                    + t.history
                        .delegated
                        .as_ref()
                        .map_or(0, |child| child.visible_bytes())
            }
            _ => 0,
        };
    if history::text::archive_candidate(m) {
        bytes.max(BYTES)
    } else {
        bytes
    }
}
