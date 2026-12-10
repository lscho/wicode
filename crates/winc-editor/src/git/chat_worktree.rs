//! Checkouts used by a chat. A worktree-local Git ref keeps its handoff
//! baseline reachable, including uncommitted files copied into a new checkout.
#![allow(
    clippy::disallowed_methods,
    reason = "These checkouts and their private Git indexes are local files."
)]
use super::*;
use std::collections::BTreeSet;
use std::fs;

const BASE: &str = "refs/worktree/winc-agent-base";
const OWNER: &str = "winc-agent-id";
const BINARY_DIFF: &[&str] = &[
    "--binary",
    "--full-index",
    "--src-prefix=a/",
    "--dst-prefix=b/",
];

/// The destination of a transfer between a project's two checkouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatCheckout {
    /// The original editor project.
    Local,
    /// The worktree owned by this chat.
    Worktree,
}

impl ChatCheckout {
    fn endpoints<'a>(self, local: &'a Path, tree: &'a ChatWorktree) -> (&'a Path, &'a Path) {
        match self {
            Self::Local => (&tree.checkout, local),
            Self::Worktree => (local, &tree.checkout),
        }
    }
}

/// The linked checkout registered to a Winc chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatWorktree {
    /// Repository root of the linked checkout.
    pub checkout: PathBuf,
    /// Agent working directory, including the project subdirectory.
    pub cwd: PathBuf,
    /// Identifies this registration even when a deleted checkout path is reused.
    pub id: String,
}

/// Difference between a chat's last handoff and its saved working files.
#[derive(Debug)]
pub struct ChatPatch {
    destination: ChatCheckout,
    /// Worktree-local baseline used for the preview.
    pub base: String,
    /// Git tree containing the exact saved content reviewed.
    pub tip: String,
    /// Paths relative to the repository root.
    pub paths: Vec<PathBuf>,
    /// The original Git bytes are used for binary files and non-UTF-8 content.
    pub patch: Vec<u8>,
}

fn io_error(e: std::io::Error) -> String {
    e.to_string()
}

fn native_path(path: &Path) -> OsString {
    crate::wsl::locate_here(path).map_or_else(|| path.into(), |p| p.path.into())
}

fn root_of(project: &Path) -> Result<PathBuf, String> {
    if winc_backend::is_remote(project) {
        return Err(winc_i18n::t!("agent-local-only").to_owned());
    }
    find_root(project).ok_or_else(|| winc_i18n::t!("agent-worktree-needs-git").to_owned())
}

impl ChatWorktree {
    /// The sibling path used to archive this checkout.
    pub fn archive_path(&self) -> Option<PathBuf> {
        let name = self.checkout.file_name()?;
        let mut hidden = OsString::from(".");
        hidden.push(name);
        hidden.push(".archived");
        Some(self.checkout.with_file_name(hidden))
    }

    fn archived(&self, project: &Path) -> Result<Self, String> {
        let path = self.archive_path().ok_or("Missing worktree name")?;
        Self::at(project, path, self.id.clone())
    }

    /// Whether the original registration can be restored from its archive location.
    pub fn is_archived(&self, project: &Path) -> bool {
        self.archived(project)
            .is_ok_and(|archive| archive.validate(project).is_ok())
    }

