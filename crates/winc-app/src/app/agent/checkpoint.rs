//! Exact working-file revisions for shell commands and external agent runtimes.
//! A capture is private to the worker. Only files that actually changed enter
//! the project's durable, content-addressed chat store.
use super::*;
use cap_std::fs::Dir;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read, Write};

mod capture;
mod pack;
mod record;
mod restore;
mod writers;
pub(super) use restore::parent_dir;
pub(crate) use writers::WorkspaceWrite;
#[cfg(test)]
mod tests;
pub(super) use capture::mode;

#[derive(Clone, Debug)]
pub(super) struct Store(pub(super) PathBuf);

impl AgentChat {
    pub(super) fn checkpoint_store(&mut self) -> io::Result<Store> {
        if let Some(store) = self.object_store() {
            return Ok(store);
        }
        let scratch = tempfile::Builder::new()
            .prefix("winc-agent-history-")
            .tempdir()?;
        let store = Store(scratch.path().join("objects"));
        self.scratch_store = Some(Arc::new(scratch));
        Ok(store)
    }

    pub(super) fn object_store(&self) -> Option<Store> {
        let dir = self
            .sessions
            .directory
            .as_deref()
            .or_else(|| self.scratch_store.as_ref().map(|scratch| scratch.path()))?;
        Some(Store(dir.join("objects")))
    }

    pub(crate) fn media_directory(&self) -> Option<PathBuf> {
        Some(self.object_store()?.media_directory())
    }

    pub(crate) fn attachment_directory(&self) -> Option<PathBuf> {
        Some(self.object_store()?.attachment_directory())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Version {
    pub(super) hash: String,
    pub(super) len: u64,
    // Regular files preserve permission bits. Link targets are stored verbatim.
    pub(super) mode: u32,
    pub(super) kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    File,
    Link,
    DirectoryLink,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiskChange {
    pub(super) path: PathBuf,
    pub(super) before: Option<Version>,
    pub(super) after: Option<Version>,
    /// External tools can run concurrently with an editor or another process.
    /// Their workspace differences require the user's choice of paths.
    pub(super) observed: bool,
}

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

pub(super) fn private_dir(path: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.recursive(true).create(path)
}

fn copy_hashed(
    mut input: impl Read,
    mut output: impl Write,
    cancel: &Cancel,
) -> io::Result<(String, u64)> {
    let mut buffer = [0u8; 64 * 1024];
    let mut hash = Sha256::new();
    let mut len = 0;
    loop {
        if cancel.is_cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
        }
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        output.write_all(&buffer[..n])?;
        len += n as u64;
    }
    Ok((format!("{:x}", hash.finalize()), len))
}

fn path_bytes(path: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect()
    }
    #[cfg(not(any(unix, windows)))]
    {
        path.to_string_lossy().as_bytes().to_vec()
    }
}

fn bytes_path(bytes: &[u8]) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let (pairs, tail) = bytes.as_chunks::<2>();
        if !tail.is_empty() {
            return None;
        }
        let wide: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        Some(PathBuf::from(std::ffi::OsString::from_wide(&wide)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::str::from_utf8(bytes).ok().map(PathBuf::from)
    }
}

fn safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(
            |c| matches!(c, std::path::Component::Normal(n) if !n.eq_ignore_ascii_case(".git")),
        )
}

impl Store {
    pub(super) fn media_directory(&self) -> PathBuf {
        self.0.join("media")
    }

    pub(super) fn attachment_directory(&self) -> PathBuf {
        self.0.join("attachments")
    }

    pub(super) fn attachment_path(&self, name: &Path) -> io::Result<PathBuf> {
        if !images::valid_attachment_name(name) {
            return Err(other("Invalid saved image attachment"));
        }
        Ok(self.attachment_directory().join(name))
    }

    pub(super) fn verified_attachment(&self, name: &Path) -> io::Result<PathBuf> {
        let path = self.attachment_path(name)?;
        let dir = Dir::open_ambient_dir(self.attachment_directory(), cap_std::ambient_authority())?;
        let file = images::open_saved_image(&dir, name)?;
        let (hash, _) = copy_hashed(file, io::sink(), &Cancel::default())?;
        if name.file_stem().and_then(|s| s.to_str()) != Some(hash.as_str()) {
            return Err(other("Saved image contents changed"));
        }
        Ok(path)
    }

