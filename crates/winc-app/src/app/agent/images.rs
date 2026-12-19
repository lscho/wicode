//! Workspace image previews in conversation history. Only visible images need pixels.
use super::{App, UserEvent, context, files, media, safe_path};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use winc_preview::image::{self, Pixels};
use winc_preview::markdown::{Block, IMAGE_MARK, Image, Inline, Run};
use winc_typeset::ImageSlot;

mod draft;
mod sent;
pub(in crate::app) use sent::load_snapshot;
pub(crate) use sent::{SAVED_IMAGE, SOURCE_IMAGE, SentImage};

pub(super) const MAX_PER_PROMPT: usize = 4;

pub(super) fn image_file(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            ["png", "jpeg", "jpg", "webp", "gif"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
}

pub(super) fn valid_attachment_name(path: &Path) -> bool {
    path.file_name() == Some(path.as_os_str())
        && image_file(path)
        && path
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            })
}

pub(super) fn open_saved_image(
    dir: &cap_std::fs::Dir,
    name: &Path,
) -> std::io::Result<cap_std::fs::File> {
    if !valid_attachment_name(name) || !dir.symlink_metadata(name)?.is_file() {
        return Err(std::io::Error::other("Invalid saved image attachment"));
    }
    let mut options = cap_std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = dir.open_with(name, &options)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(std::io::Error::other("Invalid saved image attachment"))
    }
}

fn read_saved_image(dir: &cap_std::fs::Dir, name: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let file = open_saved_image(dir, name)?;
    let mut bytes = Vec::new();
    if file.metadata()?.len() > limit as u64 {
        return Err(std::io::Error::other(winc_i18n::t!(
            "preview-image-too-large"
        )));
    }
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(std::io::Error::other(winc_i18n::t!(
            "preview-image-too-large"
        )));
    }
    if name.file_stem().and_then(|hash| hash.to_str())
        != Some(format!("{:x}", Sha256::digest(&bytes)).as_str())
    {
        return Err(std::io::Error::other(winc_i18n::t!(
            "agent-sent-image-unavailable"
        )));
    }
    Ok(bytes)
}

/// Keep the submitted text intact and add the same image mentions the composer recognizes.
pub(crate) fn attachment_blocks(text: &str) -> impl Iterator<Item = Block> + '_ {
    context::mentions(text)
        .into_iter()
        .filter(|name| image_file(Path::new(name)))
        .map(|name| {
            Block::Paragraph(Inline {
                text: IMAGE_MARK.to_string(),
                runs: vec![Run {
                    end: IMAGE_MARK.len_utf8(),
                    style: Default::default(),
                }],
                images: vec![Image {
                    url: name.replace('%', "%25"),
                    alt: name.into(),
                    ..Image::default()
                }],
                ..Inline::default()
            })
        })
}

struct Thumbnail {
    width: u32,
    height: u32,
    pixels: Pixels,
}

fn thumbnail(root: &Path, path: &Path, stored: bool) -> Option<Thumbnail> {
    let dir = cap_std::fs::Dir::open_ambient_dir(root, cap_std::ambient_authority()).ok()?;
    let rel = path.strip_prefix(root).ok()?;
    let bytes = if stored {
        read_saved_image(&dir, rel, 20 << 20)
    } else {
        files::read_limited(&dir, rel, 20 << 20)
    }
    .ok()?;
    let original = image::load_bytes(&bytes).ok()?;
    let scale = (320.0 / original.width.max(1) as f64)
        .min(200.0 / original.height.max(1) as f64)
        .min(1.0 / original.density.max(1) as f64);
    let size = |n: u32, scale: f64| (n as f64 * scale).round().max(1.0) as u32;
    let raster = (scale * 2.0).min(1.0);
    Some(Thumbnail {
        width: size(original.width, scale),
        height: size(original.height, scale),
        pixels: original.render(size(original.width, raster), size(original.height, raster)),
    })
}

#[derive(Default)]
pub(crate) struct HistoryImages {
    root: Option<PathBuf>,
    media_dir: Option<PathBuf>,
    attachment_dir: Option<PathBuf>,
    pub(crate) slots: HashMap<PathBuf, ImageSlot>,
    pending: Vec<(PathBuf, mpsc::Receiver<Option<Thumbnail>>)>,
}

impl std::fmt::Debug for HistoryImages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryImages")
            .field("root", &self.root)
            .field("images", &self.slots.len())
            .field("pending", &self.pending.len())
            .finish()
    }
}

impl HistoryImages {
    pub(crate) fn bind(
        &mut self,
        root: Option<PathBuf>,
        media_dir: Option<PathBuf>,
        attachment_dir: Option<PathBuf>,
    ) {
        let root = root.filter(|p| !winc_backend::is_remote(p));
        if self.root != root || self.media_dir != media_dir || self.attachment_dir != attachment_dir
        {
            self.slots.clear();
            self.pending.clear();
            self.root = root;
            self.media_dir = media_dir;
            self.attachment_dir = attachment_dir;
        }
    }

