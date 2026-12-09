//! Codex App Server v2 over local stdio. The CLI owns authentication, MCP servers,
//! model context, and OS permissions. Winc owns the visible transcript and approvals.
use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::ChildStdin;
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;
use winc_editor::shell::AgentProcess;
mod account;
pub(super) use account::Mode as AccountMode;
pub(super) mod children;
pub(super) mod goal;
mod legacy;
pub(super) use legacy::LegacyFork;
mod mcp;
mod retry;
pub(super) use retry::{NativeRecovery, Submission, Tip, Tracking};
mod rollout;
mod turn_policy;
pub(crate) use turn_policy::APPROVAL_REVIEW;
use turn_policy::sandbox_policy;

#[derive(Clone, Debug, Default)]
pub(super) struct Session {
    pub(super) thread: Option<String>,
    pub(super) fork: bool,
    /// The last completed turn to include in a historical fork.
    pub(super) through: Option<String>,
    /// Recorded history after that boundary, for steering or older Winc chats.
    pub(super) replay: Vec<Json>,
    pub(super) legacy: Option<LegacyFork>,
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
}

/// Model and specific effort values reported by app-server.
#[derive(Clone, Debug)]
pub(crate) struct Model {
    pub(super) id: String,
    pub(super) default_model: bool,
    pub(super) default_effort: Option<String>,
    pub(super) efforts: Vec<String>,
}

impl Model {
    fn from_wire(value: &Json) -> Option<Self> {
        let id = get(value, "model");
        if id.is_empty() || value.get("hidden").and_then(Json::as_bool) == Some(true) {
            return None;
        }
        let mut efforts = Vec::new();
        for option in value
            .get("supportedReasoningEfforts")
            .and_then(Json::as_array)
            .unwrap_or_default()
        {
            let effort = get(option, "reasoningEffort");
            if !effort.trim().is_empty() && !efforts.iter().any(|value| value == effort) {
                efforts.push(effort.to_owned());
            }
        }
        let default_effort = get(value, "defaultReasoningEffort");
        Some(Self {
            id: id.to_owned(),
            default_model: value.get("isDefault").and_then(Json::as_bool) == Some(true),
            default_effort: (!default_effort.trim().is_empty()).then(|| default_effort.to_owned()),
            efforts,
        })
    }
}

fn s(value: &str) -> Json {
    Json::String(value.to_owned())
}

pub(super) fn replay_message(message: &ChatMessage) -> Json {
    let kind = if message.role == "assistant" {
        "output_text"
    } else {
        "input_text"
    };
    Json::object([
        ("type", s("message")),
        ("role", s(message.role)),
        (
            "content",
            Json::Array(vec![Json::object([
                ("type", s(kind)),
                ("text", s(&message.content)),
            ])]),
        ),
    ])
}
pub(super) enum Action {
    Review(review::Target),
    Account(AccountMode),
    Mcp,
    ReloadMcp,
    McpLogin(String),
    McpLogout(String),
    McpResource(resources::Action),
    Goal(goals::Request),
    Compact,
    Web,
}

pub(super) fn action(text: &str) -> Result<Option<Action>, String> {
    let (name, args) = text
        .trim()
        .split_once(char::is_whitespace)
        .unwrap_or((text.trim(), ""));
    let args = args.trim();
    let action = match (name, args) {
        ("/goal", args) => Action::Goal(goals::Request::parse(args)?),
        ("/review", args) => Action::Review(review::Target::parse(args)?),
        ("/account", "") => Action::Account(AccountMode::Status),
        ("/account", "login") => Action::Account(AccountMode::Login),
        ("/account", _) => return Err(t!("agent-account-help").to_owned()),
        ("/mcp", "") => Action::Mcp,
        ("/mcp", "reload") => Action::ReloadMcp,
        ("/mcp", args) => match args.split_once(char::is_whitespace) {
            Some(("login", name)) if mcp::valid_name(name.trim()) => {
                Action::McpLogin(name.trim().to_owned())
            }
            Some(("logout", name)) if mcp::valid_name(name.trim()) => {
                Action::McpLogout(name.trim().to_owned())
            }
            _ => match resources::Action::parse(args) {
                Some(action) => Action::McpResource(action?),
                None => return Err(t!("agent-mcp-help").to_owned()),
            },
        },
        ("/compact", "") => Action::Compact,
        _ => return Ok(None),
    };
    Ok(Some(action))
}
fn get<'a>(value: &'a Json, key: &str) -> &'a str {
    value.get(key).and_then(Json::as_str).unwrap_or_default()
}
fn input(text: &str, images: &[PathBuf]) -> Json {
    let mut inputs = vec![Json::object([
        ("type", s("text")),
        ("text", s(text)),
        ("text_elements", Json::Array(Vec::new())),
    ])];
    inputs.extend(
        images
            .iter()
            .map(|p| Json::object([("type", s("localImage")), ("path", s(&p.to_string_lossy()))])),
    );
    Json::Array(inputs)
}

struct Connection {
    stdin: ChildStdin,
    messages: Receiver<Result<Json, String>>,
    stderr: Arc<Mutex<String>>,
    _process: AgentProcess,
}

