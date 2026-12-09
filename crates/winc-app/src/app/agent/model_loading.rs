//! Resume one user action after loading its chat's model records in the background.
use super::sessions::model_history::{ModelHistory, StoredModelHistory};
use super::*;
use std::io;
use std::sync::mpsc::{self, Receiver};

#[derive(Debug)]
pub(super) enum Operation {
    Request {
        text: String,
        retry: bool,
        baseline: Option<String>,
        consume_input: bool,
    },
    Compact,
    EditPrompt(usize),
    Verify {
        row: usize,
        outcome: String,
    },
}

#[derive(Debug)]
pub(super) struct Loading {
    ticket: u64,
    session: String,
    source: Arc<StoredModelHistory>,
    action: Operation,
    draft: String,
    cancel: Cancel,
    result: Receiver<io::Result<ModelHistory>>,
}

impl Loading {
    fn belongs_to(&self, chat: &AgentChat) -> bool {
        self.session == chat.session_id()
            && chat
                .deferred_wire()
                .is_some_and(|source| Arc::ptr_eq(source, &self.source))
    }
}

impl Drop for Loading {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl App {
    pub(crate) fn loading_agent_context(&self) -> bool {
        self.agent
            .model_loading
            .as_ref()
            .is_some_and(|loading| loading.belongs_to(&self.agent.chat))
    }

    pub(crate) fn agent_send_stops_turn(&self) -> bool {
        self.loading_agent_context() || self.agent.chat.send_stops_turn()
    }

    pub(super) fn cancel_model_loading(&mut self) -> bool {
        if self.loading_agent_context() {
            self.agent.model_loading = None;
            self.request_redraw();
            true
        } else {
            false
        }
    }

    /// Return true when the operation has been queued for the current chat.
    pub(super) fn require_model_history(
        &mut self,
        operation: impl FnOnce() -> Operation,
    ) -> io::Result<bool> {
        let Some(source) = self.agent.chat.deferred_wire().cloned() else {
            return Ok(false);
        };
        if self.loading_agent_context() {
            return Ok(true);
        }
        if self.link.proxy.is_none() {
            self.agent.chat.install_model_history(source.read(None)?);
            return Ok(false);
        }
        let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let cancel = Cancel::default();
        let (send, result) = mpsc::channel();
        self.agent.model_loading = Some(Loading {
            ticket,
            session: self.agent.chat.session_id().to_owned(),
            source: source.clone(),
            action: operation(),
            draft: self.agent.chat.input.text().to_owned(),
            cancel: cancel.clone(),
            result,
        });
        self.spawn_then(UserEvent::AgentModelHistoryReady(ticket), move || {
            let _ = send.send(source.read(Some(&cancel)));
        });
        self.request_redraw();
        Ok(true)
    }

