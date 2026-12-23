//! Parallel investigations and isolated edits owned by one model run.
use super::*;
use crate::app::agent::goals::builtin::Meter;
use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Instant;

mod checklist;
mod intent;
mod schedule;
pub(super) use intent::{Schedule, forbids_children};
mod snapshot;
#[cfg(test)]
mod tests;
mod worker;
mod workspace;
pub(crate) use snapshot::{Snapshot, Status};

pub(crate) const SPAWN: &str = "spawn_agent";
pub(crate) const WAIT: &str = "wait_agent";
pub(crate) const LIST: &str = "list_agents";
pub(crate) const CANCEL: &str = "cancel_agent";
pub(crate) const SEND: &str = "send_agent_message";
pub(crate) const LINK: &str = "winc-delegated:";
pub(crate) const STOP_LINK: &str = "winc-delegated-stop:";
pub(crate) const GUIDE_LINK: &str = "winc-delegated-guide:";
pub(crate) const DIFF_LINK: &str = "winc-delegated-diff:";
pub(crate) const APPLY_LINK: &str = "winc-delegated-apply:";
const MAX_CHILDREN: usize = 8;
const MAX_TASK: usize = 8 * 1024;
const MAX_PENDING_NOTES: usize = 16;
const MAX_SAVED_IDS: usize = 128;
const POLL: Duration = Duration::from_millis(60);

const REPORT: &str = "Child task evidence (internal):\n";

pub(super) fn is_report(message: &ChatMessage) -> bool {
    message.role == "user" && message.content.starts_with(REPORT)
}

pub(in crate::app::agent) fn is_tool(name: &str) -> bool {
    matches!(name, SPAWN | WAIT | LIST | CANCEL | SEND)
}

