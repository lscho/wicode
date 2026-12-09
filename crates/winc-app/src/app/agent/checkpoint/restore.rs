use super::*;

fn conflict(path: &Path) -> io::Error {
    other(format!(
        "{} · {}",
        path.display(),
        t!("agent-undo-conflict")
    ))
}

// Open each component relative to the preceding directory handle. The final
// file may itself be a link, but a replacement parent must never redirect undo.
pub(in crate::app::agent) fn parent_dir(
    root: &Dir,
    path: &Path,
    create: bool,
) -> io::Result<Option<Dir>> {
    if !safe_relative(path) {
        return Err(other("Invalid checkpoint path"));
    }
    let mut dir = root.try_clone()?;
    for part in path.parent().into_iter().flat_map(Path::components) {
        let name = part.as_os_str();
        if create {
            match dir.create_dir(name) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        #[cfg(unix)]
        let opened = {
            use cap_std::fs::OpenOptionsExt;
            let mut opts = cap_std::fs::OpenOptions::new();
            opts.read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
            dir.open_with(name, &opts)
                .map(|f| Dir::from_std_file(f.into_std()))
        };
        #[cfg(not(unix))]
        let opened = {
            let mut opts = cap_std::fs::OpenOptions::new();
            opts.read(true);
            #[cfg(windows)]
            {
                use cap_std::fs::OpenOptionsExt;
                use windows_sys::Win32::Storage::FileSystem::{
                    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
                };
                opts.custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
            }
            dir.open_with(name, &opts).and_then(|file| {
                let meta = file.metadata()?;
                if !meta.is_dir() || meta.is_symlink() {
                    return Err(conflict(path));
                }
                Ok(Dir::from_std_file(file.into_std()))
            })
        };
        match opened {
            Ok(child) => dir = child,
            Err(e) if e.kind() == io::ErrorKind::NotFound && !create => return Ok(None),
            Err(e) => return Err(e),
        }
    }
    Ok(Some(dir))
}

impl DiskChange {
    // Returns true when this file already has the requested contents. Verify
    // objects in preflight so corrupt or missing history cannot cause a partial undo.
    pub(in crate::app::agent) fn check(&self, root: &Dir, store: &Store) -> io::Result<bool> {
        if let Some(before) = &self.before {
            store.verified(before, io::sink())?;
        }
        let parent = parent_dir(root, &self.path, false)?;
        let name = Path::new(self.path.file_name().ok_or_else(|| conflict(&self.path))?);
        self.check_at(parent.as_ref(), name)
    }

    fn check_at(&self, parent: Option<&Dir>, name: &Path) -> io::Result<bool> {
        let current = match parent {
            Some(dir) => capture::version(dir, name, None, &Cancel::default())?,
            None => None,
        };
        if current == self.before {
            return Ok(true);
        }
        if current != self.after {
            return Err(conflict(&self.path));
        }
        if current.is_some_and(|v| v.kind == Kind::File)
            && let Some(dir) = parent
            && dir.symlink_metadata(name)?.permissions().readonly()
        {
            return Err(other(format!(
                "{} · {}",
                self.path.display(),
                t!("agent-checkpoint-readonly")
            )));
        }
        Ok(false)
    }

    pub(in crate::app::agent) fn restore(&self, root: &Dir, store: &Store) -> io::Result<()> {
        let _guard = files::COMMIT.lock().unwrap_or_else(PoisonError::into_inner);
        if self.check(root, store)? {
            return Ok(());
        }
        let parent = parent_dir(root, &self.path, self.before.is_some())?
            .ok_or_else(|| conflict(&self.path))?;
        let name = Path::new(self.path.file_name().ok_or_else(|| conflict(&self.path))?);
        let Some(before) = &self.before else {
            if self.check_at(Some(&parent), name)? {
                return Ok(());
            }
            return remove(&parent, name, self.after.as_ref().unwrap().kind);
        };
        let temp = format!(
            ".winc-undo-{}-{}",
            std::process::id(),
            NEXT_TICKET.fetch_add(1, Ordering::Relaxed)
        );
        let temp = Path::new(&temp);
        // If a temporary name is already occupied, never clean up someone else's file.
        match before.kind {
            Kind::File => {
                let mut options = cap_std::fs::OpenOptions::new();
                options.create_new(true).write(true);
                #[cfg(unix)]
                {
                    use cap_std::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut file = parent.open_with(temp, &options)?;
                let prepare = (|| -> io::Result<()> {
                    store.verified(before, &mut file)?;
                    #[cfg(unix)]
                    {
                        use cap_std::fs::PermissionsExt;
                        file.set_permissions(cap_std::fs::Permissions::from_mode(before.mode))?;
                    }
                    #[cfg(not(unix))]
                    {
                        let mut perm = file.metadata()?.permissions();
                        perm.set_readonly(before.mode != 0);
                        file.set_permissions(perm)?;
                    }
                    file.sync_all()
                })();
                drop(file);
                if let Err(e) = prepare {
                    let _ = parent.remove_file(temp);
                    return Err(e);
                }
            }
            Kind::Link | Kind::DirectoryLink => {
                let mut bytes = Vec::new();
                store.verified(before, &mut bytes)?;
                let target = bytes_path(&bytes).ok_or_else(|| other("Invalid link target"))?;
                // Creating a symlink at a vacant name is already a no-clobber operation.
                if self.after.is_none() {
                    if self.check_at(Some(&parent), name)? {
                        return Ok(());
                    }
                    return link(&parent, &target, name, before.kind);
                }
                link(&parent, &target, temp, before.kind)?;
            }
        }
        let result = (|| {
            if self.check_at(Some(&parent), name)? {
                return Ok(());
            }
            if self.after.is_none() {
                parent.hard_link(temp, &parent, name)
            } else {
                parent.rename(temp, &parent, name)
            }
        })();
        let _ = remove(&parent, temp, before.kind);
        result
    }
}

fn remove(dir: &Dir, name: &Path, kind: Kind) -> io::Result<()> {
    if kind == Kind::DirectoryLink {
        dir.remove_dir(name)
    } else {
        dir.remove_file(name)
    }
}

fn link(dir: &Dir, target: &Path, name: &Path, kind: Kind) -> io::Result<()> {
    #[cfg(unix)]
    {
        let _ = kind;
        dir.symlink_contents(target, name)
    }
    #[cfg(windows)]
    {
        if kind == Kind::DirectoryLink {
            dir.symlink_dir(target, name)
        } else {
            dir.symlink_file(target, name)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (dir, target, name, kind);
        Err(other("Symbolic links are unavailable"))
    }
}