    /// Reserve an isolated checkout for a single running chat or handoff.
    ///
    /// # Errors
    /// The registered worktree must be available and free of another Winc worker.
    pub fn reserve(&self, project: &Path) -> Result<fs::File, String> {
        self.validate(project)?;
        let dir = git_dir(&self.checkout).ok_or("Missing worktree registration")?;
        let file = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("winc-agent-run.lock"))
            .map_err(io_error)?;
        file.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => winc_i18n::t!("agent-worktree-busy").to_owned(),
            fs::TryLockError::Error(e) => e.to_string(),
        })?;
        Ok(file)
    }

    /// Choose the corresponding project directory inside a new checkout.
    ///
    /// # Errors
    /// The project must belong to a local Git repository.
    pub fn at(project: &Path, checkout: PathBuf, id: String) -> Result<Self, String> {
        let root = root_of(project)?;
        let prefix = project.strip_prefix(root).map_err(|e| e.to_string())?;
        Ok(Self {
            cwd: if prefix.as_os_str().is_empty() {
                checkout.clone()
            } else {
                checkout.join(prefix)
            },
            checkout,
            id,
        })
    }

    /// Check both sides of the linked-worktree registration before resuming a chat.
    ///
    /// # Errors
    /// The saved identity, paths and Git registration must still match.
    pub fn validate(&self, project: &Path) -> Result<(), String> {
        let invalid = || winc_i18n::t!("agent-worktree-missing").to_owned();
        let local = root_of(project)?;
        let expected = Self::at(project, self.checkout.clone(), self.id.clone())?;
        if self.cwd != expected.cwd
            || !self.checkout.is_absolute()
            || winc_backend::is_remote(&self.checkout)
            || !self.cwd.is_dir()
            || !self.checkout.join(".git").is_file()
        {
            return Err(invalid());
        }
        let admin = git_dir(&self.checkout).ok_or_else(invalid)?;
        let common = git_common_dir(&local)
            .ok_or_else(invalid)?
            .canonicalize()
            .map_err(io_error)?;
        let registered = fs::read_to_string(admin.join("gitdir")).map_err(|_| invalid())?;
        let back = crate::host::resolve(&admin, registered.trim_end());
        if admin.canonicalize().map_err(io_error)?.parent()
            != Some(common.join("worktrees").as_path())
            || back.canonicalize().map_err(io_error)?
                != self
                    .checkout
                    .join(".git")
                    .canonicalize()
                    .map_err(io_error)?
            || fs::read_to_string(admin.join(OWNER)).ok().as_ref() != Some(&self.id)
            || !self
                .cwd
                .canonicalize()
                .map_err(io_error)?
                .starts_with(self.checkout.canonicalize().map_err(io_error)?)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Git {
    fn chat_oid(&self, root: &Path, rev: &str, cancel: &Cancel) -> Result<String, String> {
        let mut cmd = self.command(root);
        cmd.args(["rev-parse", "--verify", "--end-of-options", rev]);
        let out = self.run(&mut cmd, STATUS_TIMEOUT, cancel)?;
        let oid = std::str::from_utf8(out.trim_ascii()).map_err(|e| e.to_string())?;
        if !matches!(oid.len(), 40 | 64) || !is_commit_hash(oid) {
            return Err("Invalid Git object ID".into());
        }
        Ok(oid.to_owned())
    }

    /// Use an index next to the real one so that WSL Git can read it too. In
    /// particular staged additions that now match ignore rules stay tracked.
    fn chat_snapshot(
        &self,
        root: &Path,
        working_files: Option<&Path>,
        cancel: &Cancel,
    ) -> Result<String, String> {
        let admin = git_dir(root).ok_or("Missing Git directory")?;
        let temp = tempfile::tempdir_in(&admin).map_err(io_error)?;
        let index = temp.path().join("index");
        match fs::copy(admin.join("index"), &index) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
        if let Some(scope) = working_files {
            let mut cmd = self.command(root);
            cmd.env("GIT_INDEX_FILE", native_path(&index))
                .args(["--literal-pathspecs", "add", "-A", "--"])
                .arg(scope);
            self.run(&mut cmd, OPERATION_TIMEOUT, cancel)?;
        }
        let mut cmd = self.command(root);
        cmd.env("GIT_INDEX_FILE", native_path(&index))
            .arg("write-tree");
        let oid = self.run(&mut cmd, OPERATION_TIMEOUT, cancel)?;
        Ok(String::from_utf8_lossy(oid.trim_ascii()).into_owned())
    }

    fn chat_diff(
        &self,
        root: &Path,
        objects: [&str; 2],
        paths: &[OsString],
        format: &[&str],
        cancel: &Cancel,
    ) -> Result<Vec<u8>, String> {
        let mut cmd = self.command(root);
        cmd.args([
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--no-relative",
        ])
        .args(format)
        .args(objects)
        .arg("--")
        .args(paths);
        self.run(&mut cmd, OPERATION_TIMEOUT, cancel)
    }

    fn chat_patch(
        &self,
        root: &Path,
        scope: &Path,
        base: String,
        tip: String,
        destination: ChatCheckout,
        cancel: &Cancel,
    ) -> Result<ChatPatch, String> {
        let mut path = OsString::from(":(literal)");
        path.push(slashed(scope));
        let diff = |format: &[&str]| {
            self.chat_diff(
                root,
                [&base, &tip],
                std::slice::from_ref(&path),
                format,
                cancel,
            )
        };
        let raw = diff(&["--raw", "-z"])?;
        let mut records = raw.split(|b| *b == 0);
        let mut paths = Vec::new();
        while let Some(header) = records.next().filter(|h| !h.is_empty()) {
            let path = records
                .next()
                .filter(|p| !p.is_empty())
                .ok_or("Invalid Git diff")?;
            if header.starts_with(b":160000 ") || header.get(8..15) == Some(b"160000 ") {
                return Err(winc_i18n::t!("agent-worktree-submodule").to_owned());
            }
            paths.push(parse::bytes_to_path(path));
        }
        let patch = if paths.is_empty() {
            Vec::new()
        } else {
            diff(BINARY_DIFF)?
        };
        Ok(ChatPatch {
            destination,
            base,
            tip,
            paths,
            patch,
        })
    }

    fn chat_trust(&self, local: &Path, other: &Path) -> Result<(), String> {
        let local_risks = self.inspect(local)?;
        self.require_trust(local)?;
        if other != local {
            let risks = self.inspect(other)?;
            if risks.fingerprint == local_risks.fingerprint {
                self.trust(other, risks.fingerprint);
            }
            self.require_trust(other)?;
        }
        Ok(())
    }

    /// Start a named branch or detached checkout at a revision or with the saved
    /// working files. Forking an isolated chat retains outstanding handoff changes.
    ///
    /// # Errors
    /// Returns Git, trust, cancellation or filesystem errors during creation.
    pub fn create_chat_worktree(
        &self,
        project: &Path,
        tree: &ChatWorktree,
        source: Option<&ChatWorktree>,
        revision: Option<&str>,
        branch: Option<&str>,
        cancel: &Cancel,
    ) -> Result<(), String> {
        if branch.is_some_and(|name| name.is_empty() || name.starts_with('-')) {
            return Err(winc_i18n::t!("agent-worktree-name-needed").to_owned());
        }
        let local = root_of(project)?;
        let from = source.map_or(local.as_path(), |s| s.checkout.as_path());
        let _source_reservation = source.map(|s| s.reserve(project)).transpose()?;
        self.chat_trust(&local, from)?;
        let scope = chat_scope(&local, project)?;
        let commit = self.chat_oid(
            from,
            &format!("{}^{{commit}}", revision.unwrap_or("HEAD")),
            cancel,
        )?;
        let clean = self.chat_oid(from, &format!("{commit}^{{tree}}"), cancel)?;
        let (baseline, staged) = if revision.is_none() {
            (
                self.chat_snapshot(from, Some(scope), cancel)?,
                self.chat_snapshot(from, None, cancel)?,
            )
        } else {
            (clean.clone(), clean.clone())
        };
        let initial = self.chat_patch(
            from,
            scope,
            clean.clone(),
            baseline.clone(),
            ChatCheckout::Worktree,
            cancel,
        )?;
        let staged = self.chat_patch(from, scope, clean, staged, ChatCheckout::Worktree, cancel)?;
        let pinned = if source.is_some() {
            self.chat_oid(from, BASE, cancel)?
        } else {
            baseline
        };
        let target = native_path(&tree.checkout);
        require_vacant(&tree.checkout)?;
        let mut args = vec!["worktree", "add"];
        if let Some(branch) = branch {
            args.extend(["-b", branch]);
        } else {
            args.push("--detach");
        }
        args.push("--end-of-options");
        let mut args: Vec<&OsStr> = args.into_iter().map(OsStr::new).collect();
        args.extend([target.as_os_str(), OsStr::new(&commit)]);
        self.operate(from, &args)?;
        let setup = || -> Result<(), String> {
            self.chat_trust(&local, &tree.checkout)?;
            if !initial.patch.is_empty() {
                self.operate_fed(
                    &tree.checkout,
                    &["apply", "--whitespace=nowarn", "-"],
                    initial.patch,
                )?;
            }
            if !staged.patch.is_empty() {
                self.operate_fed(
                    &tree.checkout,
                    &["apply", "--cached", "--whitespace=nowarn", "-"],
                    staged.patch,
                )?;
            }
            if !tree.cwd.is_dir() {
                return Err(winc_i18n::t!("agent-worktree-folder-missing").to_owned());
            }
            self.operate(&tree.checkout, &["update-ref", "--no-deref", BASE, &pinned])?;
            let dir = git_dir(&tree.checkout).ok_or("Missing worktree registration")?;
            fs::write(dir.join(OWNER), &tree.id).map_err(io_error)?;
            tree.validate(project)
        };
        if let Err(e) = setup() {
            // Only remove a clean checkout. Preserve any files left by hooks or the user.
            if let Err(cleanup) = self.operate(
                from,
                &[
                    OsStr::new("worktree"),
                    OsStr::new("remove"),
                    OsStr::new("--end-of-options"),
                    &target,
                ],
            ) {
                return Err(format!("{e}\n{}: {cleanup}", tree.checkout.display()));
            }
            return Err(e);
        }
        Ok(())
    }

    /// Move the registered checkout to its archive path or back. Git retains
    /// the branch, index, worktree refs and every file. Repeating a completed
    /// move verifies the saved owner before reporting success.
    ///
    /// # Errors
    /// Fails if the checkout is in use, Git refuses the move, or the destination exists.
    pub fn relocate_chat_worktree(
        &self,
        project: &Path,
        tree: &ChatWorktree,
        archive: bool,
        cancel: &Cancel,
    ) -> Result<PathBuf, String> {
        let archived = tree.archived(project)?;
        let (from, to) = if archive {
            (tree, &archived)
        } else {
            (&archived, tree)
        };
        if to.validate(project).is_ok() && require_vacant(&from.checkout).is_ok() {
            return Ok(to.checkout.clone());
        }
        let _reservation = from.reserve(project)?;
        let local = root_of(project)?;
        self.chat_trust(&local, &from.checkout)?;
        require_vacant(&to.checkout)?;
        if cancel.is_cancelled() {
            return Err(winc_i18n::t!("agent-turn-interrupted").to_owned());
        }
        self.operate(
            &local,
            &[
                OsStr::new("worktree"),
                OsStr::new("move"),
                OsStr::new("--end-of-options"),
                &native_path(&from.checkout),
                &native_path(&to.checkout),
            ],
        )?;
        to.validate(project)?;
        Ok(to.checkout.clone())
    }

    /// Capture a reviewable patch scoped to the project folder.
    ///
    /// # Errors
    /// Returns an error if the checkout, Git configuration or snapshot is unavailable.
    pub fn chat_worktree_patch(
        &self,
        project: &Path,
        tree: &ChatWorktree,
        cancel: &Cancel,
    ) -> Result<ChatPatch, String> {
        self.chat_handoff_patch(project, tree, ChatCheckout::Local, cancel)
    }

    /// Capture the source checkout's saved changes since the last transfer.
    ///
    /// # Errors
    /// The worktree registration and Git configuration must still be valid.
    pub fn chat_handoff_patch(
        &self,
        project: &Path,
        tree: &ChatWorktree,
        destination: ChatCheckout,
        cancel: &Cancel,
    ) -> Result<ChatPatch, String> {
        let _reservation = tree.reserve(project)?;
        let local = root_of(project)?;
        self.chat_trust(&local, &tree.checkout)?;
        let scope = chat_scope(&local, project)?;
        let (from, _) = destination.endpoints(&local, tree);
        let base = self.chat_oid(&tree.checkout, BASE, cancel)?;
        let tip = self.chat_snapshot(from, Some(scope), cancel)?;
        self.chat_patch(from, scope, base, tip, destination, cancel)
    }

    /// Apply an exact reviewed patch to working files only. Git verifies every
    /// affected preimage against a private index before touching any file.
    ///
    /// # Errors
    /// Reports conflicting edits, an outdated baseline or a Git or filesystem error.
    pub fn apply_chat_patch(
        &self,
        project: &Path,
        tree: &ChatWorktree,
        update: ChatPatch,
        cancel: &Cancel,
    ) -> Result<(), String> {
        let _reservation = tree.reserve(project)?;
        let local = root_of(project)?;
        self.chat_trust(&local, &tree.checkout)?;
        let (from, to) = update.destination.endpoints(&local, tree);
        let admin = git_dir(&local).ok_or("Missing Git directory")?;
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(admin.join("winc-agent-handoff.lock"))
            .map_err(io_error)?;
        lock.lock().map_err(io_error)?;
        if self.chat_oid(&tree.checkout, BASE, cancel)? != update.base
            || self.chat_snapshot(from, Some(chat_scope(&local, project)?), cancel)? != update.tip
        {
            return Err(winc_i18n::t!("agent-worktree-review-again").to_owned());
        }
        if update.patch.is_empty() {
            return Ok(());
        }
        let temp = tempfile::tempdir_in(&admin).map_err(io_error)?;
        let index = native_path(&temp.path().join("index"));
        let batches = path_batches(
            to,
            &update.paths.iter().map(|p| to.join(p)).collect::<Vec<_>>(),
        );
        let mismatches = |oid: &str| -> Result<BTreeSet<PathBuf>, String> {
            let mut differences = BTreeSet::new();
            let mut cmd = self.command(to);
            cmd.env("GIT_INDEX_FILE", &index).args(["read-tree", oid]);
            self.run(&mut cmd, OPERATION_TIMEOUT, cancel)?;
            let mut cmd = self.command(to);
            cmd.env("GIT_INDEX_FILE", &index)
                .args(["update-index", "-q", "--refresh"]);
            self.run(&mut cmd, OPERATION_TIMEOUT, cancel)?;
            for batch in &batches {
                // Even `git apply --index --check` can check out a missing file from
                // its index. These plumbing commands only observe working files.
                for args in [
                    &["diff-files", "--no-ext-diff", "--name-only", "-z", "--"][..],
                    &["ls-files", "--others", "-z", "--"],
                ] {
                    let mut cmd = self.command(to);
                    cmd.env("GIT_INDEX_FILE", &index).args(args).args(batch);
                    let out = self.run(&mut cmd, OPERATION_TIMEOUT, cancel)?;
                    differences.extend(
                        out.split(|b| *b == 0)
                            .filter(|p| !p.is_empty())
                            .map(parse::bytes_to_path),
                    );
                }
            }
            Ok(differences)
        };
        for batch in &batches {
            for root in [from, to] {
                let mut cmd = self.command(root);
                cmd.args(["ls-files", "--unmerged", "-z", "--"]).args(batch);
                if !self.run(&mut cmd, OPERATION_TIMEOUT, cancel)?.is_empty() {
                    return Err(winc_i18n::t!("agent-worktree-unmerged").to_owned());
                }
            }
        }
        let changed = mismatches(&update.base)?;
        let patch = if changed.is_empty() {
            update.patch
        } else {
            // Accept already-applied paths individually. Validate all remaining
            // preimages before asking Git to write any of them in one operation.
            let different = mismatches(&update.tip)?;
            let mut pending = Vec::new();
            for path in &update.paths {
                if touches_path(&different, path) {
                    if touches_path(&changed, path) {
                        return Err(winc_i18n::t!(
                            "agent-worktree-conflict",
                            error = path.display().to_string()
                        ));
                    }
                    pending.push(to.join(path));
                }
            }
            let mut patch = Vec::new();
            if !pending.is_empty() {
                for batch in path_batches(to, &pending) {
                    patch.extend(self.chat_diff(
                        from,
                        [&update.base, &update.tip],
                        &batch,
                        BINARY_DIFF,
                        cancel,
                    )?);
                }
            }
            patch
        };
        if !patch.is_empty() {
            // Once Git starts writing, allow it to finish and advance BASE. A
            // cancelled UI can safely retry this exact transfer afterwards.
            if cancel.is_cancelled() {
                return Err(winc_i18n::t!("agent-turn-interrupted").to_owned());
            }
            self.operate_fed(to, &["apply", "--whitespace=nowarn", "-"], patch)?;
        }
        self.operate(
            &tree.checkout,
            &["update-ref", "--no-deref", BASE, &update.tip, &update.base],
        )?;
        Ok(())
    }
}

fn require_vacant(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
        Ok(_) => Err(winc_i18n::t!(
            "agent-worktree-path-exists",
            path = path.display().to_string()
        )),
    }
}

fn touches_path(paths: &BTreeSet<PathBuf>, path: &Path) -> bool {
    use std::ops::Bound::{Included, Unbounded};
    path.ancestors().any(|p| paths.contains(p))
        || paths
            .range::<Path, _>((Included(path), Unbounded))
            .next()
            .is_some_and(|p| p.starts_with(path))
}

fn chat_scope<'a>(root: &Path, project: &'a Path) -> Result<&'a Path, String> {
    let prefix = project.strip_prefix(root).map_err(|e| e.to_string())?;
    Ok(if prefix.as_os_str().is_empty() {
        Path::new(".")
    } else {
        prefix
    })
}
