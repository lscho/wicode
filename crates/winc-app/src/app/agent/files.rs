//! File capabilities, editor snapshots, and optimistic writes bound to the reviewed content.
use super::*;
use cap_std::fs::{Dir, OpenOptions};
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
    instructions: BTreeMap<PathBuf, String>,
    pub(super) buffers: Buffers,
    pub(super) store: Option<checkpoint::Store>,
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
        let mut after = if call.name == "edit_file" {
            let old = args.string("old_text").ok_or("Missing old_text")?;
            let new = args.string("new_text").ok_or("Missing new_text")?;
            let text = before.as_ref().ok_or("File does not exist")?;
            if old.is_empty() || text.matches(&old).count() != 1 {
                return Err("old_text must match exactly once".into());
            }
            text.replacen(&old, &new, 1)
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
        Ok(Arc::new(Edit {
            workspace: self.root.clone(),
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

    fn check_write_path(&self, path: &Path) -> Result<(), String> {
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
        if Some(<[u8; 32]>::from(Sha256::digest(bytes))) != edit.digest {
            return Err(t!("agent-undo-conflict").to_owned());
        }
        dir.remove_file(name).map_err(|e| e.to_string())
    }

    pub(super) fn walk(
        &self,
        from: &str,
        query: Option<&str>,
        limit: usize,
        cancel: &Cancel,
    ) -> Result<String, String> {
        use std::fmt::Write;
        let path = relative(from)?;
        let resolved = self.dir.canonicalize(&path).map_err(|e| e.to_string())?;
        let dir = self.root.join(resolved);
        let mut builder = winc_search::walker(&dir);
        builder.sort_by_file_name(|a, b| a.cmp(b));
        let mut result = String::new();
        let mut count = 0;
        for entry in builder.build().filter_map(Result::ok) {
            if cancel.is_cancelled() {
                return Err("Cancelled".into());
            }
            if count >= limit || result.len() >= FILE_LIMIT {
                break;
            }
            let Some(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() || (!kind.is_file() && !kind.is_dir()) {
                continue;
            }
            let Ok(relative) = entry.path().strip_prefix(&self.root) else {
                continue;
            };
            if relative.as_os_str().is_empty() {
                continue;
            }
            let rel = relative.to_string_lossy();
            if let Some(query) = query {
                if !kind.is_file() {
                    continue;
                }
                let Ok(text) = self.read(&rel) else { continue };
                for (i, line) in text
                    .lines()
                    .enumerate()
                    .filter(|(_, line)| line.contains(query))
                {
                    let _ = writeln!(
                        result,
                        "{rel}:{}: {}",
                        i + 1,
                        line.chars().take(1000).collect::<String>()
                    );
                    count += 1;
                    if count == limit || result.len() >= FILE_LIMIT {
                        break;
                    }
                }
            } else {
                let _ = writeln!(result, "{rel}{}", if kind.is_dir() { "/" } else { "" });
                count += 1;
            }
        }
        Ok(result)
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