    pub(crate) fn media_path(&self, entry: &media::Attachment) -> Option<PathBuf> {
        Some(entry.path(self.media_dir.as_deref()?))
    }

    pub(crate) fn sent_path(&self, image: &SentImage) -> Option<PathBuf> {
        Some(image.path(self.attachment_dir.as_deref()?))
    }

    pub(crate) fn resolve(&self, url: &str) -> Option<PathBuf> {
        let root = self.root.as_ref()?;
        let url = url.strip_prefix("file://").unwrap_or(url);
        if url.contains("://") || url.starts_with("//") {
            return None;
        }
        let decoded = crate::app::preview::markdown::percent_decode(url);
        let path = Path::new(&decoded);
        let rel = files::relative(path.strip_prefix(root).unwrap_or(path).to_str()?).ok()?;
        image_file(&rel).then(|| root.join(rel))
    }

    pub(crate) fn pixels(&self, path: &Path) -> Option<&Pixels> {
        match self.slots.get(path)? {
            ImageSlot::Ready { pixels, .. } => pixels.first().map(Arc::as_ref),
            _ => None,
        }
    }

    pub(crate) fn size(&self, path: &Path) -> Option<(u32, u32)> {
        match self.slots.get(path) {
            Some(ImageSlot::Failed) => None,
            Some(ImageSlot::Ready { width, height, .. }) => Some((*width, *height)),
            _ => Some((0, 0)),
        }
    }

    pub(in crate::app) fn invalidate(&mut self, all: bool, paths: &[PathBuf]) {
        let keep = |p: &Path| !all && !paths.iter().any(|changed| p.starts_with(changed));
        self.slots.retain(|p, _| keep(p));
        self.pending.retain(|(p, _)| keep(p));
    }

    pub(crate) fn poll(&mut self) -> bool {
        let count = self.pending.len();
        self.pending.retain(|(path, receiver)| {
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            if let Some(slot) = self.slots.get_mut(path) {
                *slot = match result {
                    Some(t) => ImageSlot::Ready {
                        width: t.width,
                        height: t.height,
                        density: 1,
                        picture: None,
                        pixels: vec![Arc::new(t.pixels)],
                        drawing: Vec::new(),
                    },
                    None => ImageSlot::Failed,
                };
            }
            false
        });
        self.pending.len() != count
    }
}

impl App {
    pub(crate) fn request_agent_images(&mut self, visible: &BTreeSet<PathBuf>) {
        let draft = self
            .agent
            .chat
            .draft_images
            .iter()
            .filter_map(|image| self.agent.images.sent_path(image))
            .collect::<BTreeSet<_>>();
        let images = &mut self.agent.images;
        if visible.is_empty() && draft.is_empty() && images.slots.is_empty() {
            return;
        }
        if !images.slots.is_empty() {
            let cached: BTreeSet<_> = self
                .agent
                .chat
                .layout
                .rows
                .values()
                .flat_map(|row| row.images.iter().map(|(path, _)| path))
                .collect();
            images.slots.retain(|path, slot| {
                if !visible.contains(path)
                    && !draft.contains(path)
                    && let ImageSlot::Ready { pixels, .. } = slot
                {
                    pixels.clear();
                }
                cached.contains(path) || draft.contains(path)
            });
        }
        let mut jobs = Vec::new();
        for path in draft.iter().chain(visible) {
            if images.pending.len() >= 2 {
                break;
            }
            if images.pixels(path).is_some()
                || matches!(images.slots.get(path), Some(ImageSlot::Failed))
                || images.pending.iter().any(|(p, _)| p == path)
            {
                continue;
            }
            let stored = images
                .media_dir
                .as_deref()
                .into_iter()
                .chain(images.attachment_dir.as_deref())
                .find(|dir| path.starts_with(dir));
            let Some(root) = stored.or(images.root.as_deref()) else {
                continue;
            };
            let (tx, rx) = mpsc::channel();
            images
                .slots
                .entry(path.clone())
                .or_insert(ImageSlot::Loading);
            images.pending.push((path.clone(), rx));
            jobs.push((root.to_owned(), path.clone(), stored.is_some(), tx));
        }
        for (root, path, stored, sender) in jobs {
            self.spawn_then(UserEvent::ImageReady, move || {
                let _ = sender.send(thumbnail(&root, &path, stored));
            });
        }
    }

    pub(super) fn open_agent_image(&mut self, path: &Path) {
        if self.check_agent_worktree().is_ok()
            && let Some(root) = self.agent_root()
            && let Some(rel) = path.strip_prefix(root).ok().and_then(Path::to_str)
            && let Ok(resolved) = safe_path(root, rel)
        {
            self.open_path(&resolved);
        }
    }
}
