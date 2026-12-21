use super::pack::Pack;
use super::*;

pub(in crate::app::agent) struct Snapshot {
    root: PathBuf,
    _lease: fs::File,
    pack: Pack,
    files: BTreeMap<PathBuf, Version>,
    dirs: BTreeSet<PathBuf>,
    // Names that already existed but were excluded. An ignore-rule change
    // can reveal them later. They must never be classified as new files.
    excluded: BTreeSet<PathBuf>,
}

#[cfg(unix)]
pub(in crate::app::agent) fn mode(meta: &cap_std::fs::Metadata) -> u32 {
    use cap_std::fs::PermissionsExt;
    meta.permissions().mode() & 0o777
}
#[cfg(not(unix))]
pub(in crate::app::agent) fn mode(meta: &cap_std::fs::Metadata) -> u32 {
    u32::from(meta.permissions().readonly())
}

pub(super) fn version(
    dir: &Dir,
    rel: &Path,
    pack: Option<&mut Pack>,
    cancel: &Cancel,
) -> io::Result<Option<Version>> {
    if !safe_relative(rel) {
        return Err(other("Invalid checkpoint path"));
    }
    let Some(parent) = restore::parent_dir(dir, rel, false)? else {
        return Ok(None);
    };
    let dir = &parent;
    let rel = Path::new(
        rel.file_name()
            .ok_or_else(|| other("Invalid checkpoint path"))?,
    );
    let meta = match dir.symlink_metadata(rel) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let capture = |input: &mut dyn Read| match pack {
        Some(pack) => pack.capture(input, cancel),
        None => copy_hashed(input, io::sink(), cancel),
    };
    let (kind, mode, hash, len) = if meta.is_symlink() {
        #[cfg(windows)]
        let directory = {
            use cap_std::fs::OpenOptionsExt;
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_ATTRIBUTE_DIRECTORY, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            };

            // Inspect the link itself. Its target can be missing or outside the project.
            let mut options = cap_std::fs::OpenOptions::new();
            options
                .access_mode(0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
            let metadata = dir.open_with(rel, &options)?.into_std().metadata()?;
            if !metadata.is_symlink() {
                return Err(other("Symbolic link changed during checkpoint"));
            }
            metadata.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0
        };
        #[cfg(not(windows))]
        let directory = false;
        let bytes = path_bytes(&dir.read_link_contents(rel)?);
        let (hash, len) = capture(&mut bytes.as_slice())?;
        (
            if directory {
                Kind::DirectoryLink
            } else {
                Kind::Link
            },
            0,
            hash,
            len,
        )
    } else if meta.is_file() {
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let mut input = dir.open_with(rel, &options)?;
        let opened = input.metadata()?;
        if !opened.is_file() {
            return Err(other("File changed during checkpoint"));
        }
        let (hash, len) = capture(&mut input)?;
        (Kind::File, mode(&opened), hash, len)
    } else {
        return Err(other(format!(
            "Expected a regular file or symbolic link: {}",
            rel.display()
        )));
    };
    Ok(Some(Version {
        kind,
        mode,
        hash,
        len,
    }))
}

impl Snapshot {
    pub(in crate::app::agent) fn take(
        root: &Path,
        store: &Store,
        cancel: &Cancel,
    ) -> io::Result<Self> {
        let root = root.canonicalize()?;
        let (temp, lease) = staging_directory(store)?;
        let mut snapshot = Self {
            root,
            _lease: lease,
            pack: Pack::new(temp),
            files: BTreeMap::new(),
            dirs: BTreeSet::new(),
            excluded: BTreeSet::new(),
        };
        snapshot.scan(store, cancel, true)?;
        snapshot.pack.flush()?;
        Ok(snapshot)
    }

