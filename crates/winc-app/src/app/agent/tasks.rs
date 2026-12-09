//! In-process tasks are owned by their chat. The worker can outlive its original window.
use super::*;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskTarget {
    pub(crate) turn: u64,
    pub(crate) project: Option<PathBuf>,
    pub(crate) session: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentTask {
    pub(crate) target: TaskTarget,
    pub(crate) title: String,
    pub(crate) waiting: bool,
    pub(crate) needs_reply: bool,
}

impl AgentChat {
    pub(crate) fn task(&self) -> Option<AgentTask> {
        Some(AgentTask {
            target: TaskTarget {
                turn: self.running.as_ref()?.0,
                project: self.sessions.project.clone(),
                session: self.session_id().to_owned(),
            },
            title: self.title(),
            waiting: self.approval.is_some(),
            needs_reply: self.approval.as_ref().is_some_and(Approval::needs_text),
        })
    }

    pub(crate) fn project(&self) -> Option<&Path> {
        self.sessions.project.as_deref()
    }
}

pub(crate) const TASK_PAGE: usize = 5;

#[derive(Debug)]
pub(crate) struct TaskList {
    query: String,
    rows: Vec<AgentTask>,
    page: usize,
    page_size: usize,
}

impl Default for TaskList {
    fn default() -> Self {
        Self {
            query: String::new(),
            rows: Vec::new(),
            page: 0,
            page_size: TASK_PAGE,
        }
    }
}

impl TaskList {
    pub(crate) fn visible(&self) -> &[AgentTask] {
        let start = (self.page * self.page_size).min(self.rows.len());
        &self.rows[start..(start + self.page_size).min(self.rows.len())]
    }

    pub(crate) fn more(&self) -> bool {
        self.rows.len() > self.page_size
    }

    pub(crate) fn fit(&mut self, slots: usize) {
        let per_page = slots
            .saturating_sub(usize::from(self.rows.len() > slots))
            .clamp(1, TASK_PAGE);
        self.page = self.page * self.page_size / per_page;
        self.page_size = per_page;
    }

    fn update(&mut self, all: &[AgentTask]) -> bool {
        let mut rows: Vec<_> =
            all.iter()
                .filter(|task| {
                    self.query.is_empty()
                        || task.title.to_lowercase().contains(&self.query)
                        || task.target.project.as_ref().is_some_and(|p| {
                            p.to_string_lossy().to_lowercase().contains(&self.query)
                        })
                })
                .cloned()
                .collect();
        rows.sort_by_key(|task| (!task.waiting, task.target.turn));
        if self.rows == rows {
            return false;
        }
        self.page = self.page.min(rows.len().saturating_sub(1) / self.page_size);
        self.rows = rows;
        true
    }
}

impl App {
    pub(super) fn with_agent_turn<T>(
        &mut self,
        id: u64,
        f: impl FnOnce(&mut AgentChat) -> T,
    ) -> Option<T> {
        if self.agent.chat.owns_turn(id) {
            Some(f(&mut self.agent.chat))
        } else {
            self.link
                .shared
                .agent_chats
                .borrow_mut()
                .iter_mut()
                .find(|c| c.owns_turn(id))
                .map(f)
        }
    }

    pub(super) fn other_agent_activity(&self) -> (usize, usize) {
        let parked = self.link.shared.agent_chats.borrow();
        let (running, approvals) = self.link.shared.agent_activity.get();
        (
            parked
                .iter()
                .filter(|c| c.running())
                .count()
                .max(running.saturating_sub(usize::from(self.agent.chat.running()))),
            parked
                .iter()
                .filter(|c| c.approval.is_some())
                .count()
                .max(approvals.saturating_sub(usize::from(self.agent.chat.approval.is_some()))),
        )
    }

    pub(crate) fn showing_agent_tasks(&self) -> bool {
        self.agent
            .menu
            .is_some_and(|menu| menu.kind == AgentMenuKind::Tasks)
    }

    pub(super) fn list_agent_tasks(&mut self, query: &str) {
        self.agent.search = None;
        self.agent.tasks = TaskList {
            query: query.trim().to_lowercase(),
            ..Default::default()
        };
        self.agent.menu = Some(AgentMenu {
            kind: AgentMenuKind::Tasks,
        });
        let tasks = self
            .link
            .shared
            .agent_chats
            .borrow()
            .iter()
            .chain([&self.agent.chat])
            .filter_map(AgentChat::task)
            .collect::<Vec<_>>();
        self.refresh_agent_tasks(&tasks);
    }

    pub(crate) fn refresh_agent_tasks(&mut self, all: &[AgentTask]) {
        if self.showing_agent_tasks() && self.agent.tasks.update(all) {
            self.request_redraw();
        }
    }

    pub(in crate::app) fn choose_agent_task(&mut self, index: usize) {
        if let Some(target) = self.hits.agent.task_targets.get(index).cloned() {
            self.agent.menu = None;
            if self.link.key.is_some() {
                self.link
                    .shared
                    .request(crate::winc::Request::OpenAgentTask(target));
            } else {
                self.show_agent_task(target);
            }
        } else if self.agent.tasks.more() {
            let tasks = &mut self.agent.tasks;
            tasks.page = (tasks.page + 1) % tasks.rows.len().div_ceil(tasks.page_size);
        }
        self.request_redraw();
    }

    pub(crate) fn show_agent_task(&mut self, target: TaskTarget) {
        if target
            .project
            .as_deref()
            .is_some_and(winc_backend::is_remote)
        {
            self.notify(crate::app::NoticeKind::Warning, t!("agent-local-only"));
        } else if self.session_path() == target.project.as_deref() {
            self.attach_agent_task(target);
        } else {
            self.switch_to_agent_task(target);
        }
    }

    fn switch_to_agent_task(&mut self, target: TaskTarget) {
        if let Some(project) = target.project.as_deref() {
            let Some((root, _)) = self.folder_target(project) else {
                return;
            };
            if winc_backend::is_remote(&root) {
                self.notify(crate::app::NoticeKind::Warning, t!("agent-local-only"));
                return;
            }
            if !root.is_dir() {
                self.notify(
                    crate::app::NoticeKind::Error,
                    t!(
                        "workspace-folder-missing",
                        path = root.display().to_string()
                    ),
                );
                return;
            }
        }
        let request = crate::app::CloseRequest::AgentTask(target);
        if !self.confirm_terminal_quit(request.clone()) {
            self.request_close(request);
        }
    }

    /// The caller has just created a window or completed its normal save/close flow.
    pub(crate) fn open_agent_task_project(&mut self, target: TaskTarget) {
        if let Some(project) = &target.project {
            if winc_backend::is_remote(project) {
                self.notify(crate::app::NoticeKind::Warning, t!("agent-local-only"));
                return;
            }
            self.open_folder_now(project);
        } else if self.editor.workspace.is_some() {
            self.close_folder_now();
        }
        self.attach_agent_task(target);
    }

    pub(in crate::app) fn attach_agent_task(&mut self, target: TaskTarget) {
        if self.session_path() != target.project.as_deref() {
            self.notify(
                crate::app::NoticeKind::Warning,
                t!("agent-task-open-failed").to_owned(),
            );
            return;
        }
        self.sync_agent_project();
        if !self.agent.chat.owns_turn(target.turn) {
            let live = {
                let mut chats = self.link.shared.agent_chats.borrow_mut();
                chats
                    .iter()
                    .position(|c| {
                        c.owns_turn(target.turn) && c.project() == target.project.as_deref()
                    })
                    .map(|i| chats.remove(i))
            };
            let session = if let Some(chat) = live {
                self.switch_agent_chat(chat);
                self.agent.chat.session_id().to_owned()
            } else {
                target.session
            };
            if let Err(e) = self.open_agent_chat(&session) {
                self.agent_store_error(e);
                return;
            }
        }
        self.reveal_agent_chat();
    }

    pub(in crate::app) fn stop_agent_tasks_on_exit(&mut self) {
        let chats = std::mem::take(&mut *self.link.shared.agent_chats.borrow_mut());
        // Interrupt every process first. Use one deadline for the entire shutdown.
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        for chat in chats.iter().chain([&self.agent.chat]) {
            if let Some((_, cancel)) = &chat.running {
                cancel.cancel();
            }
        }
        for mut chat in chats {
            chat.interrupt_on_exit(deadline);
            if let Err(error) = chat.save(false) {
                self.agent_store_error(error);
            }
        }
        self.agent.chat.interrupt_on_exit(deadline);
        self.save_agent_chat();
    }
}