impl Connection {
    fn start(command: &mut std::process::Command, cancel: &Cancel) -> Result<Self, String> {
        let mut process = AgentProcess::spawn(command, cancel).map_err(|e| e.to_string())?;
        let stdout = process
            .child
            .stdout
            .take()
            .ok_or("Missing app-server stdout")?;
        let err = process
            .child
            .stderr
            .take()
            .ok_or("Missing app-server stderr")?;
        let stdin = process
            .child
            .stdin
            .take()
            .ok_or("Missing app-server stdin")?;
        let (tx, rx) = mpsc::sync_channel(64);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                let read = (&mut reader).take(16 << 20).read_line(&mut line);
                let event = match read {
                    Ok(0) => return,
                    Ok(_) if line.ends_with('\n') => {
                        Json::parse(&line).ok_or_else(|| "Invalid app-server message".to_owned())
                    }
                    Ok(_) => Err("Incomplete or oversized app-server message".into()),
                    Err(e) => Err(e.to_string()),
                };
                let failed = event.is_err();
                if tx.send(event).is_err() || failed {
                    return;
                }
            }
        });
        let stderr = Arc::new(Mutex::new(String::new()));
        let errors = stderr.clone();
        std::thread::spawn(move || {
            let mut err = err;
            let mut buf = [0; 2048];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut out = errors.lock().unwrap_or_else(PoisonError::into_inner);
                out.push_str(&String::from_utf8_lossy(&buf[..n]));
                if out.len() > 8192 {
                    let mut cut = out.len() - 4096;
                    while !out.is_char_boundary(cut) {
                        cut += 1
                    }
                    out.drain(..cut);
                }
            }
        });
        Ok(Self {
            stdin,
            messages: rx,
            stderr,
            _process: process,
        })
    }
    fn send(&mut self, msg: Json) -> Result<(), String> {
        writeln!(self.stdin, "{}", msg.compact())
            .and_then(|_| self.stdin.flush())
            .map_err(|e| e.to_string())
    }
    fn request(&mut self, id: u32, method: &str, params: Json) -> Result<(), String> {
        self.send(Json::object([
            ("id", Json::Number(id.into())),
            ("method", s(method)),
            ("params", params),
        ]))
    }

    fn initialize(&mut self, experimental: bool) -> Result<(), String> {
        self.request(
            1,
            "initialize",
            Json::object([
                (
                    "clientInfo",
                    Json::object([
                        ("name", s("winc")),
                        ("title", s("Winc")),
                        ("version", s(winc_version::VERSION)),
                    ]),
                ),
                (
                    "capabilities",
                    Json::object([("experimentalApi", Json::Bool(experimental))]),
                ),
            ]),
        )
    }
    fn poll(&self) -> Result<Option<Json>, String> {
        match self.messages.recv_timeout(Duration::from_millis(80)) {
            Ok(msg) => msg.map(Some),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(_) => Err(format!(
                "Codex app-server closed. {}",
                self.stderr
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .trim()
            )),
        }
    }
}

fn server_command(
    root: &Path,
    shell: &Shell,
    goals: bool,
) -> Result<std::process::Command, String> {
    if let Some(at) = winc_backend::locate(root) {
        if !winc_backend::remote::is_connected(&at.target) {
            return Err("SSH workspace is disconnected".into());
        }
        let mut cmd = shell.command(&shell.find("ssh").ok_or("OpenSSH client is unavailable")?);
        cmd.args(crate::app::terminal::agent_ssh_args(&at))
            .arg(if goals {
                "codex -c features.goals=true app-server --stdio"
            } else {
                "codex app-server --stdio"
            });
        return Ok(cmd);
    }
    let program = shell
        .find("codex")
        .ok_or("Codex CLI is unavailable. Install it and sign in with codex login.")?;
    let mut cmd = shell.command(&program);
    if goals {
        cmd.args(["-c", "features.goals=true"]);
    }
    cmd.args(["app-server", "--stdio"]).current_dir(root);
    Ok(cmd)
}

pub(super) struct Turn {
    pub(super) session: Session,
    pub(super) root: PathBuf,
    pub(super) prompt: String,
    pub(super) images: Vec<PathBuf>,
    pub(super) scope: permissions::Scope,
    pub(super) action: Option<Action>,
    pub(super) tracking: Option<Tracking>,
    pub(super) goal_commands: Option<Receiver<goals::Request>>,
    pub(super) native_review: Option<review::native::Context>,
}

impl Turn {
    fn scope(&self) -> permissions::Scope {
        if matches!(self.action, Some(Action::Review(_) | Action::McpLogin(_))) {
            self.scope.as_read_only()
        } else {
            self.scope
        }
    }

    fn workspace_roots(&self) -> Json {
        Json::Array(vec![s(&winc_backend::native_lossy(&self.root))])
    }

    fn request_thread(&self, rpc: &mut Connection, session: &Session) -> Result<(), String> {
        let scope = self.scope();
        let mut params = vec![
            ("cwd", s(&winc_backend::native_lossy(&self.root))),
            ("approvalPolicy", s(scope.approval_policy())),
            ("approvalsReviewer", s(scope.reviewer())),
            (
                "sandbox",
                s(if scope.read_only() {
                    "read-only"
                } else if scope.full_access() {
                    "danger-full-access"
                } else {
                    "workspace-write"
                }),
            ),
        ];
        let mut config = Vec::new();
        if scope.workspace_sandbox() {
            // Resuming a thread can restore wider workspace roots from its saved settings.
            params.push(("runtimeWorkspaceRoots", self.workspace_roots()));
            config.push((
                "sandbox_workspace_write",
                Json::object([
                    ("writable_roots", Json::Array(Vec::new())),
                    ("network_access", Json::Bool(scope.network_access())),
                    ("exclude_slash_tmp", Json::Bool(true)),
                    ("exclude_tmpdir_env_var", Json::Bool(true)),
                ]),
            ));
        }
        if matches!(self.action, Some(Action::Web)) {
            config.push(("web_search", s("live")));
        }
        if !config.is_empty() {
            params.push(("config", Json::object(config)));
        }
        if let Some(model) = &session.model {
            params.push(("model", s(model)));
        }
        let method = if let Some(id) = &session.thread {
            params.push(("threadId", s(id)));
            params.push(("excludeTurns", Json::Bool(true)));
            if session.fork {
                if let Some(turn) = &session.through {
                    params.push(("lastTurnId", s(turn)));
                }
                "thread/fork"
            } else {
                "thread/resume"
            }
        } else {
            "thread/start"
        };
        rpc.request(2, method, Json::object(params))
    }

