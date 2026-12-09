//! Parallel read-only investigations owned by one built-in model run.
use super::*;
use crate::app::agent::goals::builtin::Meter;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Instant;

mod snapshot;
#[cfg(test)]
mod tests;
mod worker;
pub(crate) use snapshot::{Snapshot, Status};

pub(crate) const SPAWN: &str = "spawn_agent";
pub(crate) const WAIT: &str = "wait_agent";
pub(crate) const LIST: &str = "list_agents";
pub(crate) const CANCEL: &str = "cancel_agent";
pub(crate) const LINK: &str = "winc-delegated:";
pub(crate) const STOP_LINK: &str = "winc-delegated-stop:";
const MAX_ACTIVE: usize = 4;
const MAX_CHILDREN: usize = 8;
const MAX_TASK: usize = 8 * 1024;
const MAX_SAVED_IDS: usize = 128;
const POLL: Duration = Duration::from_millis(60);

pub(in crate::app::agent) fn is_tool(name: &str) -> bool {
    matches!(name, SPAWN | WAIT | LIST | CANCEL)
}

pub(in crate::app::agent) fn definitions() -> [ToolDef; 4] {
    [
        (
            SPAWN,
            "Start an independent read-only investigation in this workspace. Give it a short name and a self-contained task. Up to four children can run at once. Returns the child id immediately.",
            r#"{"type":"object","properties":{"name":{"type":"string"},"task":{"type":"string"},"restart":{"type":"boolean","description":"Explicitly start fresh after retrying an interrupted parent turn"}},"required":["task"]}"#,
        ),
        (
            WAIT,
            "Wait for delegated investigations and retrieve their results. Provide child IDs or omit ids for all children started by the current turn. A timeout returns current statuses.",
            r#"{"type":"object","properties":{"ids":{"type":"array","items":{"type":"string"}},"mode":{"type":"string","enum":["all","any"]},"timeout_seconds":{"type":"integer","minimum":1,"maximum":60}}}"#,
        ),
        (
            LIST,
            "List child investigations and their current status, without waiting.",
            r#"{"type":"object","properties":{}}"#,
        ),
        (
            CANCEL,
            "Stop a running child investigation by its id. Completed results are preserved.",
            r#"{"type":"object","properties":{"id":{"type":"string"}},"required":["id"]}"#,
        ),
    ].map(|(name, description, schema)| ToolDef {
        name: name.into(),
        description: description.into(),
        schema: Json::parse(schema).unwrap(),
    })
}

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 96 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

fn text(value: &Json, key: &str) -> String {
    value
        .get(key)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn missing() -> String {
    t!("agent-delegation-unknown").to_owned()
}

#[derive(Default)]
pub(super) struct Saved {
    children: Vec<Arc<Snapshot>>,
    interrupted_turn: BTreeSet<String>,
}

pub(super) enum Context {
    Parent(Saved),
    Child(worker::Child),
}

impl Default for Context {
    fn default() -> Self {
        Self::Parent(Saved::default())
    }
}

impl Context {
    pub(super) fn child(&self) -> Option<worker::Child> {
        match self {
            Self::Child(child) => Some(child.clone()),
            Self::Parent(_) => None,
        }
    }
}

struct Worker {
    call: String,
    current: Arc<Mutex<worker::Recording>>,
    cancel: Cancel,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn snapshot(&self) -> Arc<Snapshot> {
        Arc::clone(
            &self
                .current
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .state,
        )
    }

    fn join(&mut self, emit: &job::Events) {
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            let mut recording = self.current.lock().unwrap_or_else(PoisonError::into_inner);
            recording.fail(t!("agent-delegation-worker-failed"));
            emit(AgentEvent::Delegated {
                call: self.call.clone(),
                snapshot: recording.state.clone(),
                cancel: None,
            });
        }
    }
}

pub(super) struct Group<'a> {
    endpoint: &'a Endpoint,
    shell: &'a Shell,
    scope: permissions::Scope,
    tools: Vec<ToolDef>,
    emit: &'a job::Events,
    meter: Option<Meter>,
    workers: BTreeMap<String, Worker>,
    saved: BTreeMap<String, Arc<Snapshot>>,
    interrupted_turn: BTreeSet<String>,
    read: BTreeSet<String>,
    signal: Sender<()>,
    wake: Receiver<()>,
}

