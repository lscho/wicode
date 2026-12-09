//! Private, content-addressed command output for desktop chat history.
use super::*;
use cap_std::fs::{Dir, OpenOptions};
use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};

mod capture;
mod read;
pub(super) mod search;
#[cfg(test)]
mod tests;
pub(super) use capture::capture;
#[cfg(all(test, unix))]
use capture::snapshot;
pub(super) use read::ReadRequest;
pub(crate) use search::Snippet;

pub(crate) const OUTPUT_BLOCK: usize = 1;

const INLINE: usize = 8 << 10;
const EDGE: usize = 2 << 10;
pub(super) const LIMIT: usize = 32 << 20;
// Leave room for the tail, the limit marker and a terminal diagnostic.
const PREFIX_LIMIT: usize = LIMIT - INLINE;

fn prefix_end(text: &str, end: usize) -> usize {
    winc_search::complete_prefix(&text.as_bytes()[..end.min(text.len())])
}

fn suffix_start(text: &str, mut start: usize) -> usize {
    while !text.is_char_boundary(start) {
        start += 1;
    }
    start
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Object {
    hash: String,
    bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Record {
    pub(crate) object: Option<Object>,
    pub(crate) limited: bool,
}

impl Record {
    pub(super) fn encode(&self) -> Json {
        let mut fields = vec![("limited", Json::Bool(self.limited))];
        if let Some(object) = &self.object {
            fields.extend(object.fields());
        }
        Json::object(fields)
    }

    pub(super) fn decode(value: &Json) -> Option<Self> {
        let limited = value.get("limited")?.as_bool()?;
        let object = Object::decode(value);
        Some(Self { object, limited })
    }
}

impl Message {
    pub(crate) fn command_log(&self) -> Option<&Record> {
        match &self.role {
            Role::Tool(tool) if tool.call.name == "run_command" => tool.history.log.as_deref(),
            _ => None,
        }
    }
}

fn directory(store: &checkpoint::Store) -> PathBuf {
    store.0.join("command-logs")
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid command log")
}

impl Object {
    pub(super) fn fields(&self) -> [(&'static str, Json); 2] {
        [
            ("hash", Json::String(self.hash.clone())),
            ("bytes", Json::Number(self.bytes as f64)),
        ]
    }

    pub(super) fn decode(value: &Json) -> Option<Self> {
        let hash = value.get("hash")?.as_str()?;
        let bytes = value.get("bytes")?.as_number()?;
        (hash.len() == 64
            && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && bytes.fract() == 0.0
            && (1.0..=LIMIT as f64).contains(&bytes))
        .then(|| Self {
            hash: hash.to_owned(),
            bytes: bytes as usize,
        })
    }

    fn save(store: &checkpoint::Store, text: &str) -> io::Result<Self> {
        Self::save_in(&directory(store), text)
    }

    pub(super) fn save_in(dir: &Path, text: &str) -> io::Result<Self> {
        let object = Self {
            hash: format!("{:x}", Sha256::digest(text.as_bytes())),
            bytes: text.len(),
        };
        checkpoint::private_dir(dir)?;
        let path = dir.join(&object.hash);
        if fs::symlink_metadata(&path).is_ok() && object.read_in(dir, &Cancel::default()).is_ok() {
            return Ok(object);
        }
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        let mut zip = GzEncoder::new(&mut file, Compression::fast());
        zip.write_all(text.as_bytes())?;
        zip.finish()?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(object)
    }

    pub(super) fn read(&self, store: &checkpoint::Store, cancel: &Cancel) -> io::Result<String> {
        self.read_in(&directory(store), cancel)
    }

    pub(super) fn read_in(&self, folder: &Path, cancel: &Cancel) -> io::Result<String> {
        let dir = Dir::open_ambient_dir(folder, cap_std::ambient_authority())?;
        if !dir.symlink_metadata(&self.hash)?.is_file() {
            return Err(invalid());
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = dir.open_with(&self.hash, &options)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > (LIMIT + (1 << 20)) as u64 {
            return Err(invalid());
        }
        let mut zip = GzDecoder::new(BufReader::new(file));
        let mut hash = Sha256::new();
        let mut text = Vec::with_capacity(self.bytes);
        let mut buffer = [0; 64 << 10];
        loop {
            if cancel.is_cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let n = zip.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            if text.len() + n > self.bytes {
                return Err(invalid());
            }
            hash.update(&buffer[..n]);
            text.extend_from_slice(&buffer[..n]);
        }
        if text.len() != self.bytes
            || format!("{:x}", hash.finalize()) != self.hash
            || !zip.into_inner().fill_buf()?.is_empty()
        {
            return Err(invalid());
        }
        String::from_utf8(text).map_err(|_| invalid())
    }
}

// The legacy Result shape and 64 KiB model/CLI output are shared by callers
// that do not have a desktop chat store.
#[derive(Debug, Clone)]
pub(crate) struct CommandResult {
    pub(super) id: String,
    pub(super) status: ToolStatus,
    pub(super) wire: ChatMessage,
    pub(super) output: String,
}

impl CommandResult {
    pub(super) fn inline(self) -> AgentEvent {
        AgentEvent::Result {
            id: self.id,
            status: self.status,
            wire: self.wire,
            output: truncate(&self.output),
        }
    }
}

impl AgentEvent {
    pub(super) fn inline_command_result(self) -> Self {
        match self {
            Self::CommandResult(result) => result.inline(),
            event => event,
        }
    }
}
