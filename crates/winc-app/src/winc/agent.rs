//! Agent workers address their turn, even after its window has been closed.
use super::*;
use crate::app::agent::{AgentChat, AgentTask, TaskTarget};

impl Shared {
    pub(crate) fn worktree_is_open(&self, folder: &Path) -> bool {
        self.roots
            .borrow()
            .iter()
            .chain(self.extra.borrow().iter())
            .any(|(_, path)| path.starts_with(folder))
            || self
                .documents
                .borrow()
                .iter()
                .any(|(_, path, _)| path.starts_with(folder))
    }

    /// A saved-file handoff also needs to account for edits in a sibling window.
    pub(crate) fn unsaved_elsewhere(
        &self,
        folder: &Path,
        except: Option<WindowKey>,
    ) -> Option<PathBuf> {
        self.documents
            .borrow()
            .iter()
            .find(|(key, path, unsaved)| {
                Some(*key) != except && *unsaved && path.starts_with(folder)
            })
            .map(|(_, path, _)| path.clone())
    }
}

impl Winc {
    /// Capture open document paths and unsaved edits together for cross-window handoffs.
    pub(super) fn refresh_shared_documents(&self) {
        // 逐项比较，没有变化时不分配内存；耗时与各窗口打开的文档数成正比。
        let documents = || {
            self.windows.iter().flat_map(|slot| {
                let paths = slot.app.editor.documents.iter();
                paths.filter_map(|doc| {
                    Some((
                        slot.key,
                        doc.path.as_deref()?,
                        doc.is_dirty() || doc.in_provisional(),
                    ))
                })
            })
        };
        let same = {
            let known = self.shared.documents.borrow();
            known.len() == documents().count()
                && (known.iter().zip(documents())).all(|((k, p, dirty), (key, path, unsaved))| {
                    *k == key && p == path && *dirty == unsaved
                })
        };
        if !same {
            let fresh = documents().map(|(key, path, unsaved)| (key, path.to_path_buf(), unsaved));
            *self.shared.documents.borrow_mut() = fresh.collect();
        }
    }

    pub(crate) fn route_agent_event(&mut self, event: UserEvent) {
        let id = match &event {
            UserEvent::AgentUpdate(id, _)
            | UserEvent::AgentApproval(id, ..)
            | UserEvent::AgentWorktreeReady(id) => *id,
            _ => return,
        };
        let visible = self.windows.iter().find(|s| s.app.agent.chat.owns_turn(id));
        let key = visible
            .map(|s| s.key)
            .or_else(|| {
                let parked = self.shared.agent_chats.borrow();
                let chat = parked.iter().find(|c| c.owns_turn(id))?;
                let mut project_windows = self
                    .windows
                    .iter()
                    .filter(|s| !s.app.window.hidden && s.app.session_path() == chat.project());
                project_windows
                    .clone()
                    .find(|s| s.app.has_agent_tab(chat.session_id()))
                    .or_else(|| project_windows.next())
                    .map(|s| s.key)
            })
            .or_else(|| self.active_key());
        if let Some(app) = key.and_then(|key| self.by_key(key)) {
            app.handle_event(event);
        } else if let UserEvent::AgentApproval(_, ticket, _) = event {
            crate::app::agent::decline_agent_approval(ticket);
        }
    }

    pub(super) fn focus_open_agent_task(&mut self, target: &TaskTarget) -> bool {
        let matching = self
            .windows
            .iter()
            .find(|s| s.app.agent.chat.owns_turn(target.turn))
            .or_else(|| {
                self.windows.iter().find(|s| {
                    !s.app.window.hidden && s.app.session_path() == target.project.as_deref()
                })
            });
        // A one-off instance has no window template. Use its normal save/close
        // flow to switch workspaces when the origin is no longer open.
        let matching = matching
            .map(|s| s.key)
            .or_else(|| self.template.is_none().then(|| self.active_key()).flatten());
        let Some(key) = matching else {
            return false;
        };
        let app = self.by_key(key).expect("window exists");
        app.show_agent_task(target.clone());
        app.raise();
        self.activate(key);
        true
    }

    pub(super) fn open_agent_task_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        target: TaskTarget,
    ) {
        // Root-based window reuse can select a different .winc project that
        // happens to share the first folder. Only reuse an exact project above.
        if let Some(key) = self.new_window(event_loop, None, None, true)
            && let Some(app) = self.by_key(key)
        {
            app.show_agent_task(target);
        }
    }

    pub(super) fn refresh_agent_activity(&mut self) {
        let parked = self.shared.agent_chats.borrow();
        let chats = parked
            .iter()
            .chain(self.windows.iter().map(|s| &s.app.agent.chat));
        let counts = chats
            .clone()
            .filter(|c| c.running())
            .fold((0, 0), |(runs, approvals), chat| {
                (runs + 1, approvals + usize::from(chat.approval.is_some()))
            });
        let changed = self.shared.agent_activity.replace(counts) != counts;
        // Mouse movement also settles the event loop. Build row titles and paths
        // only while someone has the task list open.
        let tasks: Option<Vec<AgentTask>> = self
            .windows
            .iter()
            .any(|s| s.app.showing_agent_tasks())
            .then(|| chats.filter_map(AgentChat::task).collect());
        drop(parked);
        for slot in &mut self.windows {
            if let Some(tasks) = &tasks {
                slot.app.refresh_agent_tasks(tasks);
            }
            if changed {
                slot.app.request_redraw();
            }
        }
    }
}
