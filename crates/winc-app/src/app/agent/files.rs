//! File capabilities, editor snapshots, and optimistic writes bound to the reviewed content.
use super::*;
mod edits;
mod pages;
use cap_std::fs::{Dir, OpenOptions};
pub(super) use edits::diagnostics;
pub(super) use pages::{is_read, page};
use ropey::Rope;
use std::io::{self, Read, Write};
use std::sync::Arc;
use winc_editor::DocumentId;
use winc_editor::encoding::{Encoding, decode_unknown};

pub(super) const MAX_TEXT: usize = 2 << 20;
// Keep the version check and replacement together across workers in this Winc process.
pub(super) static COMMIT: Mutex<()> = Mutex::new(());
pub(super) type Buffers = BTreeMap<PathBuf, (DocumentId, u64, Rope)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) path: String,
    pub(crate) before: Option<String>,
    pub(crate) after: String,
    pub(super) turn: Option<usize>,
    pub(super) disk: Option<checkpoint::DiskChange>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Edit {
    pub(crate) change: Change,
    pub(super) created_here: bool,
    workspace: PathBuf,
    pub(super) buffer: Option<(DocumentId, u64)>,
    digest: Option<[u8; 32]>,
    encoding: Encoding,
}
#[derive(Debug, Clone)]
pub(crate) enum Decision {
    Allow,
    Buffer(DocumentId, u64),
    Text(String),
    Deny,
    Cancel,
    Error(String),
}

pub(super) struct Files {
    pub(super) root: PathBuf,
    dir: Dir,
    observed: Mutex<BTreeMap<PathBuf, [u8; 32]>>,
    // Only a successful, create-new file tool operation can establish ownership.
    // A snapshot, a model message or a shell claiming success cannot.
    created: BTreeMap<PathBuf, CreatedFile>,
    instructions: BTreeMap<PathBuf, String>,
    pub(super) buffers: Buffers,
    pub(super) store: Option<checkpoint::Store>,
}

