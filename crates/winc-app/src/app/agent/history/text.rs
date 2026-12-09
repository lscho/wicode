//! Durable bodies for large replies and tool results. The manifest keeps a preview.
use super::super::{AgentChat, App, Message, Role, ToolStatus, checkpoint, estimate_tokens, logs};
use crate::app::UserEvent;
use crate::winc::WindowProxy;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use winc_config::Json;
use winc_editor::shell::Cancel;

const INLINE_BYTES: usize = 4096;
const PREVIEW_BYTES: usize = 512;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Text {
    preview: String,
    object: Option<logs::Object>,
    tokens: Option<usize>,
}

impl From<String> for Text {
    fn from(preview: String) -> Self {
        Self {
            preview,
            object: None,
            tokens: None,
        }
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

// Borrowing never performs disk I/O. Rendering and replay use the explicitly
// loaded body when the row has an archive.
impl std::ops::Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        self.preview()
    }
}

#[cfg(test)]
impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.preview() == *other
    }
}

impl Text {
    pub(crate) fn preview(&self) -> &str {
        &self.preview
    }

    pub(crate) fn object(&self) -> Option<&logs::Object> {
        self.object.as_ref()
    }

    pub(in crate::app::agent) fn tokens(&self) -> usize {
        self.tokens
            .unwrap_or_else(|| estimate_tokens(self.preview()))
    }

    pub(in crate::app::agent) fn decode(preview: &str, object: Option<&Json>) -> Option<Self> {
        Some(Self {
            preview: preview.to_owned(),
            object: match object {
                Some(object) => Some(logs::Object::decode(object)?),
                None => None,
            },
            tokens: object
                .and_then(|v| v.get("tokens")?.as_number())
                .filter(|n| n.fract() == 0.0 && (0.0..=logs::LIMIT as f64).contains(n))
                .map(|n| n as usize),
        })
    }

    pub(in crate::app::agent) fn encode_object(&self) -> Option<Json> {
        let object = self.object.as_ref()?;
        Some(Json::object(object.fields().into_iter().chain(
            self.tokens.map(|n| ("tokens", Json::Number(n as f64))),
        )))
    }

    pub(crate) fn push_str(&mut self, text: &str) {
        // Streaming rows are stored inline until their turn completes.
        assert!(self.object.is_none());
        self.preview.push_str(text);
    }

    pub(in crate::app::agent) fn read<'a>(
        &'a self,
        store: Option<&checkpoint::Store>,
        cancel: &Cancel,
    ) -> io::Result<Cow<'a, str>> {
        let Some(object) = self.object() else {
            return Ok(Cow::Borrowed(self.preview()));
        };
        let dir = store
            .map(directory)
            .ok_or_else(|| io::Error::other("Missing chat store"))?;
        object.read_in(&dir, cancel).map(Cow::Owned)
    }
}

pub(in crate::app::agent) fn directory(store: &checkpoint::Store) -> PathBuf {
    store.0.join("message-bodies")
}

impl AgentChat {
    pub(in crate::app::agent) fn message_bodies(&self) -> Option<PathBuf> {
        self.object_store().as_ref().map(directory)
    }

    pub(in crate::app::agent) fn read_body<'a>(
        &'a self,
        message: &'a Message,
    ) -> io::Result<Cow<'a, str>> {
        if let Some(object) = message.text.object()
            && let Some(Some(text)) = self.layout.bodies.loaded.get(object)
        {
            return Ok(Cow::Borrowed(text));
        }
        message
            .text
            .read(self.object_store().as_ref(), &Cancel::default())
    }
}

impl App {
    pub(crate) fn agent_body_source(&self) -> (Option<PathBuf>, Option<WindowProxy>) {
        (self.agent.chat.message_bodies(), self.link.proxy.clone())
    }
}

pub(crate) enum Body {
    Complete(Arc<str>),
    Loading,
    Unavailable,
}

type Loaded = BTreeMap<logs::Object, Option<Arc<str>>>;

#[derive(Default)]
pub(crate) struct Cache {
    wanted: BTreeSet<logs::Object>,
    loaded: Loaded,
    pending: Option<(BTreeSet<logs::Object>, Task<Loaded>)>,
}