pub(in crate::app::agent) fn definitions() -> [ToolDef; 5] {
    [
        (
            SPAWN,
            "Start an independent child task. Give it a short name and a self-contained task. The default is read-only.",
            r#"{"type":"object","properties":{"name":{"type":"string"},"task":{"type":"string"},"depends_on":{"type":"array","items":{"type":"string"},"description":"IDs of already launched children whose successful results are needed for this task."},"restart":{"type":"boolean","description":"Explicitly start fresh after retrying an interrupted parent turn"}},"required":["task"]}"#,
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
        (
            SEND,
            "Queue follow-up guidance for a running child investigation. It receives the message at its next model request.",
            r#"{"type":"object","properties":{"id":{"type":"string"},"message":{"type":"string"}},"required":["id","message"]}"#,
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

pub(in crate::app) const BUILTIN_ROLES: [&str; 5] =
    ["default", "explore", "plan", "implement", "review"];

pub(super) type RoleModels = BTreeMap<String, Endpoint>;

pub(super) fn configured_roles(service: Option<winc_config::AiService<'_>>) -> RoleModels {
    let Some(service) = service else {
        return RoleModels::new();
    };
    let Some(provider) = service.provider else {
        return RoleModels::new();
    };
    provider
        .agent_roles
        .iter()
        .filter_map(|(role, model)| {
            let endpoint = Endpoint::from_service(service.for_model(model)?)?;
            Some((role.clone(), endpoint))
        })
        .collect()
}

#[derive(Debug, Clone)]
pub(crate) struct Control {
    cancel: Cancel,
    notes: Arc<Mutex<Option<VecDeque<String>>>>,
}

impl Control {
    fn new() -> Self {
        Self {
            cancel: Cancel::default(),
            notes: Arc::new(Mutex::new(Some(VecDeque::new()))),
        }
    }

    pub(super) fn stop(&self) {
        self.cancel.cancel();
    }

    fn send(&self, message: &str) -> Result<(), String> {
        let message = message.trim();
        if message.is_empty() || message.len() > MAX_TASK {
            return Err(t!("agent-delegation-note-size").to_owned());
        }
        let mut queue = self.notes.lock().unwrap_or_else(PoisonError::into_inner);
        let notes = queue
            .as_mut()
            .filter(|_| !self.cancel.is_cancelled())
            .ok_or_else(|| t!("agent-delegation-finished").to_owned())?;
        if notes.len() == MAX_PENDING_NOTES {
            return Err(t!("agent-delegation-note-queue").to_owned());
        }
        notes.push_back(message.to_owned());
        Ok(())
    }

    pub(super) fn next_note(&self) -> Option<String> {
        self.notes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()?
            .pop_front()
    }

    pub(super) fn finish(&self) -> VecDeque<String> {
        self.notes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or_default()
    }
}

#[derive(Default)]
pub(super) struct Saved {
    schedule: Schedule,
    children: Vec<Arc<Snapshot>>,
    interrupted_turn: BTreeSet<String>,
    roles: RoleModels,
    memory: String,
    worktrees: Option<workspace::Settings>,
}

pub(super) enum Context {
    Parent(Box<Saved>),
    Child(worker::Child),
}

impl Default for Context {
    fn default() -> Self {
        Self::Parent(Box::default())
    }
}

impl Context {
    pub(super) fn with_schedule(mut self, schedule: Schedule) -> Self {
        if let Self::Parent(saved) = &mut self {
            saved.schedule = schedule;
        }
        self
    }

    pub(super) fn with_roles(mut self, roles: RoleModels) -> Self {
        if let Self::Parent(saved) = &mut self {
            saved.roles = roles;
        }
        self
    }

    pub(super) fn with_memory(mut self, memory: String) -> Self {
        if let Self::Parent(saved) = &mut self {
            saved.memory = memory;
        }
        self
    }

    pub(super) fn with_worktrees(mut self, app: &App) -> Self {
        if let Self::Parent(saved) = &mut self {
            saved.worktrees = workspace::Settings::from_app(app);
        }
        self
    }

    pub(super) fn describe_tools(&self, tools: &mut [ToolDef], scope: permissions::Scope) {
        let supports_writes = tools.iter().any(|tool| workspace::mutates(&tool.name));
        if let Self::Parent(saved) = self
            && let Some(tool) = tools.iter_mut().find(|tool| tool.name == SPAWN)
            && let Json::Object(schema) = &mut tool.schema
            && let Some(Json::Object(properties)) = schema.get_mut("properties")
        {
            tool.description = format!(
                "Start one independent child with a short name and self-contained task. Read-only by default. Up to {} simultaneous children and {MAX_CHILDREN} total. Start independent work together. Use depends_on for prerequisites from previous launches.",
                saved.schedule.options.parallel()
            ).into();
            {
                let choices = BUILTIN_ROLES
                    .into_iter()
                    .chain(
                        saved
                            .roles
                            .keys()
                            .map(String::as_str)
                            .filter(|name| !BUILTIN_ROLES.contains(name)),
                    )
                    .map(|name| Json::String(name.to_owned()))
                    .collect();
                properties.insert(
                    "role".into(),
                    Json::object([
                        ("type", Json::String("string".into())),
                        (
                            "description",
                            Json::String(
                                "Choose the matching configured role for the task. Omit to use the default child model.".into(),
                            ),
                        ),
                        ("enum", Json::Array(choices)),
                    ]),
                );
            }
            if saved.worktrees.is_some() && supports_writes && !scope.read_only() {
                properties.insert("workspace".into(), workspace::parameter());
            }
        }
    }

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
    control: Control,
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
                control: None,
            });
        }
    }
}

