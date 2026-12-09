use super::*;
use crate::app::NoticeKind;
use std::sync::mpsc::{self, Receiver};

#[derive(Debug)]
pub(in crate::app::agent) struct ReadRequest {
    id: u64,
    session: String,
    row: usize,
    open: bool,
    cancel: Cancel,
    result: Receiver<io::Result<String>>,
}

impl Drop for ReadRequest {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl App {
    pub(in crate::app::agent) fn read_agent_log(&mut self, row: usize, open: bool) {
        let Some(message) = self.agent.chat.messages.get(row) else {
            return;
        };
        let Some(log) = message.command_log() else {
            return;
        };
        let Some(object) = log.object.clone() else {
            self.finish_log_read(row, open, message.text.clone());
            return;
        };
        let Some(store) = self.agent.chat.object_store() else {
            self.notify(NoticeKind::Warning, t!("agent-log-read-failed").to_owned());
            return;
        };
        let id = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let (send, result) = mpsc::channel();
        let cancel = Cancel::default();
        self.agent.log_read = Some(ReadRequest {
            id,
            session: self.agent.chat.session_id().to_owned(),
            row,
            open,
            cancel: cancel.clone(),
            result,
        });
        self.spawn_then(UserEvent::AgentLogRead(id), move || {
            let _ = send.send(object.read(&store, &cancel));
        });
    }

    pub(in crate::app) fn agent_log_read(&mut self, id: u64) {
        if self
            .agent
            .log_read
            .as_ref()
            .is_none_or(|read| read.id != id)
        {
            return;
        }
        let Some(read) = self.agent.log_read.take() else {
            return;
        };
        if read.session != self.agent.chat.session_id() {
            return;
        }
        match read.result.try_recv() {
            Ok(Ok(text)) => self.finish_log_read(read.row, read.open, text),
            _ => self.notify(NoticeKind::Warning, t!("agent-log-read-failed").to_owned()),
        }
    }

    fn finish_log_read(&mut self, row: usize, open: bool, text: String) {
        if open {
            let title = t!("agent-history-block", message = row + 1, block = 2);
            self.show_agent_detail(&title, &text, "output.txt");
        } else {
            self.finish_agent_copy(text);
        }
    }
}
