//! Private CLI transcripts. A process holds its session's lease for the entire invocation.
use super::super::*;
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::sync::MutexGuard;

#[cfg(test)]
mod tests;

pub(super) struct Journal {
    id: String,
    _lease: File,
    state: Mutex<State>,
}

struct State {
    chat: AgentChat,
    error: Option<String>,
}

pub(super) struct Turn {
    pub(super) history: Vec<ChatMessage>,
    pub(super) receipts: Vec<recovery::Receipt>,
    pub(super) hooks: hooks::Plan,
    pub(super) cancel: Cancel,
}

impl Turn {
    pub(super) fn once(system: String, prompt: String, hooks: hooks::Plan) -> Self {
        Self {
            history: vec![
                ChatMessage::new("system", system),
                ChatMessage::new("user", prompt),
            ],
            receipts: Vec::new(),
            hooks,
            cancel: Cancel::default(),
        }
    }
}

fn directory(state: Option<&Path>, project: &Path, root: &Path) -> Result<PathBuf, String> {
    let path = state
        .and_then(|state| sessions::project_directory(state, project))
        .ok_or_else(|| t!("agent-cli-session-storage").to_owned())?;
    // A project file may later point to a different primary folder.
    let workspace = Sha256::digest(root.as_os_str().as_encoded_bytes());
    Ok(path.join("cli").join(format!("{workspace:x}")))
}

pub(super) fn list(
    state: Option<&Path>,
    project: &Path,
    root: &Path,
) -> Result<Vec<(String, String)>, String> {
    let directory = directory(state, project, root)?;
    Ok(sessions::Sessions::scan_files(
        &directory,
        false,
        "",
        &Cancel::default(),
    ))
}

fn store_error(error: io::Error) -> String {
    t!("agent-history-error", error = error.to_string())
}

fn validate_id(id: &str) -> Result<(), String> {
    let valid = !id.is_empty()
        && id.len() <= 96
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-');
    if valid {
        Ok(())
    } else {
        Err(t!("agent-cli-session-id").to_owned())
    }
}

fn pending_hint(chat: &AgentChat, row: usize) -> String {
    let detail = match &chat.messages[row].role {
        Role::Tool(tool) => tool.detail(),
        _ => String::new(),
    };
    t!(
        "agent-cli-session-pending",
        operation = detail.chars().take(240).collect::<String>()
    )
}