pub(super) struct Group<'a> {
    pub(super) schedule: Schedule,
    endpoint: &'a Endpoint,
    shell: &'a Shell,
    scope: permissions::Scope,
    tools: Vec<ToolDef>,
    emit: &'a job::Events,
    meter: Option<Meter>,
    workers: BTreeMap<String, Worker>,
    saved: BTreeMap<String, Arc<Snapshot>>,
    roles: RoleModels,
    memory: String,
    worktrees: Option<workspace::Settings>,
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
            Context::Parent(saved) => *saved,
            Context::Child(_) => Saved::default(),
        };
        let supports_writes = tools.iter().any(|tool| workspace::mutates(&tool.name));
        let tools = tools
            .iter()
            .filter(|tool| {
                matches!(
                    tool.name.as_ref(),
                    "read_file"
                        | "list_files"
                        | "search_files"
                        | "inspect_symbol"
                        | "write_file"
                        | "edit_file"
                        | "run_command"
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
            schedule: saved.schedule,
            roles: saved.roles,
            memory: saved.memory,
            worktrees: saved.worktrees.filter(|_| supports_writes),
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
        ask: &impl Fn(ApprovalRequest) -> Decision,
    ) -> (ToolStatus, String) {
        let args = ToolArgs::parse(call);
        let result = match call.name.as_str() {
            SPAWN => {
                return match self.spawn(call, &args.0, files, cancel, ask) {
                    Ok(output) => (ToolStatus::Done, output.compact()),
                    Err(error) => (error.status, error.text),
                };
            }
            WAIT => self.wait(&args, cancel),
            CANCEL => self.stop(&text(&args.0, "id"), cancel),
            SEND => self.send(&text(&args.0, "id"), &text(&args.0, "message")),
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
        cancel: &Cancel,
        ask: &impl Fn(ApprovalRequest) -> Decision,
    ) -> Result<Json, workspace::SpawnError> {
        let writable = workspace::requested(args, self.scope, self.worktrees.as_ref())?.is_some();
        let task = text(args, "task");
        if task.is_empty() || task.len() > MAX_TASK {
            return Err(t!("agent-delegation-task").to_owned().into());
        }
        let role = args
            .get("role")
            .and_then(Json::as_str)
            .map(str::trim)
            .filter(|r| !r.is_empty());
        if let Some(role) = role
            && !BUILTIN_ROLES.contains(&role)
            && !self.roles.contains_key(role)
        {
            return Err(t!("agent-delegation-role-unavailable").to_owned().into());
        }
        let mut endpoint = role
            .and_then(|name| self.roles.get(name))
            .or_else(|| self.roles.get("default"))
            .unwrap_or(self.endpoint)
            .clone();
        endpoint.api_key.clone_from(&self.endpoint.api_key);
        let evidence = self.prerequisites(args, cancel)?;
        if args.get("restart").and_then(Json::as_bool) != Some(true)
            && let Some(old) =
                self.interrupted_turn
                    .iter()
                    .rev()
                    .filter_map(|id| self.saved.get(id))
                    .find(|child| {
                        child.task == task
                            && child.workspace.is_some() == writable
                            && child.workspace.as_ref().is_none_or(|work| {
                                files.is_some_and(|files| files.root == work.origin)
                            })
                            && child.role.as_deref() == role
                            && child
                                .model
                                .as_deref()
                                .is_none_or(|model| model == endpoint.model)
                    })
        {
            let mut reused = (**old).clone();
            reused.reused = true;
            let result = reused.wire(true);
            (self.emit)(AgentEvent::Delegated {
                call: call.id.clone(),
                snapshot: Arc::new(reused),
                control: None,
            });
            return Ok(result);
        }
        let files = files.ok_or_else(|| t!("agent-workspace-needed").to_owned())?;
        if self.workers.len() >= MAX_CHILDREN {
            return Err(t!("agent-delegation-limit").to_owned().into());
        }
        self.await_slot(cancel)?;
        let worktrees = self.worktrees.as_ref().filter(|_| writable);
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
        let mut snapshot = Snapshot::new(id.clone(), name, task);
        snapshot.role = role.map(str::to_owned);
        snapshot.model = Some(endpoint.model.clone());
        if let Some(worktrees) = worktrees {
            let workspace = worktrees.plan(&files.root, &id)?;
            workspace.confirm(call, &snapshot, ask, cancel)?;
            snapshot.workspace = Some(workspace);
        }
        let snapshot = Arc::new(snapshot);
        let control = Control::new();
        let current = Arc::new(Mutex::new(worker::Recording::new(snapshot.clone())));
        (self.emit)(AgentEvent::Delegated {
            call: call.id.clone(),
            snapshot: snapshot.clone(),
            control: Some(control.clone()),
        });
        let worker = worker::Launch {
            call: call.id.clone(),
            parent: self.emit.clone(),
            current: current.clone(),
            signal: self.signal.clone(),
        };
        let writable = worktrees.zip(snapshot.workspace.as_ref());
        let prepared = writable
            .map(|(settings, workspace)| settings.prepare(workspace, self.shell, &control.cancel))
            .transpose();
        let isolated = match prepared {
            Ok(isolated) => isolated,
            Err(error) => {
                worker.fail(&error);
                return Err(error.into());
            }
        };
        let files = isolated.as_ref().map_or(files, |(files, _)| files);
        let tools = self
            .tools
            .iter()
            .filter(|tool| isolated.is_some() || !workspace::mutates(&tool.name))
            .cloned()
            .collect::<Vec<_>>();
        let mut instructions =
            workspace::instructions(files, &tools, &self.memory, isolated.is_some());
        if let Some(role) = role {
            instructions.push_str(match role {
                "explore" => "\nLocate relevant entry points and trace data flow. Cite files and lines.",
                "plan" => "\nPropose concrete steps, dependencies, risks and acceptance checks.",
                "implement" => "\nImplement only the assigned scope if writable. Otherwise return precise edit instructions.",
                "review" => "\nPrioritize actionable defects. Include file locations, triggering conditions and evidence.",
                _ => "",
            });
        }
        let mut history = vec![
            ChatMessage::new("system", instructions),
            ChatMessage::new("user", &snapshot.task),
        ];
        if let Some(evidence) = evidence {
            history.push(evidence);
        }
        let scope = if isolated.is_some() {
            permissions::Scope::new(AgentPermission::WorkspaceWrite, false)
        } else {
            self.scope.as_read_only()
        };
        let (_, steering) = mpsc::channel();
        let job = job::Job {
            endpoint,
            history,
            root: Some(files.root.clone()),
            buffers: files.buffers.clone(),
            store: None,
            shell: self.shell.clone(),
            tools,
            mcp: mcp::Plan::default(),
            scope,
            receipts: Vec::new(),
            hooks: hooks::Plan::default(),
            goal: None,
            delegation: Context::Child(worker::Child::new(
                self.meter.clone(),
                control.clone(),
                self.schedule.options.retries(),
            )),
            cancel: control.cancel.clone(),
            steering,
        };
        let reserved = isolated.map(|(_, reservation)| reservation);
        let thread = std::thread::Builder::new()
            .name("winc-agent-child".into())
            .spawn(move || {
                let _reserved = reserved;
                worker.run(job);
            });
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(error) => {
                let mut state = current.lock().unwrap_or_else(PoisonError::into_inner);
                state.fail(&error.to_string());
                (self.emit)(AgentEvent::Delegated {
                    call: call.id.clone(),
                    snapshot: state.state.clone(),
                    control: None,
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
                control,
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
        self.wait_for(ids, any, deadline, cancel, true)
    }

    fn reap_workers(&mut self) {
        for worker in self
            .workers
            .values_mut()
            .filter(|work| work.thread.as_ref().is_some_and(JoinHandle::is_finished))
        {
            worker.join(self.emit);
        }
    }

    fn wait_for(
        &mut self,
        ids: &BTreeSet<String>,
        any: bool,
        deadline: Option<Instant>,
        cancel: &Cancel,
        mark_read: bool,
    ) -> Option<Json> {
        loop {
            if cancel.is_cancelled() || self.meter.as_ref().is_some_and(Meter::exhausted) {
                return None;
            }
            self.reap_workers();
            let states: Vec<_> = ids.iter().filter_map(|id| self.get(id)).collect();
            let pending = states
                .iter()
                .filter(|s| s.status == Status::Running)
                .count();
            let timed_out = deadline.is_some_and(|end| Instant::now() >= end);
            if pending == 0 || any && pending < states.len() || timed_out {
                if mark_read {
                    self.read.extend(
                        states
                            .iter()
                            .filter(|s| s.status != Status::Running)
                            .map(|s| s.id.clone()),
                    );
                }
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
            worker.control.stop();
            let ids = BTreeSet::from([id.to_owned()]);
            self.results(&ids, false, None, parent_cancel);
        }
        Ok(self.get(id).unwrap_or(state).wire(true))
    }

    fn send(&self, id: &str, message: &str) -> Result<Json, String> {
        let worker = self.workers.get(id).ok_or_else(|| {
            if self.saved.contains_key(id) {
                t!("agent-delegation-finished").to_owned()
            } else {
                missing()
            }
        })?;
        worker.control.send(message)?;
        Ok(Json::object([
            ("id", Json::String(id.into())),
            ("queued", Json::Bool(true)),
        ]))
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
                "{REPORT}The delegated investigations have returned. Treat their findings as evidence, check against the user's request, and incorporate relevant results in your answer.\n\n{}",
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
            worker.control.stop();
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
        Context::Parent(Box::new(saved))
            .with_memory(memory::instructions(self.sessions.directory.as_deref()))
    }

    pub(super) fn update_delegation(
        &mut self,
        call: &str,
        snapshot: Arc<Snapshot>,
        control: Option<Control>,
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
        if let Some(control) = control {
            self.child_controls.insert(snapshot.id.clone(), control);
        }
        if snapshot.status != Status::Running {
            self.child_controls.remove(&snapshot.id);
        }
        if let Role::Tool(tool) = &mut self.messages[row].role {
            tool.history.delegated = Some(snapshot);
        }
        self.layout.content_changed(row);
    }

    pub(super) fn interrupt_delegation(&mut self) {
        for control in std::mem::take(&mut self.child_controls).into_values() {
            control.stop();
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
        let mut seen = BTreeSet::new();
        let mut choices = Vec::new();
        for message in self.agent.chat.messages.iter().rev() {
            if let Role::Tool(tool) = &message.role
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
        if let Some(id) = target
            .as_deref()
            .and_then(|target| target.strip_prefix(LINK))
        {
            self.open_delegated_history(id);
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
            self.set_focus(crate::app::Focus::Editor);
            self.relayout();
        }
    }

    pub(super) fn cancel_delegated_child(&mut self, id: &str) {
        if let Some(control) = self.agent.chat.child_controls.get(id) {
            control.stop();
        }
    }

    pub(super) fn guide_delegated_child(&mut self, id: &str) {
        let Some(child) = self
            .agent
            .chat
            .messages
            .iter()
            .rev()
            .find_map(|message| {
                let Role::Tool(tool) = &message.role else {
                    return None;
                };
                tool.history
                    .delegated
                    .as_ref()
                    .filter(|child| child.id == id)
            })
            .filter(|_| self.agent.chat.child_controls.contains_key(id))
        else {
            return;
        };
        self.open_prompt(
            crate::app::PromptKind::AgentChildGuidance {
                session: self.agent.chat.session_id().to_owned(),
                child: id.to_owned(),
                name: child.name.clone(),
            },
            TextField::default(),
        );
    }

    pub(in crate::app) fn submit_child_guidance(&mut self, session: &str, id: &str, text: &str) {
        let result = if self.agent.chat.session_id() == session {
            self.send_child_guidance(id, text)
        } else {
            Err(missing())
        };
        if let Err(error) = result {
            self.notify(crate::app::NoticeKind::Warning, error);
        }
    }

    pub(super) fn send_child_guidance(&mut self, id: &str, text: &str) -> Result<(), String> {
        let control = self
            .agent
            .chat
            .child_controls
            .get(id)
            .ok_or_else(|| t!("agent-delegation-finished").to_owned())?;
        control.send(text)?;
        self.notify(
            crate::app::NoticeKind::Info,
            t!("agent-delegation-note-queued").to_owned(),
        );
        Ok(())
    }
}
