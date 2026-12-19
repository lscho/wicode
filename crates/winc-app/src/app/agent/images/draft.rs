//! Snapshot explicit drops and clipboard images. Never persist the original external path.
use super::super::{AgentChat, App, ai, files};
use super::{MAX_PER_PROMPT, SentImage, image_file, read_saved_image};
use crate::app::{Focus, NoticeKind};
use cap_std::fs::Dir;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use winc_i18n::t;

const MAX_BYTES: usize = 8 << 20;

impl AgentChat {
    pub(in crate::app::agent) fn has_model_images(&self) -> bool {
        self.wire.iter().any(|message| !message.images.is_empty())
    }

    fn add_snapshot(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if self.draft_images.len() >= MAX_PER_PROMPT {
            return Err(t!("agent-image-limit").to_owned());
        }
        if bytes.len() > MAX_BYTES || ai::image_mime(bytes).is_none() {
            return Err(t!("agent-image-invalid").to_owned());
        }
        let store = self.checkpoint_store().map_err(|e| e.to_string())?;
        let saved = store
            .save_attachment(Path::new(name), bytes)
            .map_err(|e| e.to_string())?;
        let mut image = SentImage::new(name.to_owned(), saved);
        image.detached = true;
        self.draft_images.push(image);
        Ok(())
    }

    fn attach_from_disk(&mut self, path: &Path) -> Result<(), String> {
        let invalid = || t!("agent-image-invalid").to_owned();
        if winc_backend::is_remote(path) || !image_file(path) {
            return Err(invalid());
        }
        let name = path.file_name().ok_or_else(invalid)?;
        let dir = Dir::open_ambient_dir(
            path.parent().ok_or_else(invalid)?,
            cap_std::ambient_authority(),
        )
        .map_err(|_| invalid())?;
        let bytes = files::read_limited(&dir, Path::new(name), MAX_BYTES).map_err(|_| invalid())?;
        self.add_snapshot(&name.to_string_lossy(), &bytes)
    }

    pub(in crate::app::agent) fn prepare_message_images(
        &mut self,
        inputs: Vec<(String, Vec<u8>)>,
        attach: bool,
    ) -> Result<(Vec<Arc<str>>, Vec<SentImage>), String> {
        if !attach {
            return self.prepare_builtin_images(inputs);
        }
        if self.draft_images.len() + inputs.len() > MAX_PER_PROMPT {
            return Err(t!("agent-image-limit").to_owned());
        }
        let unavailable = || t!("agent-sent-image-unavailable").to_owned();
        let dir = Dir::open_ambient_dir(
            self.attachment_directory().ok_or_else(unavailable)?,
            cap_std::ambient_authority(),
        )
        .map_err(|_| unavailable())?;
        let mut encoded = Vec::new();
        for entry in &self.draft_images {
            let bytes =
                read_saved_image(&dir, &entry.saved, MAX_BYTES).map_err(|_| unavailable())?;
            encoded.push(ai::image_data(&bytes).ok_or_else(unavailable)?);
        }
        let (workspace, names) = self.prepare_builtin_images(inputs)?;
        encoded.extend(workspace);
        let mut images = self.draft_images.clone();
        images.extend(names);
        Ok((encoded, images))
    }
}

impl App {
    fn ready_for_agent_images(&self) -> bool {
        self.agent_tab_shown()
            && !self.settings.open
            && !self.loading_agent_context()
            && !self.agent.chat.awaiting_reply()
    }

    pub(in crate::app) fn drop_agent_images(&mut self, paths: &[PathBuf], x: f32, y: f32) -> bool {
        if !self.ready_for_agent_images()
            || !self.agent_hits_current()
            || !(self.hits.agent.composer.contains(x, y) || self.hits.agent.list.contains(x, y))
            || !paths.iter().any(|p| image_file(p))
        {
            return false;
        }
        self.attach_image_files(paths);
        true
    }

    fn attach_image_files(&mut self, paths: &[PathBuf]) {
        let count = self.agent.chat.draft_images.len();
        let result = if count + paths.len() > MAX_PER_PROMPT {
            Err(t!("agent-image-limit").to_owned())
        } else {
            paths
                .iter()
                .try_for_each(|path| self.agent.chat.attach_from_disk(path))
        };
        if result.is_err() {
            self.agent.chat.draft_images.truncate(count);
        }
        self.finish_agent_attachment(result);
    }

    pub(in crate::app) fn paste_agent_images(&mut self) -> bool {
        if !self.ready_for_agent_images() {
            return false;
        }
        let files = self.clipboard_files();
        if !files.is_empty() {
            if !files.iter().all(|p| image_file(p)) {
                return false;
            }
            self.attach_image_files(&files);
            return true;
        }
        let Some(png) = self.clipboard.png() else {
            return false;
        };
        self.paste_agent_png(&png);
        true
    }

    pub(in crate::app::agent) fn paste_agent_png(&mut self, png: &[u8]) {
        let result = self.agent.chat.add_snapshot("clipboard.png", png);
        self.finish_agent_attachment(result);
    }

    fn finish_agent_attachment(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.agent.menu = None;
                self.set_focus(Focus::AgentInput);
                self.save_agent_chat();
            }
            Err(e) => self.notify(NoticeKind::Warning, e),
        }
        self.request_redraw();
    }

    pub(in crate::app::agent) fn remove_agent_image(&mut self, index: usize) {
        if index < self.agent.chat.draft_images.len() {
            self.agent.chat.draft_images.remove(index);
            if let Err(err) = self.write_agent_chat() {
                self.agent_store_error(err);
            }
            self.set_focus(Focus::AgentInput);
            self.request_redraw();
        }
    }
}