impl Journal {
    pub(super) fn open(
        state: Option<&Path>,
        project: &Path,
        root: &Path,
        resume: Option<&str>,
    ) -> Result<Self, String> {
        let directory = directory(state, project, root)?;
        if let Some(id) = resume {
            validate_id(id)?;
            let path = directory.join(format!("{id}.jsonl"));
            match fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.is_file() => {}
                Ok(_) => return Err(t!("agent-cli-session-id").to_owned()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Err(t!("agent-cli-session-missing", id = id));
                }
                Err(error) => return Err(store_error(error)),
            }
        }
        checkpoint::private_dir(&directory).map_err(store_error)?;
        let id = resume.map_or_else(sessions::new_id, str::to_owned);
        let mut options = OpenOptions::new();
        options.create(true).truncate(false).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let lease = options
            .open(directory.join(format!(".{id}.lease")))
            .map_err(store_error)?;
        lease.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => t!("agent-cli-session-busy", id = id.as_str()),
            fs::TryLockError::Error(error) => store_error(error),
        })?;
        let mut chat = AgentChat::saved_chat(directory, id.clone());
        if resume.is_some() {
            chat.load(&id).map_err(store_error)?;
        }
        Ok(Self {
            id,
            _lease: lease,
            state: Mutex::new(State { chat, error: None }),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn title(&self) -> String {
        self.state().chat.title()
    }

    pub(super) fn store(&self) -> checkpoint::Store {
        self.state().chat.object_store().expect("saved CLI chat")
    }

    pub(super) fn goal(&self) -> Option<AgentGoalProgress> {
        self.state().chat.goal.clone()
    }

    pub(super) fn manage_goal(&self, request: &goals::Request) -> Result<(), String> {
        let mut state = self.state();
        match request {
            goals::Request::Clear => state.chat.goal = None,
            goals::Request::Pause | goals::Request::Budget(_) => {
                let goal = state.chat.goal.as_mut().ok_or(t!("agent-goal-empty"))?;
                match request {
                    goals::Request::Pause => goal.pause(),
                    goals::Request::Budget(budget) => goal.limit(*budget),
                    _ => unreachable!(),
                }
            }
            _ => unreachable!("only mutations are persisted here"),
        }
        state.chat.save(false).map_err(store_error)
    }

    pub(super) fn retry_prompt(&self, outcome: Option<&str>) -> Result<String, String> {
        let mut state = self.state();
        let chat = &mut state.chat;
        let recovery = chat
            .recovery
            .as_ref()
            .filter(|_| chat.retry_row().is_some())
            .ok_or(t!("agent-retry-unavailable"))?;
        let prompt = chat.messages[recovery.start - 1].text.preview().to_owned();
        match (recovery.pending, outcome) {
            (Some(row), Some(outcome)) => {
                if let Some(source) = chat.deferred_wire() {
                    chat.install_model_history(source.read(None).map_err(store_error)?);
                }
                chat.resolve_effect(row, outcome)?;
                chat.save(false).map_err(store_error)?;
            }
            (Some(row), None) => return Err(pending_hint(chat, row)),
            (None, Some(_)) => return Err(t!("agent-cli-session-outcome").to_owned()),
            (None, None) => {}
        }
        Ok(prompt)
    }

    /// Reject before adding a prompt or changing the recovery record.
    pub(super) fn ensure_text_history(&self) -> Result<(), String> {
        let mut state = self.state();
        let chat = &mut state.chat;
        if let Some(source) = chat.deferred_wire() {
            chat.install_model_history(source.read(None).map_err(store_error)?);
        }
        if chat.has_model_images() {
            return Err(t!("agent-image-history-unsupported").to_owned());
        }
        Ok(())
    }

    pub(super) fn recorded_tools(&self) -> Vec<String> {
        self.state()
            .chat
            .recovery
            .as_ref()
            .map_or_else(Vec::new, |recovery| recovery.tools.clone())
    }

    pub(super) fn review_request(
        &self,
        target: review::Target,
        git_path: Option<String>,
        retry: bool,
    ) -> review::Request {
        review::Request::from_chat(target, &self.state().chat, git_path, retry, None)
    }

    pub(super) fn recovering_goal(&self) -> bool {
        let state = self.state();
        state.chat.retry_row().is_some()
            && state.chat.recovery.as_ref().is_some_and(|recovery| {
                recovery
                    .tools
                    .iter()
                    .any(|tool| tool == goals::builtin::TOOL)
            })
    }

    pub(super) fn recovering_hook(&self) -> bool {
        self.state()
            .chat
            .recovery
            .as_ref()
            .is_some_and(|recovery| recovery.hooks.after_ready)
    }

    pub(super) fn recorded_search(&self) -> Option<web_search::Request> {
        self.state().chat.recovery.as_ref()?.web.clone()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "Persist the selected tools, hooks and goal with the turn"
    )]
    pub(super) fn prepare(
        &self,
        typed: &str,
        model_input: &str,
        system: &str,
        tools: &[ToolDef],
        retry: bool,
        goal: Option<&AgentGoalProgress>,
        configured_hooks: hooks::Plan,
        web: Option<web_search::Request>,
    ) -> Result<Turn, String> {
        let mut state = self.state();
        let chat = &mut state.chat;
        if let Some(row) = chat.recovery.as_ref().and_then(|recovery| recovery.pending) {
            return Err(pending_hint(chat, row));
        }
        if let Some(source) = chat.deferred_wire() {
            chat.install_model_history(source.read(None).map_err(store_error)?);
        }
        if !retry {
            chat.record_prompt(false);
            chat.wire.push(ChatMessage::new("user", model_input));
            chat.messages.push(Message {
                role: Role::User,
                text: typed.into(),
            });
        }
        let (_, cancel) = chat.begin();
        let mut receipts = Vec::new();
        let (system, hooks) = if retry {
            receipts = chat.receipts();
            let recovery = chat
                .recovery
                .as_mut()
                .ok_or(t!("agent-retry-unavailable"))?;
            chat.turn_start = recovery.start;
            recovery.begin_retry();
            (recovery.system.as_str(), recovery.hooks.clone())
        } else {
            let mut recovery = recovery::Recovery::new(chat.turn_start, system.to_owned(), tools);
            recovery.hooks = configured_hooks.clone();
            recovery.web = web;
            chat.recovery = Some(recovery);
            (system, configured_hooks)
        };
        if let Some(goal) = goal {
            chat.goal = Some(goal.clone());
        }
        let mut history = vec![ChatMessage::new("system", system)];
        history.extend_from_slice(&chat.wire);
        chat.save(false).map_err(store_error)?;
        Ok(Turn {
            history,
            receipts,
            hooks,
            cancel,
        })
    }

    pub(super) fn update(&self, event: AgentEvent) {
        let mut state = self.state();
        if state.error.is_some() {
            return;
        }
        let event = match event {
            AgentEvent::Notice(text) => AgentEvent::Failed(text),
            event => event,
        };
        let save = event.saves_chat();
        state.chat.update(event);
        if save && let Err(error) = state.chat.save(false) {
            state.stop(error);
        }
    }

    pub(super) fn authorize(&self, request: &ApprovalRequest, automatic: bool) -> Decision {
        let mut state = self.state();
        if let Some(error) = &state.error {
            return Decision::Error(error.clone());
        }
        if automatic
            && let Some(Message {
                role: Role::Tool(activity),
                ..
            }) = state.chat.running_tool(&request.call_id)
        {
            activity.history.approved_automatically = true;
            activity.history.model_approved = request.model_approved();
        }
        match state
            .chat
            .authorize_effect(&request.call_id, &request.tool, false)
        {
            Ok(()) => Decision::Allow,
            Err(error) => Decision::Error(state.stop(error)),
        }
    }

    pub(super) fn finish(&self) -> Result<(), String> {
        self.state().error.clone().map_or(Ok(()), Err)
    }
}

impl State {
    fn stop(&mut self, error: io::Error) -> String {
        if let Some((_, cancel)) = &self.chat.running {
            cancel.cancel();
        }
        let error = store_error(error);
        self.error = Some(error.clone());
        error
    }
}