#[derive(PartialEq, Eq)]
struct CreatedFile {
    hash: [u8; 32],
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl CreatedFile {
    fn at(dir: &Dir, path: &Path, hash: [u8; 32]) -> Option<Self> {
        #[cfg(unix)]
        use cap_std::fs::MetadataExt;
        let meta = dir.symlink_metadata(path).ok()?;
        meta.is_file().then(|| Self {
            hash,
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        })
    }
}

pub(super) fn relative(path: &str) -> Result<PathBuf, String> {
    let mut out = PathBuf::new();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(name) => out.push(name),
            Component::CurDir => {}
            _ => return Err("Expected a workspace-relative path without parent components".into()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    Ok(out)
}

fn regular(dir: &Dir, path: &Path) -> io::Result<Vec<u8>> {
    read_limited(dir, path, MAX_TEXT)
}

pub(super) fn read_limited(dir: &Dir, path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    if !dir.metadata(path)?.is_file() {
        return Err(io::Error::other("Expected a regular file"));
    }
    let file = dir.open_with(path, &options)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(io::Error::other(
            "File exceeds the size limit or is not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::other("File exceeds the size limit"));
    }
    Ok(bytes)
}

pub(super) fn decode(bytes: &[u8]) -> Result<(String, Encoding), String> {
    if winc_editor::looks_binary(bytes) {
        return Err("Binary file".into());
    }
    let (text, enc) = decode_unknown(bytes);
    if enc.key().is_none() {
        return Err("File cannot be decoded losslessly".into());
    }
    Ok((text, enc))
}

impl Files {
    pub(super) fn open(root: &Path, buffers: Buffers) -> Result<Self, String> {
        let dir =
            Dir::open_ambient_dir(root, cap_std::ambient_authority()).map_err(|e| e.to_string())?;
        Ok(Self {
            root: root.to_owned(),
            dir,
            buffers,
            store: None,
            instructions: Default::default(),
            observed: Default::default(),
            created: Default::default(),
        })
    }

    pub(super) fn new_guidance(&mut self, path: &Path) -> String {
        let mut rules = Vec::new();
        for (name, body) in context::guidance(self, path) {
            if name.parent().is_none_or(|p| p.as_os_str().is_empty()) {
                continue;
            }
            if self.instructions.get(&name) != Some(&body) {
                rules.push(format!(
                    "{}\n{}",
                    name.display(),
                    body.chars().take(8000).collect::<String>()
                ));
                self.instructions.insert(name, body);
            }
        }
        rules.join("\n\n")
    }

    pub(super) fn visual_bytes(&self, rel: &Path) -> Result<Vec<u8>, String> {
        read_limited(&self.dir, rel, 8 << 20).map_err(|e| e.to_string())
    }

    pub(super) fn image_bytes(&self, rel: &Path) -> Result<Vec<u8>, String> {
        regular(&self.dir, rel).map_err(|e| e.to_string())
    }

    pub(super) fn buffer_allowed(&self, rel: &Path) -> bool {
        match self.dir.canonicalize(rel) {
            Ok(_) => true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.check_write_path(rel).is_ok(),
            Err(_) => false,
        }
    }

    pub(super) fn read(&self, rel: &str) -> Result<String, String> {
        let path = relative(rel)?;
        if let Some((_, _, rope)) = self.buffers.get(&self.root.join(&path)) {
            if !self.buffer_allowed(&path) {
                return Err("Buffer is outside this workspace".into());
            }
            if rope.len_bytes() > MAX_TEXT {
                return Err("Buffer exceeds the text limit".into());
            }
            return Ok(rope.to_string());
        }
        decode(&regular(&self.dir, &path).map_err(|e| e.to_string())?).map(|(text, _)| text)
    }

    pub(super) fn prepare(&self, call: &ai::ToolCall) -> Result<Arc<Edit>, String> {
        use sha2::{Digest, Sha256};
        let args = ToolArgs::parse(call);
        let rel = args.string("path").ok_or("Missing path")?;
        let path = relative(&rel)?;
        self.check_write_path(&path)?;
        let (before, encoding, digest, buffer) = if let Some((id, rev, rope)) =
            self.buffers.get(&self.root.join(&path))
        {
            if rope.len_bytes() > MAX_TEXT {
                return Err("Buffer exceeds the text limit".into());
            }
            (
                Some(rope.to_string()),
                Encoding::Utf8,
                None,
                Some((*id, *rev)),
            )
        } else {
            match regular(&self.dir, &path) {
                Ok(bytes) => {
                    let (text, enc) = decode(&bytes)?;
                    (Some(text), enc, Some(Sha256::digest(bytes).into()), None)
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (None, Encoding::Utf8, None, None),
                Err(e) => return Err(e.to_string()),
            }
        };
        self.check_observation(&path, before.as_deref())?;
        let mut after = if call.name == "edit_file" {
            edits::replace(before.as_deref().ok_or("File does not exist")?, &args)?
        } else {
            args.string("content").ok_or("Missing content")?
        };
        if after.len() > MAX_TEXT {
            return Err("Proposed change exceeds the text limit".into());
        }
        if before
            .as_ref()
            .is_some_and(|s| s.contains("\r\n") && !s.replace("\r\n", "").contains('\n'))
            && !after.contains("\r\n")
        {
            after = after.replace('\n', "\r\n");
        }
        if after.len() > MAX_TEXT {
            return Err("Proposed change exceeds the text limit".into());
        }
        Ok(Arc::new(Edit {
            workspace: self.root.clone(),
            created_here: digest.is_some_and(|hash| self.is_created_revision(&path, hash)),
            change: Change {
                path: rel,
                before,
                after,
                turn: None,
                disk: None,
            },
            buffer,
            digest,
            encoding,
        }))
    }

    pub(super) fn reversion(&self, path: &str, original: &str) -> Result<Arc<Edit>, String> {
        let mut edit = self.prepare(&ai::ToolCall {
            id: String::new(),
            name: "write_file".into(),
            arguments: Json::object([
                ("path", Json::String(path.to_owned())),
                ("content", Json::String(original.to_owned())),
            ])
            .compact(),
        })?;
        Arc::make_mut(&mut edit).change.after = original.to_owned();
        Ok(edit)
    }

    pub(super) fn record_edit(&mut self, edit: &Edit, saved: bool) -> Result<(), String> {
        use sha2::{Digest, Sha256};
        let path = relative(&edit.change.path)?;
        if saved
            && (edit.change.before.is_none() || edit.created_here)
            && let Some(file) = CreatedFile::at(
                &self.dir,
                &path,
                Sha256::digest(edit.change.after.as_bytes()).into(),
            )
        {
            self.created.insert(path.clone(), file);
        } else {
            self.created.remove(&path);
        }
        self.observe(&path, &edit.change.after);
        Ok(())
    }

    pub(super) fn created_paths(&self) -> impl Iterator<Item = &Path> {
        self.created.keys().map(PathBuf::as_path)
    }

    fn is_created_revision(&self, path: &Path, hash: [u8; 32]) -> bool {
        self.created.get(path).is_some_and(|version| {
            version.hash == hash && CreatedFile::at(&self.dir, path, hash).as_ref() == Some(version)
        })
    }

    pub(super) fn created_unchanged(&self, path: &Path) -> bool {
        use sha2::{Digest, Sha256};
        self.created.get(path).is_some_and(|version| {
            self.check_write_path(path).is_ok()
                && self.is_created_revision(path, version.hash)
                && regular(&self.dir, path)
                    .is_ok_and(|bytes| <[u8; 32]>::from(Sha256::digest(bytes)) == version.hash)
        })
    }

    pub(super) fn check_write_path(&self, path: &Path) -> Result<(), String> {
        let mut current = PathBuf::new();
        if path
            .components()
            .any(|part| matches!(part,Component::Normal(name) if name.eq_ignore_ascii_case(".git")))
        {
            return Err("Git metadata is read-only".into());
        }
        for part in path.components() {
            let Component::Normal(name) = part else {
                continue;
            };
            current.push(name);
            match self.dir.symlink_metadata(&current) {
                Ok(meta) if meta.is_symlink() => {
                    return Err("Edits through symbolic links are not supported".into());
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    }

    pub(super) fn commit(&self, edit: &Edit) -> Result<(), String> {
        self.commit_recorded(edit, None).map(|_| ())
    }

    pub(super) fn commit_recorded(
        &self,
        edit: &Edit,
        store: Option<&checkpoint::Store>,
    ) -> Result<Option<checkpoint::DiskChange>, String> {
        use sha2::{Digest, Sha256};
        if self.root != edit.workspace {
            return Err("This edit belongs to another workspace".into());
        }
        let path = relative(&edit.change.path)?;
        self.check_write_path(&path)?;
        if edit.buffer.is_some() {
            return Err("The originating editor buffer is closed".into());
        }
        let _writing = WorkspaceWrite::begin(&self.root.join(&path));
        let parent = checkpoint::parent_dir(&self.dir, &path, true)
            .map_err(|e| e.to_string())?
            .ok_or("Missing parent directory")?;
        let name = path.file_name().ok_or("Expected a file name")?;
        let bytes = edit
            .encoding
            .encode(&edit.change.after)
            .map_err(|c| format!("Character {c} is unavailable in this encoding"))?;
        let temp = format!(
            ".winc-agent-{}-{}",
            std::process::id(),
            NEXT_TICKET.fetch_add(1, Ordering::Relaxed)
        );
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = parent.open_with(&temp, &opts).map_err(|e| e.to_string())?;
        let result = (|| -> io::Result<Option<checkpoint::DiskChange>> {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            let _guard = COMMIT.lock().unwrap_or_else(PoisonError::into_inner);
            let record = |before: Option<&[u8]>, mode| -> io::Result<_> {
                let Some(store) = store else {
                    return Ok(None);
                };
                Ok(Some(checkpoint::DiskChange {
                    path: path.clone(),
                    observed: false,
                    before: before.map(|b| store.record_file(b, mode)).transpose()?,
                    after: Some(store.record_file(&bytes, mode)?),
                }))
            };
            match regular(&parent, Path::new(name)) {
                Ok(old)
                    if Some(<[u8; 32]>::from(Sha256::digest(old.as_slice()))) == edit.digest =>
                {
                    let meta = parent.symlink_metadata(name)?;
                    if meta.is_symlink() || meta.permissions().readonly() {
                        return Err(io::Error::other("File is read-only or a symbolic link"));
                    }
                    parent.set_permissions(&temp, meta.permissions())?;
                    let saved = record(Some(&old), checkpoint::mode(&meta))?;
                    parent.rename(&temp, &parent, name)?;
                    Ok(saved)
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound && edit.digest.is_none() => {
                    // Atomic create without replacing a concurrent writer.
                    let saved = record(None, checkpoint::mode(&parent.metadata(&temp)?))?;
                    parent.hard_link(&temp, &parent, name)?;
                    Ok(saved)
                }
                _ => Err(io::Error::other("File changed since review")),
            }
        })();
        let _ = parent.remove_file(temp);
        result.map_err(|e| e.to_string())
    }

    pub(super) fn remove_created(&self, edit: &Edit) -> Result<(), String> {
        self.remove_recorded(edit, None).map(|_| ())
    }

    pub(super) fn remove_preview(&mut self, edit: &Edit) -> Result<Option<Change>, String> {
        let path = relative(&edit.change.path)?;
        if !edit.created_here
            || !path.starts_with(".preview")
            || !edit
                .digest
                .is_some_and(|hash| self.is_created_revision(&path, hash))
        {
            return Err(t!("agent-undo-conflict").to_owned());
        }
        let record = self.remove_recorded(edit, self.store.as_ref())?;
        self.created.remove(&path);
        self.observed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&path);
        Ok(record.map(checkpoint::DiskChange::into_change))
    }

    fn remove_recorded(
        &self,
        edit: &Edit,
        store: Option<&checkpoint::Store>,
    ) -> Result<Option<checkpoint::DiskChange>, String> {
        if self.root != edit.workspace {
            return Err("This edit belongs to another workspace".into());
        }
        use sha2::{Digest, Sha256};
        let path = relative(&edit.change.path)?;
        self.check_write_path(&path)?;
        let _writing = WorkspaceWrite::begin(&self.root.join(&path));
        let dir = checkpoint::parent_dir(&self.dir, &path, false)
            .map_err(|e| e.to_string())?
            .ok_or("Missing parent directory")?;
        let name = path.file_name().ok_or("Missing file name")?;
        let _guard = COMMIT.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes = regular(&dir, Path::new(name)).map_err(|e| e.to_string())?;
        if Some(<[u8; 32]>::from(Sha256::digest(&bytes))) != edit.digest {
            return Err(t!("agent-undo-conflict").to_owned());
        }
        let meta = dir.symlink_metadata(name).map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err(t!("agent-undo-conflict").to_owned());
        }
        let record = if let Some(store) = store {
            Some(checkpoint::DiskChange {
                path: path.clone(),
                observed: false,
                before: Some(
                    store
                        .record_file(&bytes, checkpoint::mode(&meta))
                        .map_err(|e| e.to_string())?,
                ),
                after: None,
            })
        } else {
            None
        };
        if edit.created_here
            && !edit
                .digest
                .is_some_and(|hash| self.is_created_revision(&path, hash))
        {
            return Err(t!("agent-undo-conflict").to_owned());
        }
        dir.remove_file(name).map_err(|e| e.to_string())?;
        Ok(record)
    }
}

impl App {
    pub(super) fn agent_buffers(&self) -> Buffers {
        self.editor
            .documents
            .iter()
            .filter_map(|d| {
                Some((
                    d.path
                        .as_ref()
                        .filter(|p| self.agent_root().is_some_and(|root| p.starts_with(root)))?
                        .clone(),
                    (d.id, d.revision, d.text().rope()?.clone()),
                ))
            })
            .collect()
    }

    pub(super) fn reviewed_agent_buffer(&self, edit: &Edit) -> Result<Option<DocumentId>, String> {
        self.check_agent_worktree()?;
        let root = self
            .agent_root()
            .filter(|root| *root == edit.workspace)
            .ok_or("This edit belongs to another workspace")?;
        let path = root.join(relative(&edit.change.path)?);
        if self.link.shared.opened_elsewhere(&path, self.link.key) || self.editor.all_locked() {
            return Err("File is locked or open in another window".into());
        }
        let Some(doc) = self
            .editor
            .documents
            .iter()
            .find(|d| d.path.as_ref() == Some(&path))
        else {
            return if edit.buffer.is_none() {
                Ok(None)
            } else {
                Err("Editor buffer was closed during review".into())
            };
        };
        if doc.readonly_reason().is_some()
            || doc.in_provisional()
            || edit.buffer.is_some_and(|b| b != (doc.id, doc.revision))
            || !doc
                .text()
                .rope()
                .is_some_and(|r| edit.change.before.as_deref().is_some_and(|old| r == old))
        {
            return Err("Editor buffer changed during review or is read-only".into());
        }
        Ok(Some(doc.id))
    }

    pub(super) fn apply_open_agent_edit(&mut self, edit: &Edit) -> Decision {
        use winc_core::{EditKind, Selection, Transaction};
        let id = match self.reviewed_agent_buffer(edit) {
            Ok(Some(id)) => id,
            Ok(None) => return Decision::Allow,
            Err(error) => return Decision::Error(error),
        };
        let Some(doc) = self.editor.document_mut(id) else {
            return Decision::Deny;
        };
        let changes = winc_core::diff::line_changes(
            edit.change.before.as_deref().unwrap_or_default(),
            &edit.change.after,
        );
        let before = doc.selection;
        let mapped = winc_core::diff::map_positions(&changes, &[before.anchor, before.head]);
        doc.apply(Transaction::new(
            changes,
            before,
            Selection::new(mapped[0], mapped[1]),
            EditKind::Other,
        ));
        let result = Decision::Buffer(doc.id, doc.revision);
        self.lsp_documents_changed();
        self.relayout();
        result
    }

    pub(super) fn show_agent_change(&mut self, change: &Change) {
        use winc_editor::diff_view::{DiffSide, DiffView};
        let lang = winc_syntax::detect(&change.path);
        let mut view = DiffView::new(
            DiffSide::new(
                t!("agent-before").to_owned(),
                change.before.as_deref().unwrap_or(""),
                None,
                lang,
            ),
            DiffSide::new(t!("agent-after").to_owned(), &change.after, None, lang),
        );
        view.snapshot_path = self
            .agent_root()
            .zip(relative(&change.path).ok())
            .map(|(root, path)| root.join(path));
        self.show_compare(&format!("Agent · {}", change.path), view);
    }
}
