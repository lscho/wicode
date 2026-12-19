//! References to the exact image bytes submitted with a user message.
use super::super::*;
use super::{MAX_PER_PROMPT, image_file, read_saved_image, valid_attachment_name};
use std::io;
use winc_preview::image::{self, Picture};
use winc_preview::markdown::{Block, IMAGE_MARK, Image, Inline, Run, Style};

#[cfg(all(test, unix))]
mod tests;

pub(crate) const SAVED_IMAGE: &str = "winc-sent-image:";
pub(crate) const SOURCE_IMAGE: &str = "winc-sent-image-source:";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SentImage {
    pub(crate) source: String,
    pub(super) saved: PathBuf,
    pub(in crate::app::agent) detached: bool,
}

impl SentImage {
    pub(in crate::app::agent) fn new(source: String, saved: PathBuf) -> Self {
        Self {
            source,
            saved,
            detached: false,
        }
    }

    pub(super) fn path(&self, directory: &Path) -> PathBuf {
        directory.join(&self.saved)
    }

    pub(in crate::app::agent) fn encode(&self) -> Json {
        Json::object([
            ("source", Json::String(self.source.clone())),
            ("detached", Json::Bool(self.detached)),
            (
                "saved",
                Json::String(self.saved.to_string_lossy().into_owned()),
            ),
        ])
    }

    pub(in crate::app::agent) fn decode_role(value: Option<&Json>) -> Role {
        let Some(value) = value else {
            return Role::User;
        };
        let images: Vec<_> = value
            .as_array()
            .unwrap_or_default()
            .iter()
            .take(MAX_PER_PROMPT)
            .filter_map(|value| {
                let source = value.get("source")?.as_str()?;
                let saved = PathBuf::from(value.get("saved")?.as_str()?);
                (image_file(&files::relative(source).ok()?) && valid_attachment_name(&saved)).then(
                    || Self {
                        source: source.to_owned(),
                        saved,
                        detached: value
                            .get("detached")
                            .and_then(Json::as_bool)
                            .unwrap_or(false),
                    },
                )
            })
            .collect();
        Role::UserWithImages(images.into())
    }

    fn title(&self) -> String {
        let name = winc_editor::display_name(Path::new(&self.source));
        t!("agent-sent-image-title", name = name.as_ref())
    }

    pub(in crate::app::agent) fn block(&self, index: usize) -> Block {
        let preview_url = format!("{SAVED_IMAGE}{index}");
        let title = self.title();
        let source = t!("agent-sent-image-source");
        let gap = "  ·  ";
        let title_end = IMAGE_MARK.len_utf8() + 1 + title.len();
        let text = if self.detached {
            format!("{IMAGE_MARK}\n{title}")
        } else {
            format!("{IMAGE_MARK}\n{title}{gap}{source}")
        };
        Block::Paragraph(Inline {
            runs: vec![
                Run {
                    end: IMAGE_MARK.len_utf8() + 1,
                    style: Style::default(),
                },
                Run {
                    end: title_end,
                    style: Style {
                        flags: Style::SMALL,
                        link: 1,
                        ..Default::default()
                    },
                },
                Run {
                    end: title_end + gap.len(),
                    style: Style {
                        flags: Style::SMALL,
                        link: 0,
                        ..Default::default()
                    },
                },
                Run {
                    end: text.len(),
                    style: Style {
                        flags: Style::SMALL,
                        link: 2,
                        ..Default::default()
                    },
                },
            ]
            .into_iter()
            .take(if self.detached { 2 } else { 4 })
            .collect(),
            text,
            links: if self.detached {
                vec![preview_url.clone()]
            } else {
                vec![preview_url.clone(), format!("{SOURCE_IMAGE}{index}")]
            },
            images: vec![Image {
                url: preview_url,
                alt: t!("agent-sent-image-unavailable").to_owned(),
                ..Image::default()
            }],
            ..Inline::default()
        })
    }
}

pub(in crate::app) fn load_snapshot(path: &Path) -> Result<Picture, String> {
    let error = || t!("agent-sent-image-unavailable").to_owned();
    let directory = path.parent().ok_or_else(error)?;
    let name = Path::new(path.file_name().ok_or_else(error)?);
    let dir = cap_std::fs::Dir::open_ambient_dir(directory, cap_std::ambient_authority())
        .map_err(|_| error())?;
    let bytes = read_saved_image(&dir, name, image::FILE_MAX as usize).map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound {
            error()
        } else {
            err.to_string()
        }
    })?;
    image::load_bytes(&bytes)
}

impl AgentChat {
    pub(in crate::app::agent) fn prepare_builtin_images(
        &mut self,
        inputs: Vec<(String, Vec<u8>)>,
    ) -> Result<(Vec<Arc<str>>, Vec<SentImage>), String> {
        if inputs.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let store = self.checkpoint_store().map_err(|e| e.to_string())?;
        let mut encoded = Vec::with_capacity(inputs.len());
        let mut saved = Vec::with_capacity(inputs.len());
        for (source, bytes) in inputs {
            let data =
                ai::image_data(&bytes).ok_or_else(|| "Unsupported image format".to_owned())?;
            let name = store
                .save_attachment(Path::new(&source), bytes.as_slice())
                .map_err(|e| e.to_string())?;
            encoded.push(data);
            saved.push(SentImage::new(source, name));
        }
        Ok((encoded, saved))
    }
}

impl App {
    pub(in crate::app::agent) fn open_sent_image(&mut self, row: usize, index: usize) {
        let Some(image) = self
            .agent
            .chat
            .messages
            .get(row)
            .and_then(|m| m.sent_images().get(index))
        else {
            return;
        };
        let Some(directory) = self.agent.chat.attachment_directory() else {
            return;
        };
        let path = image.path(&directory);
        let title = image.title();
        let opener = self
            .editor
            .active()
            .filter(|doc| doc.agent_chat.is_some())
            .map(|doc| doc.id);
        let existing = self.editor.documents.iter().position(|doc| {
            doc.image_snapshot() == Some(path.as_path()) && doc.title.as_deref() == Some(&title)
        });
        let index = existing.unwrap_or_else(|| {
            let id = self.editor.allocate_id();
            self.editor
                .insert_document(winc_editor::Document::snapshot_image(id, &title, path))
        });
        self.activate_tab(index);
        if let Some(opener) = opener {
            self.editor.set_tab_opener(opener);
        }
    }

    pub(in crate::app::agent) fn open_sent_image_source(&mut self, row: usize, index: usize) {
        let Some(image) = self
            .agent
            .chat
            .messages
            .get(row)
            .and_then(|m| m.sent_images().get(index))
        else {
            return;
        };
        let result = self.check_agent_worktree().and_then(|()| {
            if image.detached {
                return Err(t!("agent-sent-image-source-missing").to_owned());
            }
            let root = self
                .agent_root()
                .ok_or_else(|| t!("agent-workspace-needed").to_owned())?;
            let path = safe_path(root, &image.source)?;
            path.is_file()
                .then_some(path)
                .ok_or_else(|| t!("agent-sent-image-source-missing").to_owned())
        });
        match result {
            Ok(path) => self.open_path(&path),
            Err(_) => self.notify(
                crate::app::NoticeKind::Info,
                t!("agent-sent-image-source-missing").to_owned(),
            ),
        }
    }
}