    pub(super) fn run(
        mut self,
        shell: &Shell,
        cancel: &Cancel,
        steering: Receiver<String>,
        emit: &dyn Fn(AgentEvent),
        ask: &dyn Fn(ApprovalRequest) -> Decision,
        store: Option<&checkpoint::Store>,
    ) -> Result<(), String> {
        let goals = matches!(self.action, Some(Action::Goal(_)));
        let mut command = server_command(&self.root, shell, goals)?;
        if let Some(Action::Review(target)) = &self.action {
            self.native_review
                .get_or_insert_with(Default::default)
                .capture(&self.root, target, shell, cancel);
        }
        self.drive(&mut command, cancel, steering, emit, ask, store)
    }

    fn drive(
        &self,
        command: &mut std::process::Command,
        cancel: &Cancel,
        steering: Receiver<String>,
        emit: &dyn Fn(AgentEvent),
        ask: &dyn Fn(ApprovalRequest) -> Decision,
        store: Option<&checkpoint::Store>,
    ) -> Result<(), String> {
        let writable = !self.scope().read_only()
            && (matches!(self.action, None | Some(Action::Web))
                || matches!(&self.action, Some(Action::Goal(request)) if request.starts_run()))
            && !winc_backend::is_remote(&self.root);
        checkpoint::observe(&self.root, store.filter(|_| writable), cancel, emit, || {
            self.exchange(command, cancel, steering, emit, ask, store)
        })
    }

