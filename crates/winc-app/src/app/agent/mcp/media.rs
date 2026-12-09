//! MCP media in a project's private chat store. History contains just the references.

use super::*;
use base64ct::{Base64, Base64Unpadded, Encoding};
use std::io::{self, Write};
use winc_preview::markdown::{Block, IMAGE_MARK, Image, Inline, Run, Style};

#[cfg(test)]
mod tests;

const MAX_BYTES: usize = 8 << 20;
const MAX_ITEMS: usize = 8;
pub(crate) const LINK: &str = "winc-mcp-media:";
pub(crate) const IMAGE: &str = "winc-mcp-preview:";

impl Message {
    pub(crate) fn media_attachments(&self) -> &[Attachment] {
        match &self.role {
            Role::Tool(tool) => tool
                .history
                .media
                .as_ref()
                .map_or(&[], |media| &media.attachments),
            _ => &[],
        }
    }
}

impl App {
    pub(in crate::app::agent) fn open_agent_media(&mut self, row: usize, index: usize) {
        let Some(entry) = self
            .agent
            .chat
            .messages
            .get(row)
            .and_then(|message| message.media_attachments().get(index))
        else {
            return;
        };
        let Some(directory) = self.agent.chat.media_directory() else {
            return;
        };
        let path = entry.path(&directory);
        let image = entry.image();
        let result = entry.read(&directory).and_then(|_| {
            if image {
                self.open_path(&path);
                Ok(())
            } else {
                crate::system::open_with_default_app(&path)
            }
        });
        if let Err(error) = result {
            self.notify(
                crate::app::NoticeKind::Error,
                t!(
                    "agent-mcp-attachment-open-failed",
                    error = error.to_string()
                ),
            );
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Format {
    Png,
    Jpeg,
    Gif,
    Webp,
    Wav,
    Mp3,
    Flac,
    Ogg,
    M4a,
}

impl Format {
    fn mime(mime: &str) -> Option<Self> {
        Some(
            match mime.split(';').next()?.trim().to_ascii_lowercase().as_str() {
                "image/png" => Self::Png,
                "image/jpeg" => Self::Jpeg,
                "image/gif" => Self::Gif,
                "image/webp" => Self::Webp,
                "audio/wav" | "audio/wave" | "audio/x-wav" => Self::Wav,
                "audio/mpeg" | "audio/mp3" => Self::Mp3,
                "audio/flac" | "audio/x-flac" => Self::Flac,
                "audio/ogg" | "audio/opus" => Self::Ogg,
                "audio/mp4" | "audio/x-m4a" => Self::M4a,
                _ => return None,
            },
        )
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Gif => "gif",
            Self::Webp => "webp",
            Self::Wav => "wav",
            Self::Mp3 => "mp3",
            Self::Flac => "flac",
            Self::Ogg => "ogg",
            Self::M4a => "m4a",
        }
    }

    fn image(self) -> bool {
        matches!(self, Self::Png | Self::Jpeg | Self::Gif | Self::Webp)
    }

    fn matches(self, bytes: &[u8]) -> bool {
        let riff = |kind: &[u8]| bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(kind);
        match self {
            Self::Png => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            Self::Jpeg => bytes.starts_with(&[0xff, 0xd8, 0xff]),
            Self::Gif => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
            Self::Webp => riff(b"WEBP"),
            Self::Wav => riff(b"WAVE"),
            Self::Mp3 => {
                bytes.starts_with(b"ID3")
                    || matches!(bytes, [0xff, header, ..] if header & 0xe6 == 0xe2)
            }
            Self::Flac => bytes.starts_with(b"fLaC"),
            Self::Ogg => {
                bytes.starts_with(b"OggS")
                    && bytes
                        .get(26)
                        .and_then(|n| bytes.get(27 + usize::from(*n)..))
                        .is_some_and(|packet| {
                            packet.starts_with(b"OpusHead")
                                || packet.starts_with(b"\x01vorbis")
                                || packet.starts_with(b"\x7fFLAC")
                        })
            }
            Self::M4a => bytes.get(4..8) == Some(b"ftyp"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Attachment {
    hash: String,
    format: Format,
    bytes: usize,
    resource: Option<usize>,
}

impl Attachment {
    pub(crate) fn image(&self) -> bool {
        self.format.image()
    }

    pub(crate) fn path(&self, directory: &Path) -> PathBuf {
        directory.join(format!("{}.{}", self.hash, self.format.extension()))
    }

    pub(crate) fn action_label(&self) -> &'static str {
        if self.image() {
            t!("agent-mcp-image-open")
        } else {
            t!("agent-mcp-audio-open")
        }
    }

    fn description(&self) -> String {
        let size = if self.bytes >= 1024 {
            format!("{:.1} KiB", self.bytes as f64 / 1024.0)
        } else {
            format!("{} B", self.bytes)
        };
        format!("{} · {size}", self.format.extension().to_ascii_uppercase())
    }

    fn valid_bytes(&self, bytes: &[u8]) -> bool {
        self.bytes == bytes.len() && self.hash == format!("{:x}", Sha256::digest(bytes))
    }

    fn save(
        directory: &Path,
        format: Format,
        bytes: &[u8],
        resource: Option<usize>,
    ) -> io::Result<Self> {
        let entry = Self {
            hash: format!("{:x}", Sha256::digest(bytes)),
            format,
            bytes: bytes.len(),
            resource,
        };
        checkpoint::private_dir(directory)?;
        let path = entry.path(directory);
        if !path.is_file() {
            let mut file = tempfile::NamedTempFile::new_in(directory)?;
            file.write_all(bytes)?;
            file.as_file().sync_all()?;
            match file.persist_noclobber(&path) {
                Ok(_) => return Ok(entry),
                Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.error),
            }
        }
        entry.read(directory).map(|_| entry)
    }

    pub(super) fn read(&self, directory: &Path) -> io::Result<Vec<u8>> {
        let path = self.path(directory);
        let dir = cap_std::fs::Dir::open_ambient_dir(directory, cap_std::ambient_authority())?;
        let name = Path::new(path.file_name().unwrap());
        if dir.symlink_metadata(name)?.is_file() {
            let bytes = files::read_limited(&dir, name, self.bytes)?;
            if self.valid_bytes(&bytes) {
                return Ok(bytes);
            }
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            t!("agent-mcp-attachment-missing"),
        ))
    }

    fn encode(&self) -> Json {
        Json::object([
            ("id", text(&self.hash)),
            ("extension", text(self.format.extension())),
            ("bytes", Json::Number(self.bytes as f64)),
            (
                "resource",
                self.resource
                    .map_or(Json::Null, |index| Json::Number(index as f64)),
            ),
        ])
    }

    fn decode(value: &Json) -> Option<Self> {
        let hash = value.get("id")?.as_str()?;
        let extension = value.get("extension")?.as_str()?;
        let format = [
            Format::Png,
            Format::Jpeg,
            Format::Gif,
            Format::Webp,
            Format::Wav,
            Format::Mp3,
            Format::Flac,
            Format::Ogg,
            Format::M4a,
        ]
        .into_iter()
        .find(|format| format.extension() == extension)?;
        let bytes = value.get("bytes")?.as_number()?;
        let resource = value
            .get("resource")
            .and_then(Json::as_number)
            .filter(|index| {
                (0.0..resources::MAX_ROWS as f64).contains(index) && index.fract() == 0.0
            })
            .map(|index| index as usize);
        (hash.len() == 64
            && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && (1.0..=MAX_BYTES as f64).contains(&bytes)
            && bytes.fract() == 0.0)
            .then(|| Self {
                hash: hash.to_owned(),
                format,
                bytes: bytes as usize,
                resource,
            })
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Media {
    pub(crate) attachments: Vec<Attachment>,
    omitted: bool,
}

impl Media {
    pub(in crate::app::agent) fn capture<'a>(
        store: Option<&checkpoint::Store>,
        payloads: impl Iterator<Item = Payload<'a>>,
        is_private: impl Fn(&[u8]) -> bool,
    ) -> Self {
        let Some(directory) = store.map(checkpoint::Store::media_directory) else {
            return Self::default();
        };
        let mut media = Self::default();
        let mut available = MAX_BYTES;
        for payload in payloads {
            if media.attachments.len() == MAX_ITEMS {
                media.omitted = true;
                break;
            }
            let resource = payload.resource;
            let attachment = payload
                .checked(available, &is_private)
                .and_then(|(format, bytes)| {
                    Attachment::save(&directory, format, &bytes, resource).ok()
                });
            if let Some(attachment) = attachment {
                available -= attachment.bytes;
                media.attachments.push(attachment);
            } else {
                media.omitted = true;
            }
        }
        media
    }

    pub(in crate::app::agent) fn emit(self, id: &str, emit: &dyn Fn(AgentEvent)) {
        if !self.is_empty() {
            emit(AgentEvent::McpMedia(id.to_owned(), self));
        }
    }

    pub(in crate::app::agent) fn is_empty(&self) -> bool {
        self.attachments.is_empty() && !self.omitted
    }

    pub(in crate::app::agent) fn encode(&self) -> Json {
        Json::object([
            (
                "items",
                Json::Array(self.attachments.iter().map(Attachment::encode).collect()),
            ),
            ("omitted", Json::Bool(self.omitted)),
        ])
    }

    pub(in crate::app::agent) fn decode(value: &Json) -> Self {
        Self {
            attachments: value
                .get("items")
                .and_then(Json::as_array)
                .unwrap_or_default()
                .iter()
                .take(MAX_ITEMS)
                .filter_map(Attachment::decode)
                .collect(),
            omitted: value
                .get("omitted")
                .and_then(Json::as_bool)
                .unwrap_or_default(),
        }
    }

    pub(in crate::app::agent) fn blocks(&self, expanded: bool) -> Vec<Block> {
        let mut blocks = Vec::new();
        if expanded {
            blocks.extend(self.attachments.iter().enumerate().flat_map(Self::preview));
        } else if !self.attachments.is_empty() {
            blocks.push(super::super::history::literal(&t!(
                "agent-mcp-attachment-count",
                count = self.attachments.len()
            )));
        }
        blocks.extend(self.omission());
        blocks
    }

    pub(super) fn resource_blocks(&self, resource: usize) -> Option<Vec<Block>> {
        self.attachments
            .iter()
            .enumerate()
            .find(|(_, entry)| entry.resource == Some(resource))
            .map(Self::preview)
    }

    pub(super) fn omission(&self) -> Option<Block> {
        self.omitted
            .then(|| super::super::history::literal(t!("agent-mcp-preview-unavailable")))
    }

    fn preview((index, entry): (usize, &Attachment)) -> Vec<Block> {
        let mut blocks = Vec::with_capacity(2);
        if entry.image() {
            blocks.push(Block::Paragraph(Inline {
                text: IMAGE_MARK.to_string(),
                runs: vec![Run {
                    end: IMAGE_MARK.len_utf8(),
                    style: Style::default(),
                }],
                images: vec![Image {
                    url: format!("{IMAGE}{index}"),
                    alt: entry.description(),
                    ..Image::default()
                }],
                ..Inline::default()
            }));
        }
        let action = entry.action_label();
        let text = format!("{action} · {}", entry.description());
        blocks.push(Block::Paragraph(Inline {
            runs: vec![
                Run {
                    end: action.len(),
                    style: Style {
                        link: 1,
                        ..Default::default()
                    },
                },
                Run {
                    end: text.len(),
                    style: Style::default(),
                },
            ],
            text,
            links: vec![format!("{LINK}{index}")],
            ..Inline::default()
        }));
        blocks
    }
}

pub(in crate::app::agent) struct Payload<'a> {
    mime: &'a str,
    encoded: Option<&'a str>,
    image: bool,
    pub(super) resource: Option<usize>,
}

impl<'a> Payload<'a> {
    pub(in crate::app::agent) fn from_result(result: &'a Json) -> impl Iterator<Item = Self> {
        result
            .get("content")
            .and_then(Json::as_array)
            .unwrap_or_default()
            .iter()
            .filter_map(|item| {
                let kind = item.get("type")?.as_str()?;
                match kind {
                    "resource" => Self::from_resource(item.get("resource")?),
                    "image" | "audio" => Some(Self {
                        mime: item
                            .get("mimeType")
                            .and_then(Json::as_str)
                            .unwrap_or_default(),
                        encoded: item.get("data").and_then(Json::as_str),
                        image: kind == "image",
                        resource: None,
                    }),
                    _ => None,
                }
            })
    }

    pub(super) fn from_resource(item: &'a Json) -> Option<Self> {
        let mime = item.get("mimeType")?.as_str()?;
        let encoded = item.get("blob")?.as_str()?;
        let image = mime
            .get(..6)
            .is_some_and(|s| s.eq_ignore_ascii_case("image/"));
        let audio = mime
            .get(..6)
            .is_some_and(|s| s.eq_ignore_ascii_case("audio/"));
        (image || audio).then_some(Self {
            mime,
            encoded: Some(encoded),
            image,
            resource: None,
        })
    }

    fn checked(
        self,
        available: usize,
        is_private: &impl Fn(&[u8]) -> bool,
    ) -> Option<(Format, Vec<u8>)> {
        let format = Format::mime(self.mime)?;
        let encoded = self.encoded?;
        if self.image != format.image()
            || encoded.len() > available.div_ceil(3) * 4
            || is_private(encoded.as_bytes())
        {
            return None;
        }
        let bytes = if encoded.ends_with('=') {
            Base64::decode_vec(encoded)
        } else {
            Base64Unpadded::decode_vec(encoded)
        }
        .ok()?;
        (bytes.len() <= available && format.matches(&bytes) && !is_private(&bytes))
            .then_some((format, bytes))
    }
}
