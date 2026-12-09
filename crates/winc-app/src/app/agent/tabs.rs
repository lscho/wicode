//! Agent chats use regular editor tabs and keep their existing chat sessions.
use super::*;
use crate::app::{AuxTab, Focus};

#[cfg(test)]
mod tests;

impl App {
    pub(super) fn switch_agent_chat(&mut self, next: AgentChat) {
        let top_tab = self.agent_editor_shown();
        self.agent.search = None;
        self.agent.child_load = None;
        self.agent.log_read = None;
        self.agent.model_loading = None;
        let previous = std::mem::replace(&mut self.agent.chat, next);
        self.agent.menu = None;
        self.park_agent_chat(previous, false);
        self.refresh_agent_skills();
        if top_tab {
            self.show_agent_editor();
        }
    }

    pub(super) fn park_agent_chat(&mut self, mut previous: AgentChat, current: bool) {
        previous.layout.copy_pending = None;
        if matches!(
            self.pointer.drag,
            crate::app::Drag::AgentText | crate::app::Drag::AgentTable { .. }
        ) {
            self.pointer.drag = crate::app::Drag::None;
        }
        let id = previous.session_id().to_owned();
        let saved = previous.save(current);
        let open = self.update_agent_tabs(&id, previous.session_id(), &previous.title());
        if open
            || previous.running()
            || (previous.has_content() && (!previous.stored() || saved.is_err()))
        {
            self.link.shared.agent_chats.borrow_mut().push(previous);
        }
        if let Err(error) = saved {
            self.agent_store_error(error);
        }
    }

    pub(super) fn update_agent_tabs(&mut self, previous: &str, session: &str, title: &str) -> bool {
        let mut open = false;
        for doc in &mut self.editor.documents {
            if doc.agent_chat.as_deref() == Some(previous) {
                doc.agent_chat = Some(session.to_owned());
                doc.title = Some(title.to_owned());
                open = true;
            }
        }
        open
    }

    pub(super) fn save_in_agent_tab(
        &mut self,
        write: impl FnOnce(&mut AgentChat) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let previous = self.agent.chat.session_id().to_owned();
        write(&mut self.agent.chat)?;
        let session = self.agent.chat.session_id().to_owned();
        self.update_agent_tabs(&previous, &session, &self.agent.chat.title());
        Ok(())
    }

    pub(crate) fn agent_editor_shown(&self) -> bool {
        self.editor
            .active()
            .and_then(|doc| doc.agent_chat.as_deref())
            == Some(self.agent.chat.session_id())
    }

    pub(crate) fn has_agent_tab(&self, id: &str) -> bool {
        self.editor
            .documents
            .iter()
            .any(|doc| doc.agent_chat.as_deref() == Some(id))
    }

    pub(crate) fn agent_tab_title(&self, id: &str) -> Option<String> {
        if self.agent.chat.session_id() == id {
            return Some(self.agent.chat.tab_title());
        }
        self.link
            .shared
            .agent_chats
            .borrow()
            .iter()
            .find(|chat| {
                chat.session_id() == id && chat.sessions.same_project(&self.agent.chat.sessions)
            })
            .map(AgentChat::tab_title)
    }

    pub(in crate::app) fn agent_hits_current(&self) -> bool {
        let hits = &self.hits.agent;
        hits.session.as_deref() == Some(self.agent.chat.session_id())
            && hits.approval_ticket
                == self
                    .agent
                    .chat
                    .approval
                    .as_ref()
                    .map(|approval| approval.ticket)
    }

    fn with_temporary_agent_chat<T>(
        &mut self,
        chat: AgentChat,
        f: impl FnOnce(&mut Self) -> T,
    ) -> (AgentChat, T) {
        let original = std::mem::replace(&mut self.agent.chat, chat);
        let result = f(self);
        (std::mem::replace(&mut self.agent.chat, original), result)
    }

    pub(super) fn split_agent_sessions(&self) -> impl Iterator<Item = &str> {
        self.editor
            .panes
            .others
            .iter()
            .filter_map(|pane| self.editor.document(pane.active?))
            .filter_map(|doc| doc.agent_chat.as_deref())
    }

    /// Restore the selected chat of each other pane without changing the project's current chat.
    pub(in crate::app) fn prepare_split_agent_chats(&mut self) {
        let selected: Vec<_> = self.split_agent_sessions().map(str::to_owned).collect();
        if selected.is_empty() {
            return;
        }
        if self.agent.chat.session_id().is_empty() {
            self.sync_agent_project();
        }
        for id in selected {
            if self.agent.chat.session_id() == id
                || self.link.shared.agent_chats.borrow().iter().any(|chat| {
                    chat.session_id() == id && chat.sessions.same_project(&self.agent.chat.sessions)
                })
            {
                continue;
            }
            if let Ok(chat) = self.agent.chat.saved_sibling(&id) {
                let (chat, ()) = self.with_temporary_agent_chat(chat, Self::estimate_agent_history);
                self.link.shared.agent_chats.borrow_mut().push(chat);
            }
        }
    }