    pub(in crate::app) fn agent_model_history_ready(&mut self, ticket: u64) {
        if self
            .agent
            .model_loading
            .as_ref()
            .is_none_or(|task| task.ticket != ticket)
        {
            return;
        }
        let Some(task) = self.agent.model_loading.take() else {
            return;
        };
        self.request_redraw();
        if !task.belongs_to(&self.agent.chat) || self.agent.chat.running() {
            return;
        }
        let history = match task.result.try_recv() {
            Ok(Ok(history)) => history,
            Ok(Err(error)) => {
                self.agent_store_error(error);
                return;
            }
            Err(error) => {
                self.agent_store_error(io::Error::other(error));
                return;
            }
        };
        self.agent.chat.install_model_history(history);
        let result = match &task.action {
            Operation::Request {
                text,
                retry,
                baseline,
                consume_input,
            } => {
                self.start_agent_request_from(
                    text.clone(),
                    *retry,
                    baseline.as_deref(),
                    *consume_input && self.agent.chat.input.text() == task.draft,
                );
                Ok(())
            }
            Operation::Compact => self.compact_agent_chat(),
            Operation::EditPrompt(row) => self.edit_agent_prompt(*row),
            Operation::Verify { row, outcome } => {
                self.confirm_agent_tool_outcome(&task.session, *row, outcome);
                Ok(())
            }
        };
        if let Err(error) = result {
            self.notify(crate::app::NoticeKind::Warning, error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::snapshot::blank_app;
    use std::fs;

    fn saved_chat() -> (tempfile::TempDir, App) {
        let fixture = tempfile::tempdir().unwrap();
        let project = fixture.path().join("project");
        fs::create_dir(&project).unwrap();
        let mut app = blank_app(false);
        app.store.state_path = Some(fixture.path().join("state.json"));
        app.open_folder_now(&project);
        app.agent.chat.messages.push(Message {
            role: Role::Assistant,
            text: "Visible answer".into(),
        });
        app.agent.chat.wire = vec![ChatMessage::new("assistant", "Summary")];
        app.agent.chat.branches.archived = (0..24)
            .map(|i| ChatMessage::new("assistant", format!("Original record {i}")))
            .collect();
        app.agent.chat.input.set_text("/mcp");
        app.write_agent_chat().unwrap();
        let id = app.agent.chat.session_id().to_owned();
        app.new_agent_chat(false);
        app.open_agent_chat(&id).unwrap();
        assert!(app.agent.chat.deferred_wire().is_some());
        assert!(app.agent.chat.wire.is_empty());
        (fixture, app)
    }

    fn queue_read(app: &mut App, ticket: u64) -> (Cancel, mpsc::Sender<io::Result<ModelHistory>>) {
        let (send, result) = mpsc::channel();
        let cancel = Cancel::default();
        app.agent.model_loading = Some(Loading {
            ticket,
            session: app.agent.chat.session_id().to_owned(),
            source: app.agent.chat.deferred_wire().unwrap().clone(),
            action: Operation::Request {
                text: "/mcp".into(),
                retry: false,
                baseline: None,
                consume_input: true,
            },
            draft: app.agent.chat.input.text().to_owned(),
            cancel: cancel.clone(),
            result,
        });
        (cancel, send)
    }

    #[test]
    fn a_corrupt_archive_keeps_visible_history_and_the_draft() {
        let (_fixture, mut app) = saved_chat();
        let dir = app.agent.chat.sessions.directory.as_ref().unwrap();
        let mut blocks = fs::read_dir(dir.join("blocks")).unwrap();
        let block = blocks.next().unwrap().unwrap().path();
        assert!(blocks.next().is_none());
        let original = fs::read(&block).unwrap();
        fs::write(&block, "damaged block").unwrap();
        let load = app.require_model_history(|| Operation::Compact);
        assert_eq!(load.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(app.agent.chat.messages[0].text, "Visible answer");
        assert_eq!(app.agent.chat.input.text(), "/mcp");
        assert!(app.agent.chat.wire.is_empty());
        app.write_agent_chat().unwrap();
        fs::write(block, original).unwrap();
        assert!(!app.require_model_history(|| Operation::Compact).unwrap());
        assert_eq!(app.agent.chat.wire[0].content, "Summary");
        assert_eq!(app.agent.chat.branches.archived.len(), 24);
    }

    #[test]
    fn stopping_or_switching_rejects_stale_loads_and_preserves_new_drafts() {
        let (_fixture, mut app) = saved_chat();
        let id = app.agent.chat.session_id().to_owned();
        let (stopped, _) = queue_read(&mut app, 1);
        assert!(app.agent_send_stops_turn());
        assert!(app.cancel_model_loading());
        assert!(stopped.is_cancelled());
        app.agent_model_history_ready(1);
        assert!(!app.loading_agent_context());

        let (switched, stale) = queue_read(&mut app, 2);
        app.new_agent_chat(false);
        app.agent.chat.input.set_text("Another chat draft");
        assert!(switched.is_cancelled());
        assert!(stale.send(Err(io::ErrorKind::Interrupted.into())).is_err());
        app.agent_model_history_ready(2);
        assert_eq!(app.agent.chat.input.text(), "Another chat draft");
        app.open_agent_chat(&id).unwrap();

        let (_, current) = queue_read(&mut app, 3);
        app.agent.chat.input.set_text("New draft while reading");
        app.agent_model_history_ready(2);
        assert!(app.loading_agent_context());
        current
            .send(app.agent.chat.deferred_wire().unwrap().read(None))
            .unwrap();
        app.agent_model_history_ready(3);
        assert!(!app.loading_agent_context());
        assert!(app.agent.chat.deferred_wire().is_none());
        assert_eq!(app.agent.chat.wire[0].content, "Summary");
        assert_eq!(app.agent.chat.input.text(), "New draft while reading");
    }
}