    fn exchange(
        &self,
        command: &mut std::process::Command,
        cancel: &Cancel,
        steering: Receiver<String>,
        emit: &dyn Fn(AgentEvent),
        ask: &dyn Fn(ApprovalRequest) -> Decision,
        store: Option<&checkpoint::Store>,
    ) -> Result<(), String> {
        if cancel.is_cancelled() {
            return Ok(());
        }
        if matches!(self.action, Some(Action::McpLogin(_))) && winc_backend::is_remote(&self.root) {
            return Err(t!("agent-mcp-login-ssh").to_owned());
        }
        if matches!(self.action, Some(Action::McpLogout(_))) {
            return Err(t!("agent-mcp-codex-logout").to_owned());
        }
        if matches!(self.action, Some(Action::McpResource(_))) {
            return Err(t!("agent-mcp-resource-builtin").to_owned());
        }
        let scope = self.scope();
        // Keep the transport alive long enough to acknowledge a turn interruption on resume.
        let mut rpc = Connection::start(command, &Cancel::default())?;
        rpc.initialize(scope.workspace_sandbox())?;
        if let Some(Action::Account(mode)) = self.action {
            return account::run(
                &mut rpc,
                mode,
                !winc_backend::is_remote(&self.root),
                cancel,
                emit,
                ask,
            );
        }
        let mut thread = String::new();
        let mut turn = String::new();
        let mut items = BTreeMap::new();
        let mut reviews = BTreeSet::new();
        let mut command_history = None;
        let mut steers = BTreeMap::new();
        let mut serial = 12;
        let mut session = self.session.clone();
        let mut lookup = legacy::Lookup::default();
        let mut inventory = Vec::new();
        let reviewing = matches!(self.action, Some(Action::Review(_)));
        let mut review_summary = None;
        let mut review_text = String::new();
        let mut started = Instant::now();
        let mut interrupt_deadline = None;
        let goal_command = match &self.action {
            Some(Action::Goal(request)) => Some(request),
            _ => None,
        };
        let following_goal = goal_command.is_some_and(goals::Request::starts_run);
        let mut goal_active = false;
        let mut goal_requests: BTreeMap<u32, (goals::Request, bool)> = BTreeMap::new();
        loop {
            if cancel.is_cancelled() {
                if let Some(deadline) = interrupt_deadline {
                    if Instant::now() >= deadline {
                        return Ok(());
                    }
                } else {
                    let pause = following_goal
                        && !thread.is_empty()
                        && (goal_active || goal_requests.values().any(|(_, initial)| *initial));
                    if pause {
                        serial += 1;
                        goals::Request::Pause.send(&mut rpc, serial, &thread, false)?;
                        goal_requests.insert(serial, (goals::Request::Pause, false));
                    }
                    if !turn.is_empty() {
                        rpc.request(
                            9,
                            "turn/interrupt",
                            Json::object([("threadId", s(&thread)), ("turnId", s(&turn))]),
                        )?;
                    } else if !pause {
                        return Ok(());
                    }
                    interrupt_deadline = Some(Instant::now() + Duration::from_secs(2));
                }
            }
            if turn.is_empty() && started.elapsed() > Duration::from_secs(60) {
                return Err("Codex initialization timed out".into());
            }
            if !turn.is_empty() && interrupt_deadline.is_none() {
                for text in steering.try_iter() {
                    serial += 1;
                    rpc.request(
                        serial,
                        "turn/steer",
                        Json::object([
                            ("threadId", s(&thread)),
                            ("expectedTurnId", s(&turn)),
                            ("input", input(&text, &[])),
                        ]),
                    )?;
                    steers.insert(serial, text);
                }
            }
            if following_goal
                && !thread.is_empty()
                && !cancel.is_cancelled()
                && let Some(commands) = &self.goal_commands
            {
                for request in commands.try_iter() {
                    serial += 1;
                    request.send(&mut rpc, serial, &thread, true)?;
                    goal_requests.insert(serial, (request, false));
                }
            }
            let Some(message) = rpc.poll()? else { continue };
            let method = get(&message, "method");
            let p = message.get("params").unwrap_or(&Json::Null);
            if method.is_empty() {
                let id = message.get("id").and_then(Json::as_number).unwrap_or(0.0) as u32;
                if let Some((request, initial)) = goal_requests.remove(&id) {
                    match request.result(&message, &thread) {
                        Ok(progress) => {
                            goal_active = progress.as_ref().is_some_and(goals::Progress::active);
                            emit(AgentEvent::GoalProgress {
                                thread: Some(thread.clone()),
                                progress,
                                report: !cancel.is_cancelled()
                                    && !matches!(request, goals::Request::Set { .. }),
                            });
                            if !goal_active && turn.is_empty() && goal_requests.is_empty() {
                                return Ok(());
                            }
                        }
                        Err(error) if initial => return Err(error),
                        Err(error) => emit(AgentEvent::Notice(error)),
                    }
                    continue;
                }
                if let Some(error) = message.get("error") {
                    if id == 2
                        && let Some(Action::McpLogin(name)) = &self.action
                    {
                        // A required MCP server can prevent its thread from loading until signed in.
                        mcp::login(&mut rpc, None, name, cancel, emit, ask);
                        return Ok(());
                    }
                    let info = get(error, "message").to_owned();
                    if id == 3 && self.tracking.is_some() && turn.is_empty() {
                        emit(AgentEvent::CodexStartRejected);
                    }
                    if id == 11 {
                        // Older servers and locally removed threads can still use
                        // the completed model messages saved by Winc.
                        self.request_thread(&mut rpc, &session)?;
                        continue;
                    }
                    if steers.remove(&id).is_some() {
                        emit(AgentEvent::Notice(info));
                        continue;
                    }
                    if id == 4 {
                        continue;
                    } // listing available models is optional
                    return Err(info);
                }
                let res = message.get("result").unwrap_or(&Json::Null);
                match id {
                    1 => {
                        rpc.send(Json::object([("method", s("initialized"))]))?;
                        if let Some(request) = goal_command {
                            let saved_thread = session
                                .thread
                                .as_deref()
                                .filter(|_| !session.fork && session.legacy.is_none());
                            if !following_goal {
                                let progress = match saved_thread {
                                    Some(thread) => {
                                        goal::direct(&mut rpc, thread, request, true, cancel)?
                                    }
                                    None if *request == goals::Request::Status => None,
                                    None => return Err(t!("agent-goal-empty").to_owned()),
                                };
                                emit(AgentEvent::GoalProgress {
                                    thread: saved_thread.map(str::to_owned),
                                    progress,
                                    report: true,
                                });
                                return Ok(());
                            }
                            if let Some(thread) = saved_thread {
                                let progress = goal::direct(
                                    &mut rpc,
                                    thread,
                                    &goals::Request::Status,
                                    true,
                                    cancel,
                                )?;
                                if let Some(progress) = &progress
                                    && *request == goals::Request::Resume
                                    && !progress.resumable()
                                {
                                    return Err(t!("agent-goal-resume-unavailable").to_owned());
                                }
                                if progress.as_ref().is_some_and(goals::Progress::active) {
                                    // Verify this connection's workspace policy before the runtime continues an idle goal.
                                    let paused = goal::direct(
                                        &mut rpc,
                                        thread,
                                        &goals::Request::Pause,
                                        false,
                                        cancel,
                                    )?;
                                    if paused.as_ref().is_some_and(goals::Progress::active) {
                                        return Err(t!("agent-goal-invalid").to_owned());
                                    }
                                    emit(AgentEvent::GoalProgress {
                                        thread: Some(thread.to_owned()),
                                        progress: paused,
                                        report: false,
                                    });
                                } else if progress.is_none() && *request == goals::Request::Resume {
                                    return Err(t!("agent-goal-empty").to_owned());
                                }
                            } else if *request == goals::Request::Resume {
                                return Err(t!("agent-goal-empty").to_owned());
                            }
                        }
                        if let Some(source) = &session.legacy {
                            source.request(&mut rpc, None)?;
                        } else {
                            self.request_thread(&mut rpc, &session)?;
                        }
                        rpc.request(
                            4,
                            "model/list",
                            Json::object([("limit", Json::Number(100.0))]),
                        )?;
                    }
                    11 => {
                        let Some(source) = &session.legacy else {
                            continue;
                        };
                        match lookup.page(source, res) {
                            legacy::Page::More(cursor) => {
                                source.request(&mut rpc, Some(cursor))?;
                                continue;
                            }
                            legacy::Page::Native(through) => {
                                session.thread = through.as_ref().map(|_| source.thread.clone());
                                session.fork = through.is_some();
                                session.through = through;
                                session.replay.clear();
                            }
                            legacy::Page::Replay => {}
                        }
                        self.request_thread(&mut rpc, &session)?;
                    }
                    2 | 8 | 10 | 12 => {
                        if id == 2 {
                            self.check_turn_policy(res, following_goal)?;
                            let info = res.get("thread").unwrap_or(&Json::Null);
                            thread = get(info, "id").to_owned();
                            if thread.is_empty() {
                                return Err("Codex returned no thread ID".into());
                            }
                            if goal_command == Some(&goals::Request::Resume)
                                && session.thread.as_deref() != Some(thread.as_str())
                            {
                                return Err(t!("agent-goal-invalid").to_owned());
                            }
                            if !winc_backend::is_remote(&self.root) {
                                command_history = rollout::Commands::new(get(info, "path"));
                            }
                            if session.through.is_some() {
                                // Older servers may ignore an unknown fork parameter. Verify
                                // the new branch tip before sending the edited prompt or history.
                                rpc.request(
                                    10,
                                    "thread/turns/list",
                                    Json::object([
                                        ("threadId", s(&thread)),
                                        ("limit", Json::Number(1.0)),
                                        ("sortDirection", s("desc")),
                                    ]),
                                )?;
                                continue;
                            }
                        }
                        if id == 10 {
                            let tip = res
                                .get("data")
                                .and_then(Json::as_array)
                                .and_then(|v| v.first())
                                .and_then(|v| v.get("id"))
                                .and_then(Json::as_str);
                            if tip != session.through.as_deref() {
                                return Err(t!("agent-fork-runtime-boundary").to_owned());
                            }
                        }
                        if id != 8 && id != 12 && !session.replay.is_empty() {
                            rpc.request(
                                8,
                                "thread/inject_items",
                                Json::object([
                                    ("threadId", s(&thread)),
                                    ("items", Json::Array(std::mem::take(&mut session.replay))),
                                ]),
                            )?;
                            continue;
                        }
                        // Publish the new identity only once its history is ready.
                        if id != 12 {
                            emit(AgentEvent::Thread(thread.clone()));
                            if matches!(self.tracking, Some(Tracking::Recover(_))) {
                                rpc.request(
                                    12,
                                    "thread/turns/list",
                                    Json::object([
                                        ("threadId", s(&thread)),
                                        ("limit", Json::Number(1.0)),
                                        ("sortDirection", s("desc")),
                                        ("itemsView", s("full")),
                                    ]),
                                )?;
                                continue;
                            }
                        }
                        match &self.action {
                            Some(Action::Review(target)) => {
                                started = Instant::now();
                                rpc.request(
                                    3,
                                    "review/start",
                                    Json::object([
                                        ("threadId", s(&thread)),
                                        ("target", target.wire()),
                                        ("delivery", s("inline")),
                                    ]),
                                )?;
                                continue;
                            }
                            Some(Action::Compact) => {
                                rpc.request(
                                    5,
                                    "thread/compact/start",
                                    Json::object([("threadId", s(&thread))]),
                                )?;
                                continue;
                            }
                            Some(Action::ReloadMcp) => {
                                rpc.request(
                                    6,
                                    "config/mcpServer/reload",
                                    Json::object([] as [(&str, Json); 0]),
                                )?;
                                continue;
                            }
                            Some(Action::Mcp) => {
                                rpc.request(
                                    7,
                                    "mcpServerStatus/list",
                                    Json::object([
                                        ("threadId", s(&thread)),
                                        ("limit", Json::Number(100.0)),
                                    ]),
                                )?;
                                continue;
                            }
                            Some(Action::McpLogin(name)) => {
                                mcp::login(&mut rpc, Some(&thread), name, cancel, emit, ask);
                                return Ok(());
                            }
                            Some(Action::Goal(request)) => {
                                serial += 1;
                                request.send(&mut rpc, serial, &thread, true)?;
                                goal_requests.insert(serial, (request.clone(), true));
                                continue;
                            }
                            _ => {}
                        }
                        let dispatch = if self.tracking.is_some() {
                            let tip = if id == 12 {
                                res.get("data")
                                    .and_then(Json::as_array)
                                    .ok_or_else(|| t!("agent-retry-runtime-history").to_owned())?
                                    .first()
                                    .cloned()
                                    .map(|tip| Tip::capture(tip, self.tracking.as_ref(), store))
                            } else {
                                None
                            };
                            let (tx, rx) = mpsc::channel();
                            emit(AgentEvent::CodexDispatch { tip, reply: tx });
                            loop {
                                if cancel.is_cancelled() {
                                    return Ok(());
                                }
                                match rx.recv_timeout(Duration::from_millis(100)) {
                                    Ok(Ok(Submission::Finished)) => return Ok(()),
                                    Ok(Ok(Submission::Start { client, input })) => {
                                        break Some((client, input));
                                    }
                                    Ok(Err(e)) => return Err(e),
                                    Err(RecvTimeoutError::Timeout) => {}
                                    Err(RecvTimeoutError::Disconnected) => {
                                        return Err(t!("agent-turn-interrupted").to_owned());
                                    }
                                }
                            }
                        } else {
                            None
                        };
                        let continuation = dispatch.as_ref().and_then(|(_, p)| p.as_ref());
                        let mut params = vec![
                            ("threadId", s(&thread)),
                            ("cwd", s(&winc_backend::native_lossy(&self.root))),
                            ("approvalPolicy", s(scope.approval_policy())),
                            ("approvalsReviewer", s(scope.reviewer())),
                            (
                                "input",
                                continuation.map_or_else(
                                    || input(&self.prompt, &self.images),
                                    |p| input(p, &[]),
                                ),
                            ),
                        ];
                        if let Some((client, _)) = &dispatch {
                            params.push(("clientUserMessageId", s(client)));
                        }
                        if let Some(effort) = self.session.effort.as_deref() {
                            params.push(("effort", s(effort)));
                        }
                        params.push(("sandboxPolicy", sandbox_policy(scope)));
                        if scope.workspace_sandbox() {
                            params.push(("runtimeWorkspaceRoots", self.workspace_roots()));
                        }
                        started = Instant::now();
                        rpc.request(3, "turn/start", Json::object(params))?;
                    }
                    3 => {
                        let returned = get(res.get("turn").unwrap_or(&Json::Null), "id");
                        if !returned.is_empty() {
                            turn = returned.to_owned();
                            if self.tracking.is_some() {
                                emit(AgentEvent::CodexTurnStarted(turn.clone()));
                            }
                            if let Some(Action::Review(target)) = &self.action {
                                emit(AgentEvent::Started(ai::ToolCall {
                                    id: format!("review_{turn}"),
                                    name: "code_review".into(),
                                    arguments: target.wire().compact(),
                                }));
                            }
                        }
                    }
                    4 => {
                        let models = res
                            .get("data")
                            .and_then(Json::as_array)
                            .unwrap_or(&[])
                            .iter()
                            .filter_map(Model::from_wire)
                            .collect();
                        emit(AgentEvent::Models(models));
                    }
                    6 => rpc.request(
                        7,
                        "mcpServerStatus/list",
                        Json::object([("threadId", s(&thread)), ("limit", Json::Number(100.0))]),
                    )?,
                    7 => {
                        let local = !winc_backend::is_remote(&self.root);
                        inventory.extend(
                            res.get("data")
                                .and_then(Json::as_array)
                                .unwrap_or(&[])
                                .iter()
                                .map(|server| mcp::inventory_row(server, local)),
                        );
                        if let Some(cursor) = res.get("nextCursor").and_then(Json::as_str) {
                            rpc.request(
                                7,
                                "mcpServerStatus/list",
                                Json::object([
                                    ("threadId", s(&thread)),
                                    ("limit", Json::Number(100.0)),
                                    ("cursor", s(cursor)),
                                ]),
                            )?;
                        } else {
                            let text = if inventory.is_empty() {
                                t!("agent-mcp-empty").to_owned()
                            } else {
                                inventory.join("\n\n")
                            };
                            emit(AgentEvent::Answer(ChatMessage::new("assistant", text)));
                            return Ok(());
                        }
                    }
                    _ => {
                        if let Some(text) = steers.remove(&id) {
                            emit(AgentEvent::Steered(text));
                        }
                    }
                }
                continue;
            }
            if let Some(id) = message.get("id") {
                let request_turn = get(p, "turnId");
                let ours = !cancel.is_cancelled()
                    && !thread.is_empty()
                    && thread == get(p, "threadId")
                    && (request_turn.is_empty() || turn.is_empty() || request_turn == turn);
                let blocked = ours
                    && !scope.can_escalate()
                    && matches!(
                        method,
                        "item/commandExecution/requestApproval"
                            | "item/fileChange/requestApproval"
                            | "item/permissions/requestApproval"
                    );
                if blocked {
                    let id = format!("permission_{}", id.compact());
                    let reason = scope.blocked_reason();
                    emit(AgentEvent::Started(ai::ToolCall {
                        id: id.clone(),
                        name: "permissions".into(),
                        arguments: Json::object([("request", s(method))]).compact(),
                    }));
                    emit(AgentEvent::Result {
                        wire: ChatMessage::tool_result(&id, reason),
                        id,
                        status: ToolStatus::Blocked,
                        output: reason.to_owned(),
                    });
                }
                let mut interaction = (method == "mcpServer/elicitation/request" && ours)
                    .then(|| elicitation::Exchange::new(get(p, "serverName"), ask, emit).native());
                let result = if let Some(interaction) = &mut interaction {
                    Ok(interaction
                        .prompt(p, true, cancel, None, &|text| text)
                        .unwrap_or_else(|| Json::object([("action", s("decline"))])))
                } else if method == "item/tool/requestUserInput" {
                    Ok(questions::runtime(p, ours, emit, ask))
                } else {
                    server_request(method, p, ours && !blocked, &items, ask)
                };
                let (field, body) = match result {
                    Ok(body) => ("result", body),
                    Err(()) => (
                        "error",
                        Json::object([
                            ("code", Json::Number(-32601.0)),
                            ("message", s("Unsupported client request")),
                        ]),
                    ),
                };
                let sent = rpc.send(Json::object([("id", id.clone()), (field, body)]));
                if let Some(mut interaction) = interaction {
                    interaction.acknowledged(sent.is_ok());
                    interaction.finish_urls(cancel.is_cancelled());
                }
                sent?;
                continue;
            }
            if thread.is_empty() || get(p, "threadId") != thread {
                continue;
            }
            if matches!(method, "thread/goal/updated" | "thread/goal/cleared") {
                let progress = if method == "thread/goal/cleared" {
                    Ok(None)
                } else {
                    goal::decode(p, &thread)
                };
                if let Ok(progress) = progress {
                    goal_active = progress.as_ref().is_some_and(goals::Progress::active);
                    emit(AgentEvent::GoalProgress {
                        thread: Some(thread.clone()),
                        progress,
                        report: false,
                    });
                    if following_goal && !goal_active && turn.is_empty() && goal_requests.is_empty()
                    {
                        return Ok(());
                    }
                }
                continue;
            }
            if !turn.is_empty() && !get(p, "turnId").is_empty() && get(p, "turnId") != turn {
                continue;
            }
            match method {
                "error" if p.get("willRetry").and_then(Json::as_bool) == Some(true) => {
                    let error = p.get("error").unwrap_or(&Json::Null);
                    let message = get(error, "message").trim();
                    let detail = get(error, "additionalDetails").trim();
                    let reason = if message.is_empty() {
                        detail.to_owned()
                    } else if detail.is_empty() || detail == message {
                        message.to_owned()
                    } else {
                        format!("{message}\n{detail}")
                    };
                    emit(AgentEvent::RuntimeRetry(reason));
                }
                // Inline reviews can announce a nested turn on the same thread. The
                // review/start response identifies the turn that owns the review result.
                "turn/started" if turn.is_empty() => {
                    turn = get(p.get("turn").unwrap_or(&Json::Null), "id").to_owned();
                    if self.tracking.is_some() && !turn.is_empty() {
                        emit(AgentEvent::CodexTurnStarted(turn.clone()));
                    }
                }
                "item/agentMessage/delta" if reviewing => review_text.push_str(get(p, "delta")),
                "item/agentMessage/delta" => emit(AgentEvent::Delta(get(p, "delta").into())),
                "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => emit(
                    AgentEvent::Log(get(p, "itemId").into(), get(p, "delta").into()),
                ),
                "item/mcpToolCall/progress" => {
                    let id = get(p, "itemId");
                    if items
                        .get(id)
                        .is_some_and(|item| get(item, "type") == "mcpToolCall")
                    {
                        emit(AgentEvent::Log(id.to_owned(), truncate(get(p, "message"))));
                    }
                }
                "item/autoApprovalReview/started" | "item/autoApprovalReview/completed"
                    if scope.auto_review() =>
                {
                    turn_policy::approval_review(
                        p,
                        method.ends_with("/started"),
                        &mut reviews,
                        emit,
                    );
                }
                "item/started" | "item/completed" => {
                    if let Some(item) = p.get("item") {
                        if let Some(history) = &mut command_history {
                            history.observe(item);
                        }
                        let start = method == "item/started";
                        match (reviewing, get(item, "type")) {
                            (true, "enteredReviewMode") => {}
                            (true, "exitedReviewMode") => {
                                if !start && !get(item, "review").is_empty() {
                                    review_summary = Some(get(item, "review").to_owned());
                                }
                            }
                            (true, "agentMessage") => {
                                if !start && !get(item, "text").is_empty() {
                                    review_text = get(item, "text").to_owned();
                                }
                            }
                            _ => item_event(item, start, &mut items, emit, store),
                        }
                    }
                }
                "turn/plan/updated" => {
                    let lines = p
                        .get("plan")
                        .and_then(Json::as_array)
                        .unwrap_or(&[])
                        .iter()
                        .map(|step| {
                            format!(
                                "- [{}] {}",
                                if get(step, "status") == "completed" {
                                    "x"
                                } else {
                                    " "
                                },
                                get(step, "step")
                            )
                        })
                        .collect::<Vec<_>>();
                    emit(AgentEvent::Plan(lines.join("\n")));
                }
                "turn/diff/updated" => emit(AgentEvent::Patch(get(p, "diff").to_owned())),
                "thread/tokenUsage/updated" => {
                    if let Some(u) = p.get("tokenUsage")
                        && let Some(last) = u.get("last")
                    {
                        let tokens = last
                            .get("totalTokens")
                            .and_then(Json::as_number)
                            .unwrap_or(0.0) as usize;
                        let limit = u
                            .get("modelContextWindow")
                            .and_then(Json::as_number)
                            .map(|n| n as usize);
                        emit(AgentEvent::Usage(tokens, limit));
                    }
                }
                "turn/completed" => {
                    let completed = p.get("turn").unwrap_or(&Json::Null);
                    if !turn.is_empty() && get(completed, "id") != turn {
                        continue;
                    }
                    if cancel.is_cancelled() {
                        if following_goal && !goal_requests.is_empty() {
                            turn.clear();
                            continue;
                        }
                        return Ok(());
                    }
                    if let Some(Action::Review(target)) = &self.action {
                        let status = match get(completed, "status") {
                            "completed" => ToolStatus::Done,
                            "interrupted" => ToolStatus::Interrupted,
                            _ => ToolStatus::Failed,
                        };
                        let id = format!("review_{turn}");
                        let capture = self
                            .native_review
                            .as_ref()
                            .filter(|_| status == ToolStatus::Done);
                        emit(AgentEvent::Result {
                            id: id.clone(),
                            status,
                            wire: ChatMessage::new("assistant", ""),
                            output: capture
                                .map_or_else(String::new, review::native::Context::output),
                        });
                        let answer = review_summary.as_deref().unwrap_or(&review_text);
                        if let Some(capture) = capture.filter(|_| !answer.trim().is_empty()) {
                            let report = capture.report(id, target, &self.root, answer);
                            emit(AgentEvent::ReviewReport(Arc::new(report)));
                        } else if !answer.is_empty() {
                            emit(AgentEvent::Answer(ChatMessage::new("assistant", answer)));
                        }
                    }
                    let finished = get(completed, "id");
                    if !finished.is_empty() {
                        if let Some(history) = &mut command_history {
                            history.recover(finished, emit);
                        }
                        emit(AgentEvent::CodexTurnFinished(finished.to_owned()));
                    }
                    if following_goal && goal_active && get(completed, "status") == "completed" {
                        turn.clear();
                        started = Instant::now();
                        continue;
                    }
                    return match get(completed, "status") {
                        "completed" => Ok(()),
                        "interrupted" if following_goal && !goal_active => Ok(()),
                        status => Err(completed
                            .get("error")
                            .map(|e| get(e, "message"))
                            .filter(|e| !e.is_empty())
                            .unwrap_or(status)
                            .into()),
                    };
                }
                _ => {}
            }
        }
    }
}