    /// Draw or scroll an unfocused pane without activating its chat or saving it as current.
    pub(crate) fn with_pane_agent<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let Some(id) = self
            .editor
            .active()
            .and_then(|doc| doc.agent_chat.as_deref())
        else {
            return f(self);
        };
        let parked = (id != self.agent.chat.session_id())
            .then(|| self.take_parked_agent_chat(id))
            .flatten();
        let menu = self.agent.menu.take();
        let result = if let Some((index, chat)) = parked {
            let (chat, result) = self.with_temporary_agent_chat(chat, f);
            let mut parked = self.link.shared.agent_chats.borrow_mut();
            let index = index.min(parked.len());
            parked.insert(index, chat);
            result
        } else {
            // A split of the same tab shares the transcript, but its unfocused copy does not own keyboard focus.
            let keyboard = std::mem::take(&mut self.agent.chat.layout.keyboard);
            let result = f(self);
            self.agent.chat.layout.keyboard = keyboard;
            result
        };
        self.agent.menu = menu;
        result
    }

    pub(in crate::app) fn show_agent_editor(&mut self) {
        self.sync_agent_project();
        let id = self.agent.chat.session_id().to_owned();
        if self.agent.open {
            let dock = self.aux_tab_dock(AuxTab::Agent);
            self.agent.open = false;
            self.agent.in_panel = false;
            self.after_aux_tab_closed(dock);
        }
        let index = if let Some(document) = self
            .editor
            .documents
            .iter()
            .find(|doc| doc.agent_chat.as_deref() == Some(&id))
            .map(|doc| doc.id)
        {
            if !self.editor.tabs().iter().any(|doc| doc.id == document)
                && let Some(pane) = self
                    .editor
                    .panes
                    .others
                    .iter()
                    .find(|pane| pane.tabs.contains(&document))
                    .map(|pane| pane.id)
            {
                self.switch_pane(pane);
            }
            let Some(index) = self.editor.index_of(document) else {
                return;
            };
            index
        } else {
            self.auto_save_active();
            if let Err(error) = self.write_agent_chat() {
                self.agent_store_error(error);
            }
            self.editor.new_agent_tab(
                self.agent.chat.session_id().to_owned(),
                &self.agent.chat.title(),
            )
        };
        self.activate_tab(index);
        self.focus = Focus::AgentInput;
        self.remember_session();
    }

    pub(super) fn reveal_agent_chat(&mut self) {
        if self.agent_dock_shown() {
            self.show_agent_tab();
        } else {
            self.show_agent_editor();
        }
    }

    pub(in crate::app) fn new_agent_editor_chat(&mut self) {
        self.sync_agent_project();
        let already_open = self.agent_editor_shown();
        self.new_agent_chat(false);
        if !already_open {
            self.show_agent_editor();
        }
    }

    pub(in crate::app) fn open_agent_editor_picker(&mut self) {
        self.show_agent_editor();
        self.toggle_agent_menu(AgentMenuKind::Sessions);
    }

    pub(in crate::app) fn toggle_agent_editor(&mut self) {
        if self.agent_editor_shown()
            && let Some(document) = self.editor.active()
        {
            self.close_tabs(vec![document.id]);
        } else {
            self.show_agent_editor();
        }
    }

    pub(in crate::app) fn sync_agent_editor(&mut self) {
        let Some(session) = self.editor.active().and_then(|doc| doc.agent_chat.clone()) else {
            if !self.agent.in_panel && matches!(self.focus, Focus::AgentInput | Focus::AgentHistory)
            {
                self.focus = Focus::Editor;
            }
            return;
        };
        if session != self.agent.chat.session_id() {
            self.sync_agent_project();
        }
        if session != self.agent.chat.session_id()
            && let Err(error) = self.open_agent_chat(&session)
        {
            self.agent_store_error(error);
            if let Some(doc) = self.editor.active() {
                self.discard_tab(doc.id);
            }
            return;
        }
        if self.focus == Focus::Editor {
            self.focus = Focus::AgentInput;
        }
    }
}

impl AgentChat {
    fn tab_title(&self) -> String {
        let title = self.workspace_title();
        let activity = match &self.approval {
            Some(approval) if approval.needs_text() => t!("agent-question-waiting"),
            Some(_) => t!("agent-tool-waiting"),
            None if self.running() => t!("agent-tool-running"),
            None => return title,
        };
        format!("{activity} · {title}")
    }
}