impl Cache {
    pub(in crate::app::agent) fn result(&self, object: &logs::Object) -> Option<Option<&str>> {
        self.loaded.get(object).map(Option::as_deref)
    }

    pub(crate) fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn begin_frame(&mut self) {
        if let Some(done) = self.pending.as_ref().and_then(|(_, work)| work.take()) {
            self.pending = None;
            self.loaded.extend(done);
        }
        self.wanted.clear();
    }

    pub(crate) fn get(
        &mut self,
        object: &logs::Object,
        dir: Option<&Path>,
        proxy: Option<&WindowProxy>,
    ) -> Body {
        self.wanted.insert(object.clone());
        if proxy.is_none()
            && !self.loaded.contains_key(object)
            && let Some(dir) = dir
        {
            let text = object.read_in(dir, &Cancel::default()).ok().map(Arc::from);
            self.loaded.insert(object.clone(), text);
        }
        match self.loaded.get(object) {
            Some(Some(text)) => Body::Complete(text.clone()),
            Some(None) => Body::Unavailable,
            None if dir.is_none() => Body::Unavailable,
            None => Body::Loading,
        }
    }

    pub(crate) fn finish_frame(&mut self, dir: Option<PathBuf>, proxy: Option<&WindowProxy>) {
        self.loaded.retain(|object, _| self.wanted.contains(object));
        if self
            .pending
            .as_ref()
            .is_some_and(|(objects, _)| objects.is_disjoint(&self.wanted))
        {
            self.pending = None;
        }
        if let (None, Some(dir), Some(proxy)) = (&self.pending, dir, proxy) {
            let objects: BTreeSet<_> = self
                .wanted
                .iter()
                .filter(|&object| !self.loaded.contains_key(object))
                .cloned()
                .collect();
            if !objects.is_empty() {
                let requested = objects.clone();
                let work = Task::start(Some(proxy), move |cancel| {
                    let mut loaded = BTreeMap::new();
                    for object in objects {
                        if cancel.is_cancelled() {
                            break;
                        }
                        let text = object.read_in(&dir, cancel).ok().map(Arc::from);
                        loaded.insert(object, text);
                    }
                    loaded
                });
                self.pending = Some((requested, work));
            }
        }
    }
}

pub(in crate::app::agent) struct Task<T> {
    cancel: Cancel,
    done: mpsc::Receiver<T>,
}

impl<T: Send + 'static> Task<T> {
    pub(in crate::app::agent) fn start(
        proxy: Option<&WindowProxy>,
        work: impl FnOnce(&Cancel) -> T + Send + 'static,
    ) -> Self {
        let cancel = Cancel::default();
        let worker = cancel.clone();
        let (send, done) = mpsc::channel();
        match proxy.cloned() {
            Some(proxy) => winc_editor::background::spawn(move || {
                let _ = send.send(work(&worker));
                let _ = proxy.send_event(UserEvent::AgentHistoryDataReady);
            }),
            None => {
                let _ = send.send(work(&worker));
            }
        }
        Self { cancel, done }
    }

    pub(in crate::app::agent) fn take(&self) -> Option<T> {
        self.done.try_recv().ok()
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(in crate::app::agent) fn archive_candidate(message: &Message) -> bool {
    let text = &message.text;
    let eligible = match &message.role {
        Role::Assistant | Role::Partial => true,
        Role::Tool(tool) => {
            matches!(tool.status, ToolStatus::Done | ToolStatus::Verified)
                && tool.call.name != "run_command"
        }
        _ => false,
    };
    eligible
        && text.object().is_none()
        && (INLINE_BYTES..=logs::LIMIT).contains(&text.preview().len())
}

pub(in crate::app::agent) fn archive(
    message: &Message,
    store: &checkpoint::Store,
) -> io::Result<Option<Text>> {
    if !archive_candidate(message) {
        return Ok(None);
    }
    let preview = message.text.preview();
    let object = logs::Object::save_in(&directory(store), preview)?;
    let end = winc_search::complete_prefix(&preview.as_bytes()[..PREVIEW_BYTES]);
    Ok(Some(Text {
        preview: preview[..end].to_owned(),
        object: Some(object),
        tokens: Some(estimate_tokens(preview)),
    }))
}
