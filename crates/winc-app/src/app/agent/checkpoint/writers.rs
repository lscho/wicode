//! Attribute Winc's own saves even when the originating window changes or a
//! background save overlaps the start of an external process.
use super::*;

struct Activity {
    writing: BTreeMap<u64, PathBuf>,
    watching: BTreeMap<u64, BTreeSet<PathBuf>>,
}
static ACTIVE: Mutex<Activity> = Mutex::new(Activity {
    writing: BTreeMap::new(),
    watching: BTreeMap::new(),
});

pub(crate) struct WorkspaceWrite(u64);

impl WorkspaceWrite {
    pub(crate) fn begin(path: &Path) -> Option<Self> {
        if winc_backend::is_remote(path) {
            return None;
        }
        let path = path
            .parent()
            .and_then(|p| p.canonicalize().ok())
            .zip(path.file_name())
            .map_or_else(|| path.to_owned(), |(p, n)| p.join(n));
        let id = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        for paths in active.watching.values_mut() {
            paths.insert(path.clone());
        }
        active.writing.insert(id, path);
        Some(Self(id))
    }
}

impl Drop for WorkspaceWrite {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .writing
            .remove(&self.0);
    }
}

pub(super) struct Observation(u64);

impl Observation {
    pub(super) fn begin() -> Self {
        let id = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        let paths = active.writing.values().cloned().collect();
        active.watching.insert(id, paths);
        Self(id)
    }

    pub(super) fn filter(&self, root: &Path, changes: &mut Vec<DiskChange>) -> Vec<String> {
        let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        let written = active.watching.remove(&self.0).unwrap_or_default();
        let mut preserved = Vec::new();
        changes.retain(|c| {
            if written.contains(&root.join(&c.path)) {
                preserved.push(c.path.display().to_string());
                false
            } else {
                true
            }
        });
        preserved
    }
}

impl Drop for Observation {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .watching
            .remove(&self.0);
    }
}