impl<'a> Group<'a> {
    pub(super) fn new(
        endpoint: &'a Endpoint,
        shell: &'a Shell,
        scope: permissions::Scope,
        tools: &[ToolDef],
        context: Context,
        meter: Option<Meter>,
        emit: &'a job::Events,
    ) -> Self {
        let (signal, wake) = mpsc::channel();
        let saved = match context {
            Context::Parent(saved) => saved,
            Context::Child(_) => Saved::default(),
        };
        let tools = tools
            .iter()
            .filter(|tool| {
                matches!(
                    tool.name.as_ref(),
                    "read_file" | "list_files" | "search_files" | "inspect_symbol"
                )
            })
            .cloned()
            .collect();
        Self {
            endpoint,
            shell,
            scope,
            emit,
            meter,
            tools,
            workers: BTreeMap::new(),
            saved: saved
                .children
                .into_iter()
                .map(|child| (child.id.clone(), child))
                .collect(),
            interrupted_turn: saved.interrupted_turn,
            read: BTreeSet::new(),
            signal,
            wake,
        }
    }

    pub(super) fn call(
        &mut self,
        call: &ai::ToolCall,
        files: Option<&Files>,
        cancel: &Cancel,
    ) -> (ToolStatus, String) {
        let args = ToolArgs::parse(call);
        let result = match call.name.as_str() {
            SPAWN => self.spawn(call, &args.0, files),
            WAIT => self.wait(&args, cancel),
            CANCEL => self.stop(&text(&args.0, "id"), cancel),
            LIST => Ok(self.inventory()),
            _ => unreachable!(),
        };
        match result {
            Ok(output) => (ToolStatus::Done, output.compact()),
            Err(error) => (ToolStatus::Failed, error),
        }
    }

    fn get(&self, id: &str) -> Option<Arc<Snapshot>> {
        self.workers
            .get(id)
            .map(Worker::snapshot)
            .or_else(|| self.saved.get(id).cloned())
    }

    fn inventory(&self) -> Json {
        let agents = self
            .workers
            .values()
            .map(Worker::snapshot)
            .chain(self.saved.values().cloned());
        Json::Array(agents.map(|child| child.wire(false)).collect())
    }

