//! Session-owned working directories and explicit, user-initiated Git handoff.
use super::*;
use winc_editor::git::{self, ChatPatch, ChatWorktree, Git};

#[cfg(test)]
mod tests;

#[derive(Debug)]
pub(super) enum Outcome {
    Located(ChatWorktree, Option<String>),
    Patch(PathBuf, ChatWorktree, ChatPatch, Transfer),
    Applied(ChatWorktree, Transfer, Vec<PathBuf>),
    Relocated(PathBuf, bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Transfer {
    Preview,
    Apply,
    Handoff(ChatCheckout),
    ChildPreview,
    ChildApply,
}

impl Transfer {
    fn destination(self) -> ChatCheckout {
        match self {
            Self::Handoff(to) => to,
            Self::Apply | Self::Preview | Self::ChildPreview | Self::ChildApply => {
                ChatCheckout::Local
            }
        }
    }

    fn previews(self) -> bool {
        matches!(self, Self::Preview | Self::ChildPreview)
    }

    fn child(self) -> bool {
        matches!(self, Self::ChildPreview | Self::ChildApply)
    }
}

#[derive(Debug, Clone)]
pub(super) struct ChildPreview {
    id: String,
    base: String,
    tip: String,
}

impl ChildPreview {
    fn matches(&self, tree: &ChatWorktree, diff: &ChatPatch) -> bool {
        self.id == tree.id && self.base == diff.base && self.tip == diff.tip
    }
}

/// Keep the originating editor's protections across the asynchronous patch read.
#[derive(Debug, Default)]
pub(super) struct HandoffGuard {
    locked: bool,
    paths: BTreeSet<PathBuf>,
    unsaved: BTreeSet<PathBuf>,
}

impl HandoffGuard {
    fn observe(&mut self, editor: &winc_editor::Editor) {
        self.locked |= editor.all_locked();
        for doc in &editor.documents {
            let Some(path) = &doc.path else { continue };
            if doc.is_dirty() || doc.in_provisional() {
                self.unsaved.insert(path.clone());
            } else if doc.readonly_reason().is_some() {
                self.paths.insert(path.clone());
            }
        }
    }
}

impl AgentChat {
    pub(super) fn active_worktree(&self) -> Option<&ChatWorktree> {
        self.worktree
            .as_ref()
            .filter(|_| self.checkout == ChatCheckout::Worktree)
    }
}

impl App {
    pub(crate) fn agent_root(&self) -> Option<&Path> {
        self.agent
            .chat
            .active_worktree()
            .map(|t| t.cwd.as_path())
            .or_else(|| self.editor.root())
    }

    fn agent_local_project(&self) -> Result<&Path, String> {
        let root = self
            .editor
            .root()
            .ok_or_else(|| t!("agent-workspace-needed").to_owned())?;
        if winc_backend::is_remote(root) {
            return Err(t!("agent-local-only").to_owned());
        }
        Ok(root)
    }

    pub(super) fn check_agent_worktree(&self) -> Result<(), String> {
        if let Some(tree) = self.agent.chat.active_worktree() {
            self.require_agent_worktree(tree)?;
        }
        Ok(())
    }

    fn require_agent_worktree(&self, tree: &ChatWorktree) -> Result<(), String> {
        let project = self.agent_local_project()?;
        tree.validate(project).map_err(|error| {
            if tree.is_archived(project) {
                t!("agent-worktree-restore-needed").to_owned()
            } else {
                error
            }
        })
    }

    fn check_saved_agent_files(&self, folder: &Path) -> Result<(), String> {
        if let Some(path) = self
            .editor
            .documents
            .iter()
            .filter(|d| d.is_dirty() || d.in_provisional())
            .filter_map(|d| d.path.as_ref())
            .find(|p| p.starts_with(folder))
            .cloned()
            .or_else(|| self.link.shared.unsaved_elsewhere(folder, self.link.key))
        {
            return Err(t!("agent-worktree-save", path = path.display().to_string()));
        }
        Ok(())
    }

    pub(super) fn create_agent_worktree(
        &mut self,
        revision: Option<&str>,
        fork: bool,
        branch: Option<&str>,
    ) -> Result<(), String> {
        let source = if fork {
            self.agent.chat.active_worktree().cloned()
        } else {
            None
        };
        let next = if fork {
            self.agent.chat.fork()
        } else {
            self.agent.chat.sibling()
        };
        self.create_chat_checkout(revision, source, next, branch)
    }

    pub(super) fn create_chat_checkout(
        &mut self,
        revision: Option<&str>,
        source: Option<ChatWorktree>,
        mut next: AgentChat,
        branch: Option<&str>,
    ) -> Result<(), String> {
        let project = self.agent_local_project()?.to_owned();
        if let Some(s) = &source {
            // Fail before switching chats if the source checkout is busy.
            drop(s.reserve(&project)?);
        }
        if revision.is_none() {
            self.check_saved_agent_files(source.as_ref().map_or(&project, |s| &s.cwd))?;
        }
        let tree = self.chat_checkout_path(&project, next.session_id())?;
        let shown = tree.cwd.display().to_string();
        next.worktree = Some(tree.clone());
        next.checkout = ChatCheckout::Worktree;
        if let Some(branch) = branch {
            next.set_session_name(branch);
        }
        self.switch_agent_chat(next);
        let revision = revision.map(str::to_owned);
        let branch = branch.map(str::to_owned);
        let globs = self.config.git_worktree_copy.clone();
        self.start_agent_git("worktree_create", &shown, move |git, cancel| {
            git.create_chat_worktree(
                &project,
                &tree,
                source.as_ref(),
                revision.as_deref(),
                branch.as_deref(),
                cancel,
            )?;
            let copied =
                copy_worktree_files(&git, &project, &tree, source.as_ref(), &globs, cancel);
            let note = match copied {
                Ok(0) => None,
                Ok(count) => Some(t!("git-worktree-copied-ignored", count = count)),
                Err(error) => Some(error),
            };
            Ok(Outcome::Located(tree, note))
        });
        Ok(())
    }

    fn chat_checkout_path(&self, project: &Path, id: &str) -> Result<ChatWorktree, String> {
        let dir = self
            .agent_checkout_parent(project)?
            .join(format!("agent-{}", id.replace(['/', '\\'], "-")));
        let tree = ChatWorktree::at(project, dir, id.to_owned())?;
        if tree.cwd.to_str().is_none() || tree.checkout.to_str().is_none() {
            return Err(t!("agent-worktree-path-encoding").to_owned());
        }
        Ok(tree)
    }

    pub(super) fn agent_checkout_parent(&self, project: &Path) -> Result<PathBuf, String> {
        let local =
            git::find_root(project).ok_or_else(|| t!("agent-worktree-needs-git").to_owned())?;
        let main = self
            .git
            .main_worktree()
            .filter(|_| self.git.root.as_ref() == Some(&local))
            .map_or(local.as_path(), |w| w.path.as_path());
        // Session IDs already give each checkout a unique name. Retrying after
        // an interrupted creation must locate the very same registration.
        Ok(git::worktree_parent(
            &git::worktree_anchor(main),
            self.config.git_worktree_root.as_deref(),
            self.git.home.as_deref(),
        ))
    }

    pub(super) fn open_agent_worktree(&mut self) -> Result<(), String> {
        let tree = self
            .agent
            .chat
            .worktree
            .as_ref()
            .ok_or_else(|| t!("agent-worktree-needed").to_owned())?;
        self.require_agent_worktree(tree)?;
        self.open_in_new_window(&tree.cwd.clone());
        Ok(())
    }

    pub(super) fn relocate_agent_worktree(&mut self, archive: bool) -> Result<(), String> {
        if self.agent.chat.running() {
            return Err(t!("agent-worktree-busy").to_owned());
        }
        let project = self.agent_local_project()?.to_owned();
        let tree = self
            .agent
            .chat
            .worktree
            .clone()
            .ok_or_else(|| t!("agent-worktree-needed").to_owned())?;
        let archived = tree.archive_path();
        let from = if archive {
            Some(tree.checkout.as_path())
        } else {
            archived.as_deref()
        };
        if from.is_some_and(|from| {
            self.editor
                .documents
                .iter()
                .any(|doc| doc.path.as_ref().is_some_and(|p| p.starts_with(from)))
                || self.link.shared.worktree_is_open(from)
        }) {
            return Err(t!("agent-worktree-close-first").to_owned());
        }
        let name = if archive {
            "worktree_archive"
        } else {
            "worktree_restore"
        };
        let shown = tree.cwd.display().to_string();
        self.start_agent_git(name, &shown, move |git, cancel| {
            let path = git.relocate_chat_worktree(&project, &tree, archive, cancel)?;
            Ok(Outcome::Relocated(path, archive))
        });
        Ok(())
    }

    pub(super) fn review_agent_worktree(&mut self, apply: bool) -> Result<(), String> {
        if self.agent.chat.running() {
            return Err(t!("agent-worktree-busy").to_owned());
        }
        let project = self.agent_local_project()?.to_owned();
        let tree = self
            .agent
            .chat
            .active_worktree()
            .cloned()
            .ok_or_else(|| t!("agent-worktree-needed").to_owned())?;
        self.require_agent_worktree(&tree)?;
        self.check_saved_agent_files(&tree.cwd)?;
        let action = if apply {
            Transfer::Apply
        } else {
            Transfer::Preview
        };
        self.start_chat_transfer(project, tree, action, false);
        Ok(())
    }

    pub(super) fn review_child_worktree(&mut self, id: &str, apply: bool) -> Result<(), String> {
        if self.agent.chat.running() {
            return Err(t!("agent-worktree-busy").to_owned());
        }
        let workspace = self
            .agent
            .chat
            .messages
            .iter()
            .rev()
            .find_map(|message| {
                let Role::Tool(tool) = &message.role else {
                    return None;
                };
                let child = tool.history.delegated.as_ref()?;
                (child.id == id && child.status != delegation::Status::Running)
                    .then(|| child.workspace.clone())
                    .flatten()
            })
            .ok_or_else(|| t!("agent-delegation-worktree-missing").to_owned())?;
        let root = self
            .agent_root()
            .ok_or_else(|| t!("agent-workspace-needed").to_owned())?;
        let origin = root.canonicalize().map_err(|error| error.to_string())?;
        if origin != workspace.origin {
            return Err(t!(
                "agent-delegation-worktree-origin",
                path = workspace.origin.display().to_string()
            ));
        }
        if apply
            && self
                .agent
                .chat
                .child_preview
                .as_ref()
                .is_none_or(|preview| preview.id != id)
        {
            return Err(t!("agent-delegation-preview-first").to_owned());
        }
        workspace.tree.validate(&origin)?;
        self.check_saved_agent_files(&workspace.tree.cwd)?;
        let action = if apply {
            Transfer::ChildApply
        } else {
            Transfer::ChildPreview
        };
        self.start_chat_transfer(origin, workspace.tree, action, false);
        Ok(())
    }

    pub(super) fn handoff_agent_chat(&mut self, destination: ChatCheckout) -> Result<(), String> {
        if self.agent.chat.running() {
            return Err(t!("agent-worktree-busy").to_owned());
        }
        let project = self.agent_local_project()?.to_owned();
        let existing = self.agent.chat.worktree.clone();
        if let Some(tree) = &existing {
            self.require_agent_worktree(tree)?;
        }
        if self.agent.chat.checkout == destination {
            let path = self.agent_root().unwrap().display().to_string();
            self.notify(
                crate::app::NoticeKind::Info,
                t!("agent-worktree-ready", path = path),
            );
            return Ok(());
        }
        self.check_saved_agent_files(self.agent_root().unwrap())?;
        let create = existing.is_none();
        let tree = match existing {
            Some(tree) => tree,
            None => self.chat_checkout_path(&project, self.agent.chat.session_id())?,
        };
        self.start_chat_transfer(project, tree, Transfer::Handoff(destination), create);
        Ok(())
    }

    fn start_chat_transfer(
        &mut self,
        project: PathBuf,
        tree: ChatWorktree,
        action: Transfer,
        create: bool,
    ) {
        let name = match action {
            Transfer::Preview | Transfer::ChildPreview => "worktree_diff",
            Transfer::Apply | Transfer::ChildApply => "worktree_apply",
            Transfer::Handoff(ChatCheckout::Local) => "handoff_local",
            Transfer::Handoff(ChatCheckout::Worktree) => "handoff_worktree",
        };
        if !action.previews() {
            let mut guard = HandoffGuard::default();
            guard.observe(&self.editor);
            self.agent.chat.handoff_guard = Some(guard);
        }
        let shown = if action == Transfer::Handoff(ChatCheckout::Local) {
            &project
        } else {
            &tree.cwd
        }
        .display()
        .to_string();
        let globs = self.config.git_worktree_copy.clone();
        self.start_agent_git(name, &shown, move |git, cancel| {
            // A previous attempt can have finished creating this checkout just
            // before cancellation or process exit. Its owner is verified below.
            if create {
                if !tree.checkout.exists() {
                    git.create_chat_worktree(&project, &tree, None, None, None, cancel)?;
                }
                copy_worktree_files(&git, &project, &tree, None, &globs, cancel)?;
            }
            let diff = git.chat_handoff_patch(&project, &tree, action.destination(), cancel)?;
            Ok(Outcome::Patch(project, tree, diff, action))
        });
    }

    fn start_agent_git(
        &mut self,
        name: &str,
        path: &str,
        job: impl FnOnce(Git, &Cancel) -> Result<Outcome, String> + Send + 'static,
    ) {
        let (id, cancel) = self.agent.chat.begin();
        self.agent.chat.update(AgentEvent::Started(ai::ToolCall {
            name: name.to_owned(),
            id: id.to_string(),
            arguments: Json::object([("path", Json::String(path.to_owned()))]).compact(),
        }));
        self.agent.chat.scroll = 0.0;
        self.save_agent_chat();
        self.spawn_agent_git_step(id, cancel, job);
    }

    fn spawn_agent_git_step(
        &mut self,
        id: u64,
        cancel: Cancel,
        job: impl FnOnce(Git, &Cancel) -> Result<Outcome, String> + Send + 'static,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        if self
            .with_agent_turn(id, |chat| chat.worktree_result = Some(rx))
            .is_none()
        {
            return;
        }
        self.spawn_git(UserEvent::AgentWorktreeReady(id), move |git| {
            let result = git
                .map_err(|e| e.to_string())
                .and_then(|git| job(git, &cancel));
            let _ = tx.send(result);
        });
    }

    fn check_agent_handoff(
        &self,
        local: &Path,
        tree: &ChatWorktree,
        update: &ChatPatch,
        guard: &HandoffGuard,
    ) -> Result<(), String> {
        if guard.locked || self.editor.root() == Some(local) && self.editor.all_locked() {
            return Err(t!("agent-worktree-locked").to_owned());
        }
        let root =
            git::find_root(local).ok_or_else(|| t!("agent-worktree-needs-git").to_owned())?;
        for path in &update.paths {
            let to = root.join(path);
            let from = tree.checkout.join(path);
            for path in [&to, &from] {
                if guard.paths.contains(path)
                    || guard.unsaved.contains(path)
                    || self.link.shared.opened_elsewhere(path, self.link.key)
                    || self.editor.documents.iter().any(|d| {
                        d.path.as_ref() == Some(path)
                            && (d.is_dirty() || d.in_provisional() || d.readonly_reason().is_some())
                    })
                {
                    return Err(t!(
                        "agent-worktree-buffer",
                        path = path.display().to_string()
                    ));
                }
            }
        }
        Ok(())
    }

    pub(in crate::app) fn remember_agent_handoff_buffers(&mut self) {
        let root = self.editor.root();
        for chat in std::iter::once(&mut self.agent.chat)
            .chain(self.link.shared.agent_chats.borrow_mut().iter_mut())
        {
            if chat.sessions.root.as_deref() == root
                && let Some(guard) = &mut chat.handoff_guard
            {
                guard.observe(&self.editor);
            }
        }
    }

    pub(in crate::app) fn agent_worktree_ready(&mut self, id: u64) {
        let visible = self.agent.chat.owns_turn(id);
        let Some((rx, cancel, preview, child_preview, project)) = self
            .with_agent_turn(id, |chat| {
                Some((
                    chat.worktree_result.take()?,
                    chat.running.as_ref()?.1.clone(),
                    chat.worktree_preview.clone(),
                    chat.child_preview.clone(),
                    chat.sessions.root.clone()?,
                ))
            })
            .flatten()
        else {
            return;
        };
        let result = rx.recv().map_err(|e| e.to_string()).and_then(|r| r);
        let status = match result {
            Ok(Outcome::Located(tree, note)) => {
                let mut detail =
                    self.finish_agent_handoff(id, &project, tree, ChatCheckout::Worktree);
                if let Some(note) = note {
                    detail.push('\n');
                    detail.push_str(&note);
                }
                Ok(detail)
            }
            Ok(Outcome::Relocated(path, archive)) => {
                if self.editor.root() == Some(project.as_path()) {
                    self.git_refresh();
                }
                if visible {
                    self.refresh_agent_skills();
                }
                let path = path.display().to_string();
                Ok(if archive {
                    t!("agent-worktree-archived", path = path)
                } else {
                    t!("agent-worktree-restored", path = path)
                })
            }
            Ok(Outcome::Patch(_, tree, diff, Transfer::ChildApply))
                if child_preview
                    .as_ref()
                    .is_none_or(|preview| !preview.matches(&tree, &diff)) =>
            {
                Err(t!("agent-worktree-review-again").to_owned())
            }
            Ok(Outcome::Patch(_, _, diff, action))
                if !action.child()
                    && !action.previews()
                    && action.destination() == ChatCheckout::Local
                    && preview
                        .as_ref()
                        .is_some_and(|(base, tip)| base != &diff.base || tip != &diff.tip) =>
            {
                Err(t!("agent-worktree-review-again").to_owned())
            }
            Ok(Outcome::Patch(_, _, diff, action))
                if diff.paths.is_empty() && !matches!(action, Transfer::Handoff(_)) =>
            {
                self.with_agent_turn(id, |chat| {
                    if action.child() {
                        chat.child_preview = None;
                    } else {
                        chat.worktree_preview = None;
                    }
                });
                Ok(t!("agent-worktree-clean").to_owned())
            }
            Ok(Outcome::Patch(_, tree, diff, action)) if action.previews() => {
                self.with_agent_turn(id, |chat| {
                    if action.child() {
                        chat.child_preview = Some(ChildPreview {
                            id: tree.id,
                            base: diff.base.clone(),
                            tip: diff.tip.clone(),
                        });
                    } else {
                        chat.worktree_preview = Some((diff.base.clone(), diff.tip.clone()));
                    }
                });
                if visible {
                    self.show_agent_detail(
                        t!("agent-worktree-preview"),
                        &String::from_utf8_lossy(&diff.patch),
                        "patch.diff",
                    );
                }
                Ok(t!("agent-worktree-previewed", count = diff.paths.len()))
            }
            Ok(Outcome::Patch(project, tree, diff, action)) => {
                let guard = self
                    .with_agent_turn(id, |chat| chat.handoff_guard.take())
                    .flatten();
                let check = guard
                    .ok_or_else(|| t!("agent-worktree-review-again").to_owned())
                    .and_then(|guard| {
                        if let Transfer::Handoff(to) = action {
                            let from = if to == ChatCheckout::Local {
                                &tree.cwd
                            } else {
                                &project
                            };
                            if let Some(path) = guard.unsaved.iter().find(|p| p.starts_with(from)) {
                                return Err(t!(
                                    "agent-worktree-save",
                                    path = path.display().to_string()
                                ));
                            }
                            self.check_saved_agent_files(from)?;
                        }
                        if diff.paths.is_empty() {
                            return Ok(());
                        }
                        self.check_agent_handoff(&project, &tree, &diff, &guard)
                    });
                match check {
                    Ok(()) => {
                        self.spawn_agent_git_step(id, cancel, move |git, cancel| {
                            let target = if action.destination() == ChatCheckout::Local {
                                git::find_root(&project)
                                    .ok_or_else(|| t!("agent-worktree-needs-git").to_owned())?
                            } else {
                                tree.checkout.clone()
                            };
                            let paths = diff.paths.iter().map(|p| target.join(p)).collect();
                            git.apply_chat_patch(&project, &tree, diff, cancel)?;
                            Ok(Outcome::Applied(tree, action, paths))
                        });
                        return;
                    }
                    Err(error) => Err(error),
                }
            }
            Ok(Outcome::Applied(tree, action, paths)) => {
                self.sync_documents(|p| paths.iter().any(|changed| changed == p));
                self.rescan_tree_paths(&paths);
                if let Transfer::Handoff(to) = action {
                    Ok(self.finish_agent_handoff(id, &project, tree, to))
                } else {
                    self.with_agent_turn(id, |chat| {
                        if action.child() {
                            chat.child_preview = None;
                        } else {
                            chat.worktree_preview = None;
                        }
                    });
                    if self.editor.root() == Some(project.as_path()) {
                        self.git_refresh();
                    }
                    Ok(t!("agent-worktree-applied", count = paths.len()))
                }
            }
            Err(e) => Err(e),
        };
        let failed = status.is_err();
        let detail = status.unwrap_or_else(|e| e);
        self.with_agent_turn(id, |chat| {
            if let Some(row) = chat.running_tool(&id.to_string())
                && let Role::Tool(tool) = &mut row.role
            {
                row.text = detail.clone().into();
                tool.status = if failed {
                    ToolStatus::Failed
                } else {
                    ToolStatus::Done
                };
            }
        });
        if visible {
            self.notify(
                if failed {
                    crate::app::NoticeKind::Warning
                } else {
                    crate::app::NoticeKind::Info
                },
                detail,
            );
        }
        self.agent_update(id, AgentEvent::Done);
    }

    fn finish_agent_handoff(
        &mut self,
        id: u64,
        project: &Path,
        tree: ChatWorktree,
        to: ChatCheckout,
    ) -> String {
        let cwd = match to {
            ChatCheckout::Local => project,
            ChatCheckout::Worktree => &tree.cwd,
        }
        .display()
        .to_string();
        self.with_agent_turn(id, |chat| {
            chat.worktree = Some(tree);
            chat.checkout = to;
            chat.worktree_preview = None;
            chat.child_preview = None;
        });
        if self.agent.chat.owns_turn(id) {
            self.refresh_agent_skills();
        }
        if self.editor.root() == Some(project) {
            self.git_refresh();
        }
        t!("agent-worktree-ready", path = cwd)
    }
}

pub(super) fn copy_worktree_files(
    git: &Git,
    project: &Path,
    tree: &ChatWorktree,
    source: Option<&ChatWorktree>,
    globs: &[String],
    cancel: &Cancel,
) -> Result<usize, String> {
    if globs.is_empty() {
        return Ok(0);
    }
    let _target = tree.reserve(project)?;
    let _source = source.map(|source| source.reserve(project)).transpose()?;
    let from = source.map_or(project, |source| &source.cwd);
    git.copy_ignored(from, &tree.cwd, globs, cancel)
}