    fn scan(&mut self, store: &Store, cancel: &Cancel, before: bool) -> io::Result<()> {
        let dir = Dir::open_ambient_dir(&self.root, cap_std::ambient_authority())?;
        let mut builder = winc_search::walker(&self.root);
        builder.follow_links(false);
        let (_, rules) = winc_search::rules_for(&self.root);
        let objects = store.0.canonicalize()?;
        // Saving transcript blocks while a command runs is Winc's own activity.
        let history = objects
            .parent()
            .and_then(Path::parent)
            .filter(|p| p.ends_with("agent-chats"))
            .map(Path::to_owned);
        if self.root.starts_with(&objects)
            || history.as_ref().is_some_and(|p| self.root.starts_with(p))
        {
            return Err(other("Workspace is inside chat storage"));
        }
        builder.filter_entry(move |entry| {
            let p = entry.path();
            p != objects
                && history.as_deref() != Some(p)
                && !entry.file_name().eq_ignore_ascii_case(".git")
                && !rules.excludes(p, entry.file_type().is_some_and(|k| k.is_dir()))
        });
        for entry in builder.build() {
            if cancel.is_cancelled() {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
            }
            let entry = entry.map_err(other)?;
            let rel = entry.path().strip_prefix(&self.root).map_err(other)?;
            let Some(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                self.dirs.insert(rel.to_owned());
                if before {
                    self.excluded.remove(rel);
                    let at = if rel.as_os_str().is_empty() {
                        Path::new(".")
                    } else {
                        rel
                    };
                    for child in dir.read_dir(at)? {
                        self.excluded.insert(rel.join(child?.file_name()));
                    }
                }
            } else if (kind.is_symlink() || kind.is_file())
                && let Some(v) = version(&dir, rel, before.then_some(&mut self.pack), cancel)?
            {
                self.files.insert(rel.to_owned(), v);
                self.excluded.remove(rel);
            }
        }
        Ok(())
    }

    pub(super) fn finish(
        mut self,
        store: &Store,
        observation: &writers::Observation,
    ) -> io::Result<(Vec<DiskChange>, Vec<String>)> {
        // Cancellation stops the command. Its writes still need a final snapshot.
        let cancel = Cancel::default();
        let before = std::mem::take(&mut self.files);
        let dirs_before = std::mem::take(&mut self.dirs);
        let excluded = std::mem::take(&mut self.excluded);
        self.scan(store, &cancel, false)?;
        let dir = Dir::open_ambient_dir(&self.root, cap_std::ambient_authority())?;
        let paths: BTreeSet<_> = before.keys().chain(self.files.keys()).collect();
        let mut changes = Vec::new();
        for path in paths {
            let old = before.get(path);
            if old.is_none() && path.ancestors().any(|p| excluded.contains(p)) {
                continue;
            }
            if dirs_before.contains(path) || self.dirs.contains(path) {
                return Err(other(format!(
                    "{} · {}",
                    path.display(),
                    t!("agent-checkpoint-type-change")
                )));
            }
            let after = match self.files.get(path) {
                Some(v) => Some(v.clone()),
                // A change to ignore rules can hide a previously included file.
                None => version(&dir, path, None, &cancel)?,
            };
            if after.as_ref() == old {
                continue;
            }
            if let Some(v) = &after {
                // Only changed files need a second copy. Verify the final bytes
                // still match the scan before retaining them in durable storage.
                if version(&dir, path, Some(&mut self.pack), &cancel)?.as_ref() != Some(v) {
                    return Err(other(format!(
                        "{} · {}",
                        path.display(),
                        t!("agent-undo-conflict")
                    )));
                }
            }
            changes.push(DiskChange {
                path: path.clone(),
                before: old.cloned(),
                after,
                observed: true,
            });
        }
        let preserved = observation.filter(&self.root, &mut changes);
        self.pack.retain(store, &changes)?;
        Ok((changes, preserved))
    }
}

// A process may exit before TempDir drops. A per-capture file lock separates
// abandoned baseline copies from captures still owned by another Winc process.
fn staging_directory(store: &Store) -> io::Result<(tempfile::TempDir, fs::File)> {
    let staging = store.0.join("captures");
    private_dir(&staging)?;
    let gate = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(staging.join(".lock"))?;
    gate.lock()?;
    for entry in fs::read_dir(&staging)? {
        let entry = entry?;
        if !entry.file_name().to_string_lossy().starts_with("turn-")
            || !entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            continue;
        }
        let path = entry.path();
        match fs::File::options()
            .read(true)
            .write(true)
            .open(path.join(".owner"))
        {
            Ok(owner) if owner.try_lock().is_ok() => {
                drop(owner);
                let _ = fs::remove_dir_all(path);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let _ = fs::remove_dir(path);
            }
            _ => {}
        }
    }
    let temp = tempfile::Builder::new()
        .prefix("turn-")
        .tempdir_in(staging)?;
    let lease = fs::File::create_new(temp.path().join(".owner"))?;
    lease.lock()?;
    Ok((temp, lease))
}
