//! Pack small before-images into independently readable batches. Large objects
//! still stream directly to a private file. Only changed objects become durable.
use super::*;
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use std::collections::HashMap;
use std::ops::Range;

const SMALL: usize = 64 * 1024;
const BATCH: usize = 512 * 1024;

pub(super) struct Pack {
    directory: tempfile::TempDir,
    slots: HashMap<String, (usize, Range<usize>)>,
    batch: usize,
    bytes: Vec<u8>,
    scratch: Vec<u8>,
}

impl Pack {
    pub(super) fn new(directory: tempfile::TempDir) -> Self {
        Self {
            directory,
            slots: HashMap::new(),
            batch: 0,
            bytes: Vec::new(),
            scratch: Vec::new(),
        }
    }

    pub(super) fn capture(
        &mut self,
        mut input: impl Read,
        cancel: &Cancel,
    ) -> io::Result<(String, u64)> {
        if cancel.is_cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
        }
        self.scratch.clear();
        input
            .by_ref()
            .take(SMALL as u64 + 1)
            .read_to_end(&mut self.scratch)?;
        if self.scratch.len() > SMALL {
            let mut file = tempfile::NamedTempFile::new_in(self.directory.path())?;
            let (hash, len) = copy_hashed(self.scratch.as_slice().chain(input), &mut file, cancel)?;
            if let Err(e) = file.persist_noclobber(self.directory.path().join(&hash))
                && e.error.kind() != io::ErrorKind::AlreadyExists
            {
                return Err(e.error);
            }
            return Ok((hash, len));
        }
        let len = self.scratch.len();
        let hash = format!("{:x}", Sha256::digest(&self.scratch));
        if !self.slots.contains_key(&hash) {
            if self.bytes.len() + len > BATCH {
                self.flush()?;
            }
            let start = self.bytes.len();
            self.bytes.extend_from_slice(&self.scratch);
            self.slots
                .insert(hash.clone(), (self.batch, start..start + len));
        }
        Ok((hash, len as u64))
    }

    fn path(&self, batch: usize) -> PathBuf {
        self.directory.path().join(format!("batch-{batch}"))
    }

    pub(super) fn flush(&mut self) -> io::Result<()> {
        if !self.bytes.is_empty() {
            let mut file = DeflateEncoder::new(
                fs::File::create_new(self.path(self.batch))?,
                Compression::fast(),
            );
            file.write_all(&self.bytes)?;
            file.finish()?;
            self.bytes.clear();
            self.batch += 1;
        }
        Ok(())
    }

    pub(super) fn retain(&mut self, store: &Store, changes: &[DiskChange]) -> io::Result<()> {
        self.flush()?;
        // Read each touched batch only once, including for large renames.
        let mut versions = BTreeMap::new();
        for v in changes.iter().flat_map(|c| c.before.iter().chain(&c.after)) {
            let batch = self.slots.get(&v.hash).map(|slot| slot.0);
            versions.insert((batch, &v.hash), v);
        }
        let mut loaded = None;
        for ((batch, hash), version) in versions {
            if version.len == 0 {
                store.retain(io::empty(), version)?;
            } else if let Some(batch) = batch {
                if loaded != Some(batch) {
                    self.bytes.clear();
                    DeflateDecoder::new(fs::File::open(self.path(batch))?)
                        .take(BATCH as u64 + 1)
                        .read_to_end(&mut self.bytes)?;
                    loaded = Some(batch);
                }
                let bytes = self
                    .bytes
                    .get(self.slots[hash].1.clone())
                    .ok_or_else(|| other("Incomplete checkpoint batch"))?;
                store.retain(bytes, version)?;
            } else {
                store.retain(fs::File::open(self.directory.path().join(hash))?, version)?;
            }
        }
        Ok(())
    }
}