    /// The runtime accepts a local filename. Pin the bytes that the user actually
    /// attached so an unaccepted request can be submitted again after an edit.
    pub(super) fn pin_attachment(&self, root: &Path, path: &Path) -> io::Result<PathBuf> {
        let rel = path
            .strip_prefix(root)
            .map_err(|_| other("Image outside the workspace"))?;
        let dir = Dir::open_ambient_dir(root, cap_std::ambient_authority())?;
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK);
        }
        let input = dir.open_with(rel, &options)?;
        if !input.metadata()?.is_file() || !images::image_file(path) {
            return Err(other("Expected an image file"));
        }
        self.save_attachment(path, input)
    }

    pub(super) fn save_attachment(&self, source: &Path, input: impl Read) -> io::Result<PathBuf> {
        let directory = self.attachment_directory();
        private_dir(&directory)?;
        let mut file = tempfile::NamedTempFile::new_in(&directory)?;
        let (hash, _) = copy_hashed(input, &mut file, &Cancel::default())?;
        let ext = source
            .extension()
            .and_then(|s| s.to_str())
            .ok_or_else(|| other("Missing image extension"))?;
        let name = PathBuf::from(format!("{hash}.{}", ext.to_ascii_lowercase()));
        let stored = self.attachment_path(&name)?;
        file.as_file().sync_all()?;
        if let Err(e) = file.persist_noclobber(&stored) {
            if e.error.kind() != io::ErrorKind::AlreadyExists {
                return Err(e.error);
            }
            self.verified_attachment(&name)?;
        }
        Ok(name)
    }

    pub(super) fn record_file(&self, bytes: &[u8], mode: u32) -> io::Result<Version> {
        let hash = format!("{:x}", Sha256::digest(bytes));
        let v = Version {
            hash,
            len: bytes.len() as u64,
            mode,
            kind: Kind::File,
        };
        let path = self.path(&v.hash)?;
        if path.is_file() {
            self.verified(&v, io::sink())?;
            return Ok(v);
        }
        private_dir(&self.0)?;
        let mut object = tempfile::NamedTempFile::new_in(&self.0)?;
        object.write_all(bytes)?;
        object.as_file().sync_all()?;
        match object.persist_noclobber(path) {
            Ok(_) => Ok(v),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                self.verified(&v, io::sink())?;
                Ok(v)
            }
            Err(e) => Err(e.error),
        }
    }

    fn path(&self, hash: &str) -> io::Result<PathBuf> {
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(other("Invalid checkpoint digest"));
        }
        Ok(self.0.join(hash))
    }

    fn retain(&self, input: impl Read, version: &Version) -> io::Result<()> {
        let path = self.path(&version.hash)?;
        if path.is_file() {
            return self.verified(version, io::sink());
        }
        private_dir(&self.0)?;
        let mut out = tempfile::NamedTempFile::new_in(&self.0)?;
        let (hash, len) = copy_hashed(input, &mut out, &Cancel::default())?;
        if hash != version.hash || len != version.len {
            return Err(other("Invalid checkpoint contents"));
        }
        out.as_file().sync_all()?;
        match out.persist_noclobber(path) {
            Ok(_) => Ok(()),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                self.verified(version, io::sink())
            }
            Err(e) => Err(e.error),
        }
    }

    fn verified(&self, v: &Version, output: impl Write) -> io::Result<()> {
        let (hash, len) = copy_hashed(
            fs::File::open(self.path(&v.hash)?)?,
            output,
            &Cancel::default(),
        )?;
        if hash != v.hash || len != v.len {
            return Err(other("Invalid checkpoint contents"));
        }
        Ok(())
    }
}

/// The worker owns both ends of the observation, including on cancellation or a
/// nonzero exit. Filesystem differences alone do not identify the writer.
pub(super) fn observe<T>(
    root: &Path,
    store: Option<&Store>,
    cancel: &Cancel,
    emit: &dyn Fn(AgentEvent),
    run: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let Some(store) = store else {
        return run();
    };
    let failed = |error: io::Error| {
        emit(AgentEvent::CheckpointWarning(t!(
            "agent-checkpoint-unavailable",
            error = error.to_string()
        )))
    };
    let observation = writers::Observation::begin();
    let snapshot = match capture::Snapshot::take(root, store, cancel) {
        Ok(snapshot) => Some(snapshot),
        Err(e) => {
            if !cancel.is_cancelled() {
                failed(e);
            }
            None
        }
    };
    if cancel.is_cancelled() {
        return Err("Cancelled".into());
    }
    let result = run();
    if let Some(snapshot) = snapshot {
        match snapshot.finish(store, &observation) {
            Ok((changes, preserved)) => {
                if !changes.is_empty() {
                    emit(AgentEvent::Checkpoint(
                        changes.into_iter().map(DiskChange::into_change).collect(),
                    ));
                }
                if !preserved.is_empty() {
                    emit(AgentEvent::CheckpointWarning(t!(
                        "agent-checkpoint-preserved",
                        paths = preserved.join(", ")
                    )));
                }
            }
            Err(e) => failed(e),
        }
    }
    result
}

// The window event loop can stop dispatching before a cancelled worker finishes.
// Keep the original file events in the owning chat's channel until they are saved.
pub(super) fn route_file_event(
    event: AgentEvent,
    channel: Option<&std::sync::mpsc::Sender<AgentEvent>>,
) -> AgentEvent {
    if let Some(tx) = channel
        && matches!(
            event,
            AgentEvent::Changed(_) | AgentEvent::Checkpoint(_) | AgentEvent::CheckpointWarning(_)
        )
    {
        return match tx.send(event) {
            Ok(()) => AgentEvent::FilesReady,
            Err(e) => e.0,
        };
    }
    event
}

impl AgentChat {
    pub(super) fn file_channel(&mut self) -> std::sync::mpsc::Sender<AgentEvent> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.file_events = Some(rx);
        tx
    }

    pub(super) fn read_file_events(&mut self) {
        if let Some(rx) = self.file_events.take() {
            for event in rx.try_iter() {
                self.update(event);
            }
            self.file_events = Some(rx);
        }
    }

    pub(super) fn finish_file_events(&mut self, deadline: std::time::Instant) {
        if let Some(rx) = self.file_events.take() {
            loop {
                match rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                {
                    Ok(event) => self.update(event),
                    Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {
                        self.update(AgentEvent::CheckpointWarning(
                            t!("agent-checkpoint-exit").to_owned(),
                        ));
                        break;
                    }
                }
            }
        }
    }
}