fn item_event(
    item: &Json,
    start: bool,
    items: &mut BTreeMap<String, Json>,
    emit: &dyn Fn(AgentEvent),
    store: Option<&checkpoint::Store>,
) {
    let kind = get(item, "type");
    let id = get(item, "id");
    if id.is_empty() {
        return;
    }
    match kind {
        "agentMessage" => {
            if !start {
                emit(AgentEvent::Answer(ChatMessage::new(
                    "assistant",
                    get(item, "text"),
                )));
            }
            return;
        }
        "plan" => {
            if !start {
                emit(AgentEvent::Plan(get(item, "text").into()));
            }
            return;
        }
        "exitedReviewMode" => {
            if !start {
                emit(AgentEvent::Answer(ChatMessage::new(
                    "assistant",
                    get(item, "review"),
                )));
            }
            return;
        }
        "reasoning" | "userMessage" | "hookPrompt" => return,
        _ => {}
    }
    if start || !items.contains_key(id) {
        let (name, args) = match kind {
            "contextCompaction" => ("compact_context", Json::Null),
            "commandExecution" => (
                "run_command",
                Json::object([
                    ("command", s(get(item, "command"))),
                    ("cwd", s(get(item, "cwd"))),
                ]),
            ),
            "mcpToolCall" => (
                get(item, "tool"),
                item.get("arguments").cloned().unwrap_or(Json::Null),
            ),
            "webSearch" => (
                "web_search",
                Json::object([("query", s(get(item, "query")))]),
            ),
            "fileChange" => (
                "apply_patch",
                Json::object([(
                    "path",
                    s(&item
                        .get("changes")
                        .and_then(Json::as_array)
                        .unwrap_or(&[])
                        .iter()
                        .map(|c| get(c, "path"))
                        .collect::<Vec<_>>()
                        .join(", ")),
                )]),
            ),
            _ => (kind, item.clone()),
        };
        let call = ai::ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: truncate(&args.compact()),
        };
        let server = get(item, "server");
        if kind == "mcpToolCall" && !server.is_empty() {
            emit(AgentEvent::McpStarted(
                call,
                McpToolLabel {
                    server: server.into(),
                    name: name.into(),
                },
            ));
        } else {
            emit(AgentEvent::Started(call));
        }
    }
    let links = children::Link::from_item(item);
    if !links.is_empty() {
        emit(AgentEvent::ChildLinks(id.into(), links));
    }
    if start {
        items.insert(id.into(), item.clone());
        return;
    }
    let mut mcp_failed = false;
    let output = match kind {
        "fileChange" => patch_detail(item),
        "commandExecution" => retry::command_output(item),
        "contextCompaction" => t!("agent-compacted").to_owned(),
        "mcpToolCall" => {
            if let Some(result) = item.get("result").filter(|value| **value != Json::Null) {
                media::Media::capture(store, media::Payload::from_result(result), |_| false)
                    .emit(id, emit);
                let (status, output) = super::mcp::tool_output(result);
                mcp_failed = status == ToolStatus::Failed;
                output
            } else {
                item.get("error")
                    .map(|error| get(error, "message"))
                    .unwrap_or_default()
                    .to_owned()
            }
        }
        _ => item
            .get("aggregatedOutput")
            .and_then(Json::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| item.get("result").unwrap_or(item).compact()),
    };
    let status = match get(item, "status") {
        "declined" | "denied" => ToolStatus::Denied,
        "failed" => ToolStatus::Failed,
        "interrupted" | "cancelled" | "inProgress" => ToolStatus::Interrupted,
        _ if mcp_failed => ToolStatus::Failed,
        _ if kind == "commandExecution"
            && item
                .get("exitCode")
                .and_then(Json::as_number)
                .is_some_and(|n| n != 0.0) =>
        {
            ToolStatus::Failed
        }
        _ => ToolStatus::Done,
    };
    if kind == "commandExecution"
        && status == ToolStatus::Done
        && let Some(read) = item
            .get("commandActions")
            .or_else(|| items.get(id)?.get("commandActions"))
            .and_then(ReadCommand::from_actions)
    {
        emit(AgentEvent::CommandRead(id.into(), read));
    }
    let result = logs::CommandResult {
        id: id.into(),
        status,
        wire: ChatMessage::tool_result(id, ""),
        output,
    };
    emit(
        if kind == "commandExecution" && result.output.len() > FILE_LIMIT {
            AgentEvent::CommandResult(result)
        } else {
            result.inline()
        },
    );
    if kind == "webSearch" {
        let sources = ai::web_sources(item);
        if !sources.is_empty() {
            emit(AgentEvent::Sources(sources));
        }
    }
    items.remove(id);
}

