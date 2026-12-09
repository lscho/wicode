use super::*;
use crate::app::NoticeKind;
use std::sync::mpsc::{self, Receiver};

#[derive(Debug)]
pub(in crate::app::agent) struct ReadRequest {
    id: u64,
    session: String,
    target: Target,
    clipboard_at: Option<u64>,
    cancel: Cancel,
    result: Receiver<io::Result<String>>,
}

#[derive(Debug)]
enum Target {
    CopyMessage,
    CopyLog,
    OpenLog(usize),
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
            self.finish_log_read(row, open, message.text.preview().to_owned());
            return;
        };
        let Some(store) = self.agent.chat.object_store() else {
            self.notify(NoticeKind::Warning, t!("agent-log-read-failed").to_owned());
            return;
        };
        let target = if open {
            Target::OpenLog(row)
        } else {
            Target::CopyLog
        };
        self.queue_history_read(target, move |cancel| object.read(&store, cancel));
    }

    pub(in crate::app::agent) fn copy_agent_message(&mut self, row: usize) {
        let chat = &self.agent.chat;
        let Some(message) = chat.messages.get(row) else {
            return;
        };
        let markdown = matches!(message.role, Role::Assistant | Role::Partial);
        let streaming = chat.streaming == Some(row);
        let body = message.text.clone();
        if body.object().is_none() {
            let text = if markdown {
                visible_text(&body, streaming)
            } else {
                body.preview().to_owned()
            };
            self.finish_agent_copy(text);
            return;
        }
        let store = chat.object_store();
        self.queue_history_read(Target::CopyMessage, move |cancel| {
            let text = body.read(store.as_ref(), cancel)?;
            Ok(if markdown {
                visible_text(&text, streaming)
            } else {
                text.into_owned()
            })
        });
    }

    fn queue_history_read(
        &mut self,
        target: Target,
        work: impl FnOnce(&Cancel) -> io::Result<String> + Send + 'static,
    ) {
        let id = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let (send, result) = mpsc::channel();
        let cancel = Cancel::default();
        let clipboard_at =
            (!matches!(target, Target::OpenLog(_))).then(|| self.clipboard.reserve_write());
        self.agent.log_read = Some(ReadRequest {
            id,
            session: self.agent.chat.session_id().to_owned(),
            target,
            clipboard_at,
            cancel: cancel.clone(),
            result,
        });
        self.spawn_then(UserEvent::AgentLogRead(id), move || {
            let _ = send.send(work(&cancel));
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
        if read.session != self.agent.chat.session_id()
            || read
                .clipboard_at
                .is_some_and(|at| !self.clipboard.is_current(at))
        {
            return;
        }
        match (&read.target, read.result.try_recv()) {
            (Target::OpenLog(row), Ok(Ok(text))) => self.finish_log_read(*row, true, text),
            (_, Ok(Ok(text))) => self.finish_agent_copy(text),
            (target, _) => self.notify(
                NoticeKind::Warning,
                if matches!(target, Target::CopyMessage) {
                    t!("agent-history-body-unavailable")
                } else {
                    t!("agent-log-read-failed")
                }
                .to_owned(),
            ),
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