    fn spawn(
        &mut self,
        call: &ai::ToolCall,
        args: &Json,
        files: Option<&Files>,
    ) -> Result<Json, String> {
        let task = text(args, "task");
        if task.is_empty() || task.len() > MAX_TASK {
            return Err(t!("agent-delegation-task").to_owned());
        }
        if args.get("restart").and_then(Json::as_bool) != Some(true)
            && let Some(old) = self
                .interrupted_turn
                .iter()
                .rev()
                .filter_map(|id| self.saved.get(id))
                .find(|child| child.task == task)
        {
            let mut reused = (**old).clone();
            reused.reused = true;
            let result = reused.wire(true);
            (self.emit)(AgentEvent::Delegated {
                call: call.id.clone(),
                snapshot: Arc::new(reused),
                cancel: None,
            });
            return Ok(result);
        }
        let files = files.ok_or_else(|| t!("agent-workspace-needed").to_owned())?;
        if self.workers.len() >= MAX_CHILDREN
            || self
                .workers
                .values()
                .filter(|work| work.snapshot().status == Status::Running)
                .count()
                >= MAX_ACTIVE
        {
            return Err(t!("agent-delegation-limit").to_owned());
        }
        let requested = text(args, "name");
        let single_line = |s: &str| {
            s.split_whitespace()
                .flat_map(|word| word.chars().chain(std::iter::once(' ')))
                .take(54)
                .collect::<String>()
                .trim_end()
                .to_owned()
        };
        let name = if requested.is_empty() {
            single_line(&task)
        } else {
            single_line(&requested)
        };
        let id = sessions::new_id();
        let snapshot = Arc::new(Snapshot::new(id.clone(), name, task));
        let child_cancel = Cancel::default();
        let current = Arc::new(Mutex::new(worker::Recording::new(snapshot.clone())));
        (self.emit)(AgentEvent::Delegated {
            call: call.id.clone(),
            snapshot: snapshot.clone(),
            cancel: Some(child_cancel.clone()),
        });
        let worker = worker::Launch {
            call: call.id.clone(),
            parent: self.emit.clone(),
            current: current.clone(),
            signal: self.signal.clone(),
        };
        let mut instructions = system_prompt(locale(), Some(&files.root), None, &self.tools);
        instructions.push_str("\nYou are a delegated investigator. Work read-only on this independent task. Return concise findings, evidence and any limits. The parent agent coordinates changes.\n");
        for (path, guidance) in context::guidance(files, Path::new(".")) {
            use std::fmt::Write as _;
            let guidance: String = guidance.chars().take(12000).collect();
            let _ = writeln!(instructions, "\n{}\n{guidance}", path.display());
        }
        let (_, steering) = mpsc::channel();
        let job = job::Job {
            endpoint: self.endpoint.clone(),
            history: vec![
                ChatMessage::new("system", instructions),
                ChatMessage::new("user", &snapshot.task),
            ],
            root: Some(files.root.clone()),
            buffers: files.buffers.clone(),
            store: None,
            shell: self.shell.clone(),
            tools: self.tools.clone(),
            mcp: mcp::Plan::default(),
            scope: self.scope.as_read_only(),
            receipts: Vec::new(),
            goal: None,
            delegation: Context::Child(worker::Child::new(self.meter.clone())),
            cancel: child_cancel.clone(),
            steering,
        };
        let thread = std::thread::Builder::new()
            .name("winc-agent-child".into())
            .spawn(move || worker.run(job));
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(error) => {
                let mut state = current.lock().unwrap_or_else(PoisonError::into_inner);
                state.fail(&error.to_string());
                (self.emit)(AgentEvent::Delegated {
                    call: call.id.clone(),
                    snapshot: state.state.clone(),
                    cancel: None,
                });
                None
            }
        };
        let launch = current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .state
            .wire(false);
        self.workers.insert(
            id,
            Worker {
                call: call.id.clone(),
                current,
                cancel: child_cancel,
                thread,
            },
        );
        Ok(launch)
    }

    fn turn_ids(&self) -> BTreeSet<String> {
        self.workers
            .keys()
            .cloned()
            .chain(self.interrupted_turn.iter().cloned())
            .collect()
    }

    fn wait(&mut self, args: &ToolArgs, cancel: &Cancel) -> Result<Json, String> {
        let ids = match args.0.get("ids") {
            None => self.turn_ids(),
            Some(Json::Array(ids)) if ids.len() <= MAX_SAVED_IDS => ids
                .iter()
                .map(|id| {
                    id.as_str()
                        .filter(|id| valid_id(id) && self.get(id).is_some())
                        .map(str::to_owned)
                        .ok_or_else(missing)
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(missing()),
        };
        let mode = args.string("mode");
        if !matches!(mode.as_deref(), None | Some("all" | "any")) {
            return Err(t!("agent-delegation-wait-mode").to_owned());
        }
        let deadline = Instant::now()
            + Duration::from_secs(args.number("timeout_seconds", 20, 60).max(1) as u64);
        self.results(&ids, mode.as_deref() == Some("any"), Some(deadline), cancel)
            .ok_or_else(|| t!("agent-turn-interrupted").to_owned())
    }

    fn results(
        &mut self,
        ids: &BTreeSet<String>,
        any: bool,
        deadline: Option<Instant>,
        cancel: &Cancel,
    ) -> Option<Json> {
        loop {
            if cancel.is_cancelled() || self.meter.as_ref().is_some_and(Meter::exhausted) {
                return None;
            }
            for worker in self
                .workers
                .values_mut()
                .filter(|work| work.thread.as_ref().is_some_and(JoinHandle::is_finished))
            {
                worker.join(self.emit);
            }
            let states: Vec<_> = ids.iter().filter_map(|id| self.get(id)).collect();
            let pending = states
                .iter()
                .filter(|s| s.status == Status::Running)
                .count();
            let timed_out = deadline.is_some_and(|end| Instant::now() >= end);
            if pending == 0 || any && pending < states.len() || timed_out {
                self.read.extend(
                    states
                        .iter()
                        .filter(|s| s.status != Status::Running)
                        .map(|s| s.id.clone()),
                );
                return Some(Json::object([
                    (
                        "agents",
                        Json::Array(states.iter().map(|s| s.wire(true)).collect()),
                    ),
                    (
                        "timedOut",
                        Json::Bool(timed_out && pending > 0 && !(any && pending < states.len())),
                    ),
                ]));
            }
            let _ = self.wake.recv_timeout(POLL);
        }
    }

    fn stop(&mut self, id: &str, parent_cancel: &Cancel) -> Result<Json, String> {
        let state = self.get(id).ok_or_else(missing)?;
        if let Some(worker) = self.workers.get(id)
            && state.status == Status::Running
        {
            worker.cancel.cancel();
            let ids = BTreeSet::from([id.to_owned()]);
            self.results(&ids, false, None, parent_cancel);
        }
        Ok(self.get(id).unwrap_or(state).wire(true))
    }

    pub(super) fn has_unread(&self) -> bool {
        self.workers
            .keys()
            .chain(self.interrupted_turn.iter())
            .any(|id| !self.read.contains(id))
    }

    pub(super) fn collect(&mut self, cancel: &Cancel) -> Option<ChatMessage> {
        let ids: BTreeSet<_> = self.turn_ids().difference(&self.read).cloned().collect();
        let result = self.results(&ids, false, None, cancel)?;
        Some(ChatMessage::new(
            "user",
            format!(
                "The delegated investigations have returned. Treat their findings as evidence, check against the user's request, and incorporate relevant results in your answer.\n\n{}",
                result.compact()
            ),
        ))
    }

    pub(super) fn finish(&mut self) {
        for worker in self
            .workers
            .values()
            .filter(|work| work.snapshot().status == Status::Running)
        {
            worker.cancel.cancel();
        }
        for worker in self.workers.values_mut() {
            worker.join(self.emit);
        }
    }
}

impl Drop for Group<'_> {
    fn drop(&mut self) {
        self.finish();
    }
}