fn patch_detail(item: &Json) -> String {
    item.get("changes")
        .and_then(Json::as_array)
        .unwrap_or(&[])
        .iter()
        .map(|change| {
            let path = get(change, "path");
            let kind = change
                .get("kind")
                .map(|v| get(v, "type"))
                .unwrap_or_default();
            format!("{kind} {path}\n{}", get(change, "diff"))
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn server_request(
    method: &str,
    params: &Json,
    ours: bool,
    items: &BTreeMap<String, Json>,
    ask: &dyn Fn(ApprovalRequest) -> Decision,
) -> Result<Json, ()> {
    let item = items.get(get(params, "itemId"));
    match method {
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            let command = params
                .get("command")
                .or_else(|| item.and_then(|v| v.get("command")))
                .and_then(Json::as_str);
            let mut detail = if let Some(command) = command {
                format!(
                    "{}\n{}\n{}",
                    command,
                    get(params, "cwd"),
                    get(params, "reason")
                )
            } else {
                let patch = item.map(patch_detail).unwrap_or_default();
                format!(
                    "{}\n{}",
                    get(params, "reason"),
                    if patch.is_empty() {
                        params.write(0)
                    } else {
                        patch
                    }
                )
                .trim()
                .to_owned()
            };
            for key in [
                "grantRoot",
                "additionalPermissions",
                "networkApprovalContext",
            ] {
                if let Some(value) = params.get(key).filter(|v| **v != Json::Null) {
                    detail.push_str(&format!("\n{key}\n{}", value.write(0)));
                }
            }
            let allow = ours
                && matches!(
                    ask(ApprovalRequest {
                        call_id: get(params, "itemId").into(),
                        tool: method.into(),
                        title: if method.contains("commandExecution") {
                            t!("agent-approve-command").to_owned()
                        } else {
                            t!("agent-approve-write").to_owned()
                        },
                        detail,
                        choices: vec![],
                        diff: vec![],
                        edit: None,
                        elicitation: None,
                    }),
                    Decision::Allow
                );
            Ok(Json::object([(
                "decision",
                s(if allow { "accept" } else { "decline" }),
            )]))
        }
        "item/permissions/requestApproval" => {
            let requested = params
                .get("permissions")
                .filter(|v| v.as_object().is_some());
            let allowed = ours
                && requested.is_some()
                && matches!(
                    ask(ApprovalRequest {
                        call_id: get(params, "itemId").into(),
                        tool: "permissions".into(),
                        title: t!("agent-extra-permissions").to_owned(),
                        choices: vec![],
                        detail: format!(
                            "{}\n{}\n{}",
                            get(params, "reason"),
                            get(params, "cwd"),
                            requested.unwrap().compact()
                        ),
                        diff: vec![],
                        edit: None,
                        elicitation: None,
                    }),
                    Decision::Allow
                );
            let granted = if allowed {
                requested.cloned().unwrap_or(Json::Null)
            } else {
                Json::object([] as [(&str, Json); 0])
            };
            Ok(Json::object([
                ("permissions", granted),
                ("scope", s("turn")),
            ]))
        }
        "mcpServer/elicitation/request" => Ok(elicitation::native(params, ours, ask)),
        _ => Err(()),
    }
}

#[cfg(test)]
mod tests;