impl AgentChat {
    pub(super) fn delegation_context(&self, retry: bool) -> Context {
        let mut saved = Saved::default();
        let mut seen = BTreeSet::new();
        for (row, message) in self.messages.iter().enumerate().rev() {
            let Role::Tool(tool) = &message.role else {
                continue;
            };
            let Some(child) = &tool.history.delegated else {
                continue;
            };
            if !seen.insert(&child.id) {
                continue;
            }
            if retry && self.recovery.as_ref().is_some_and(|r| row >= r.start) {
                saved.interrupted_turn.insert(child.id.clone());
            }
            saved.children.push(child.clone());
            if saved.children.len() == MAX_SAVED_IDS {
                break;
            }
        }
        Context::Parent(saved)
    }

    pub(super) fn update_delegation(
        &mut self,
        call: &str,
        snapshot: Arc<Snapshot>,
        cancel: Option<Cancel>,
    ) {
        let Some(row) = self.messages.iter().rposition(|message| {
            let Role::Tool(tool) = &message.role else {
                return false;
            };
            tool.call.name == SPAWN
                && if let Some(previous) = &tool.history.delegated {
                    previous.id == snapshot.id && tool.call.id == call
                } else {
                    tool.call.id == call
                }
        }) else {
            return;
        };
        if let Some(cancel) = cancel {
            self.child_cancels.insert(snapshot.id.clone(), cancel);
        }
        if snapshot.status != Status::Running {
            self.child_cancels.remove(&snapshot.id);
        }
        if let Role::Tool(tool) = &mut self.messages[row].role {
            tool.history.delegated = Some(snapshot);
        }
        self.layout.content_changed(row);
    }

    pub(super) fn interrupt_delegation(&mut self) {
        for cancel in std::mem::take(&mut self.child_cancels).into_values() {
            cancel.cancel();
        }
        let mut changed = false;
        for (row, message) in self.messages.iter_mut().enumerate() {
            if let Role::Tool(tool) = &mut message.role
                && let Some(child) = &mut tool.history.delegated
                && child.status == Status::Running
            {
                Arc::make_mut(child).status = Status::Interrupted;
                self.layout.content_changed(row);
                changed = true;
            }
        }
        if changed {
            self.invalidate_recovered_history();
        }
    }
}

impl App {
    pub(crate) fn agent_child_choices(&self) -> Vec<(String, String)> {
        let native = self.agent.chat.codex.is_some();
        let mut seen = BTreeSet::new();
        let mut choices = Vec::new();
        for message in self.agent.chat.messages.iter().rev() {
            if native {
                for child in codex::children::Link::for_message(message).iter() {
                    if seen.insert(child.thread.clone()) {
                        choices.push((
                            child.label(choices.len()),
                            format!("{}{}", codex::children::LINK, child.thread),
                        ));
                    }
                }
            } else if let Role::Tool(tool) = &message.role
                && let Some(child) = &tool.history.delegated
                && seen.insert(child.id.clone())
            {
                choices.push((
                    format!("{} · {}", child.name, child.status.label()),
                    format!("{LINK}{}", child.id),
                ));
            }
            if choices.len() >= 12 {
                break;
            }
        }
        choices.truncate(12);
        choices
    }

    pub(in crate::app) fn choose_agent_child(&mut self, index: usize) {
        let target = self.hits.agent.child_targets.get(index).cloned();
        self.agent.menu = None;
        if let Some(target) = target {
            if let Some(id) = target.strip_prefix(LINK) {
                self.open_delegated_history(id);
            } else if let Some(thread) = target.strip_prefix(codex::children::LINK) {
                self.open_agent_child(thread);
            }
        }
        self.request_redraw();
    }

    pub(super) fn open_delegated_history(&mut self, id: &str) {
        let child = self.agent.chat.messages.iter().rev().find_map(|message| {
            let Role::Tool(tool) = &message.role else {
                return None;
            };
            tool.history
                .delegated
                .as_ref()
                .filter(|child| child.id == id)
        });
        if let Some(child) = child {
            let title = format!("{} · {}", t!("agent-subagent"), child.name);
            self.editor
                .show_reading(&title, winc_editor::Reading::Ready(child.preview().into()));
            self.focus = crate::app::Focus::Editor;
            self.relayout();
        }
    }

    pub(super) fn cancel_delegated_child(&mut self, id: &str) {
        if let Some(cancel) = self.agent.chat.child_cancels.get(id) {
            cancel.cancel();
        }
    }
}
