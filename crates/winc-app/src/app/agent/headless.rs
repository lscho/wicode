//! Noninteractive entry point. Events go to stdout; configuration errors go to stderr.
use super::*;
use std::ffi::OsString;
use std::io::{self, IsTerminal, Read, Write};
use std::sync::atomic::AtomicBool;

pub(crate) fn run(args: impl Iterator<Item = OsString>) -> Result<(), String> {
    let mut config_path = None;
    let mut json = false;
    let mut approve = false;
    let mut use_codex = false;
    let mut session = codex::Session::default();
    let mut root = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut prompt = Vec::new();
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!("{}", t!("agent-cli-help"));
                return Ok(());
            }
            Some("--json") => json = true,
            Some("--interactive") => approve = true,
            Some("--codex") => use_codex = true,
            Some("--resume" | "--fork") => {
                if session.thread.is_some() {
                    return Err("Choose one Codex thread".into());
                }
                session.fork = arg == "--fork";
                session.thread = Some(
                    args.next()
                        .and_then(|v| v.into_string().ok())
                        .filter(|s| !s.is_empty())
                        .ok_or("Missing Codex thread ID")?,
                );
                use_codex = true;
            }
            Some("--config") => {
                config_path = Some(PathBuf::from(args.next().ok_or("Missing --config path")?))
            }
            Some("--last-turn") => {
                session.through = Some(
                    args.next()
                        .and_then(|v| v.into_string().ok())
                        .filter(|v| !v.is_empty())
                        .ok_or("Missing Codex turn ID")?,
                );
            }
            Some("--cwd") => root = PathBuf::from(args.next().ok_or("Missing --cwd path")?),
            Some("--") => {
                prompt.extend(args.map(|a| a.to_string_lossy().into_owned()));
                break;
            }
            Some(opt) if opt.starts_with('-') && opt != "-" => {
                return Err(format!("Unknown option {opt}"));
            }
            _ => prompt.push(arg.to_string_lossy().into_owned()),
        }
    }
    if session.through.is_some() && !session.fork {
        return Err("--last-turn requires --fork THREAD_ID".into());
    }
    let mut prompt = prompt.join(" ");
    if prompt.is_empty() || prompt == "-" {
        if io::stdin().is_terminal() {
            return Err(t!("agent-cli-help").to_owned());
        }
        prompt.clear();
        io::stdin()
            .take(1 << 20)
            .read_to_string(&mut prompt)
            .map_err(|e| e.to_string())?;
    }
    if prompt.trim().is_empty() {
        return Err("Empty prompt".into());
    }
    if winc_backend::is_remote(&root) {
        return Err(t!("agent-local-only").to_owned());
    }
    let project = winc_config::files::canonicalize(root).map_err(|e| e.to_string())?;
    let root = if project.is_file() && winc_config::project_kind(&project).is_some() {
        let folder = winc_config::read_project(&project)
            .map_err(|error| format!("{error:?}"))?
            .into_iter()
            .next()
            .ok_or("Expected a project with a workspace directory")?;
        if winc_backend::is_remote(&folder.path) {
            return Err(t!("agent-local-only").to_owned());
        }
        winc_config::files::canonicalize(folder.path).map_err(|e| e.to_string())?
    } else {
        project.clone()
    };
    if !root.is_dir() {
        return Err("Expected a workspace directory".into());
    }
    let approve = approve && io::stdin().is_terminal();
    let failed = Arc::new(AtomicBool::new(false));
    let errors = failed.clone();
    let emit = move |event: AgentEvent| {
        let (kind, value) = match event.inline_command_result() {
            AgentEvent::Delta(s) => ("delta", s),
            AgentEvent::Answer(m) | AgentEvent::FinalAnswer(m) => {
                ("answer", visible_text(&m.content, false))
            }
            AgentEvent::Started(c) => (
                "tool_started",
                Json::object([
                    ("id", Json::String(c.id)),
                    ("name", Json::String(c.name)),
                    ("arguments", Json::parse(&c.arguments).unwrap_or(Json::Null)),
                ])
                .compact(),
            ),
            AgentEvent::McpStarted(c, label) => (
                "tool_started",
                Json::object([
                    ("id", Json::String(c.id)),
                    ("name", Json::String(c.name)),
                    ("server", Json::String(label.server)),
                    ("tool", Json::String(label.name)),
                    ("arguments", Json::parse(&c.arguments).unwrap_or(Json::Null)),
                ])
                .compact(),
            ),
            AgentEvent::Log(id, text) => (
                "tool_output",
                Json::object([("id", Json::String(id)), ("text", Json::String(text))]).compact(),
            ),
            AgentEvent::Result {
                id, status, output, ..
            } => {
                if status == ToolStatus::Uncertain {
                    errors.store(true, Ordering::Relaxed);
                }
                if !json && let Some(output) = resources::cli_output(&id, &output) {
                    println!("{output}");
                }
                (
                    "tool_result",
                    Json::object([
                        ("id", Json::String(id)),
                        ("status", Json::String(format!("{status:?}"))),
                        ("output", Json::String(output)),
                    ])
                    .compact(),
                )
            }
            AgentEvent::McpDiscovery(s) => ("mcp_warning", s),
            AgentEvent::McpInventory(s) => ("answer", s),
            AgentEvent::Delegated { snapshot, .. } => {
                ("child_state", snapshot.wire(true).compact())
            }
            AgentEvent::GoalProgress {
                thread,
                progress,
                report,
            } => {
                if thread.is_none()
                    && progress
                        .as_ref()
                        .is_some_and(|p| matches!(p.status.as_str(), "blocked" | "budgetLimited"))
                {
                    errors.store(true, Ordering::Relaxed);
                }
                if json {
                    let goal = progress.as_ref().map_or(Json::Null, |goal| {
                        goal.encode(thread.as_deref().unwrap_or_default())
                    });
                    println!(
                        "{}",
                        Json::object([("event", Json::String("goal".into())), ("data", goal)])
                            .compact()
                    );
                }
                if !report
                    && (json || thread.is_some() || progress.as_ref().is_none_or(|p| p.active()))
                {
                    return;
                }
                (
                    "answer",
                    progress
                        .map_or_else(|| t!("agent-goal-empty").to_owned(), |goal| goal.report()),
                )
            }
            AgentEvent::Notice(s) | AgentEvent::Failed(s) => {
                errors.store(true, Ordering::Relaxed);
                ("error", s)
            }
            AgentEvent::Sources(list) => (
                "sources",
                list.into_iter()
                    .map(|(name, url)| format!("{name} {url}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            AgentEvent::Plan(s) => ("plan", s),
            AgentEvent::ReviewReport(report) => {
                if json {
                    println!(
                        "{}",
                        Json::object([
                            ("event", Json::String("review".into())),
                            ("data", report.cli_data()),
                        ])
                        .compact()
                    );
                }
                ("answer", report.text(false))
            }
            AgentEvent::RuntimeRetry(s) => ("retry", s),
            AgentEvent::Usage(n, _) => ("tokens", n.to_string()),
            AgentEvent::Patch(s) => ("diff", s),
            AgentEvent::Thread(id) => ("thread", id),
            AgentEvent::CodexTurnFinished(id) => ("turn", id),
            AgentEvent::Changed(c) => ("changed", c.path),
            AgentEvent::Done => ("done", String::new()),
            _ => return,
        };
        if json {
            let data = if matches!(
                kind,
                "tool_started" | "tool_output" | "tool_result" | "child_state"
            ) {
                Json::parse(&value).unwrap_or(Json::Null)
            } else {
                Json::String(value)
            };
            println!(
                "{}",
                Json::object([("event", Json::String(kind.into())), ("data", data)]).compact()
            );
        } else if kind == "answer" {
            println!("{value}");
        } else if kind == "retry" {
            eprintln!("{} {value}", t!("agent-runtime-retrying"));
        } else if matches!(kind, "error" | "mcp_warning") {
            eprintln!("{value}");
        }
    };
    let plan = prompt.starts_with("/plan ");
    let profile = AgentPermission::load(winc_config::state_path().as_deref(), Some(&root))?;
    let scope = permissions::Scope::new(profile, plan || !approve);
    let ask = move |request: ApprovalRequest| {
        if !approve {
            return Decision::Deny;
        }
        if !use_codex && scope.approves(&request.tool, request.edit.as_deref()) {
            eprintln!(
                "{} · {}",
                t!("agent-permissions-auto-approved"),
                request.title
            );
            return Decision::Allow;
        }
        eprintln!(
            "{}\n{}",
            request.title,
            questions::detail(&request.detail, &request.choices)
        );
        if let Some(interaction) = &request.elicitation {
            if let Some((detail, draft)) = interaction.cli_form() {
                eprintln!("{detail}\n{}\n{draft}", t!("agent-form-cli-hint"));
                loop {
                    let mut answer = String::new();
                    if io::stdin().read_line(&mut answer).is_err() || answer.trim().is_empty() {
                        return Decision::Deny;
                    }
                    if answer.trim() == "/cancel" {
                        return Decision::Cancel;
                    }
                    match interaction.validate_cli_answer(answer.trim()) {
                        Ok(answer) => return Decision::Text(answer),
                        Err(error) => eprintln!("{error}"),
                    }
                }
            }
            if let Some(browser) = interaction.browser() {
                eprintln!("{}\n{}", browser.origin, browser.address());
            }
        }
        if request.tool == "request_input" {
            let mut answer = String::new();
            if io::stdin().read_line(&mut answer).is_ok() && !answer.trim().is_empty() {
                return Decision::Text(answer.trim().into());
            }
            return Decision::Deny;
        }
        if let Some(edit) = &request.edit {
            let before = edit.change.before.as_deref().unwrap_or_default();
            let old = winc_core::diff::lines(before);
            let new = winc_core::diff::lines(&edit.change.after);
            for hunk in winc_core::diff::line_hunks(before, &edit.change.after) {
                eprintln!(
                    "@@ -{},{} +{},{} @@",
                    hunk.old.start + 1,
                    hunk.old.len(),
                    hunk.new.start + 1,
                    hunk.new.len()
                );
                for line in &old[hunk.old] {
                    eprintln!("-{}", line.trim_end_matches('\n'));
                }
                for line in &new[hunk.new] {
                    eprintln!("+{}", line.trim_end_matches('\n'));
                }
            }
        }
        eprint!("\n[y/N] ");
        let _ = io::stderr().flush();
        let mut answer = String::new();
        if io::stdin().read_line(&mut answer).is_ok() && answer.trim().eq_ignore_ascii_case("y") {
            if let Some(browser) = request
                .elicitation
                .as_ref()
                .and_then(|request| request.browser())
                && let Err(error) = crate::system::open_url(browser.address())
            {
                eprintln!("{error}");
                return Decision::Deny;
            }
            Decision::Allow
        } else {
            Decision::Deny
        }
    };
    let (_, rx) = std::sync::mpsc::channel();
    let cancel = Cancel::default();
    let shell = Shell::default();
    let web = prompt.starts_with("/web ");
    let (action, review) = review::route(use_codex, codex::action(prompt.trim())?);
    if matches!(
        action,
        Some(codex::Action::Account(codex::AccountMode::Login))
    ) {
        return Err(t!("agent-account-login-desktop").to_owned());
    }
    if matches!(action, Some(codex::Action::McpLogin(_))) {
        return Err(t!("agent-mcp-login-desktop").to_owned());
    }
    let prompt = if let Some(task) = prompt.strip_prefix("/plan ") {
        format!("Inspect the project read-only and return a plan.\n{task}")
    } else if let Some(task) = prompt.strip_prefix("/web ") {
        format!("Search the web and cite your sources.\n{task}")
    } else {
        prompt
    };
    if use_codex {
        if config_path.is_some() {
            return Err(
                "--config selects a Winc provider. Codex uses its own configuration.".into(),
            );
        }
        let action = if web {
            Some(codex::Action::Web)
        } else {
            action
        };
        if let Err(e) = (codex::Turn {
            session,
            root,
            prompt,
            images: Vec::new(),
            scope,
            action,
            tracking: None,
            goal_commands: None,
            native_review: None,
        })
        .run(&shell, &cancel, rx, &emit, &ask, None)
        {
            emit(AgentEvent::Notice(e));
        }
        emit(AgentEvent::Done);
    } else {
        let goal = match &action {
            Some(codex::Action::Goal(request @ goals::Request::Set { .. })) => {
                Some(AgentGoalProgress::start_builtin(request, None)?)
            }
            Some(codex::Action::Goal(goals::Request::Status)) => {
                emit(AgentEvent::GoalProgress {
                    thread: None,
                    progress: None,
                    report: true,
                });
                emit(AgentEvent::Done);
                return Ok(());
            }
            Some(codex::Action::Goal(_)) => return Err(t!("agent-goal-cli-desktop").to_owned()),
            _ => None,
        };
        let config = match config_path {
            Some(path) => {
                let source = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
                let (config, problems) = winc_config::Config::parse(&source);
                if !problems.is_empty() {
                    return Err(problems.join("\n"));
                }
                config
            }
            None => winc_config::Config::load().0,
        };
        let external = mcp::Plan::new(&config.ai_mcp_servers, Some(&root));
        if let Some(action) = mcp::Action::from(action.as_ref()) {
            let result = external.run_action(
                action,
                Some(&root),
                permissions::Scope::new(profile, false),
                &shell,
                &cancel,
                &emit,
                &ask,
                None,
            );
            emit(AgentEvent::Done);
            return result;
        }
        let service = config
            .ai_project_service(Some(&project))
            .ok_or_else(|| t!("agent-not-configured").to_owned())?;
        let mut endpoint =
            Endpoint::from_service(service).ok_or_else(|| t!("agent-not-configured").to_owned())?;
        crate::credentials::unlock_ai_key(&mut endpoint, service.key_reference())?;
        if let Some(target) = review {
            let result = review::Request::new(target, config.git_path)
                .run(&endpoint, &root, &shell, &cancel, &rx, &emit);
            if let Err(e) = &result {
                emit(AgentEvent::Failed(e.clone()));
            }
            emit(AgentEvent::Done);
            return result;
        }
        if action.is_some() && goal.is_none()
            || web && endpoint.protocol != winc_config::AiProtocol::Responses
        {
            return Err(t!("agent-runtime-required").to_owned());
        }
        let mut tools = tool_defs();
        tools.extend(delegation::definitions());
        if !approve {
            tools.retain(|t| t.name != "request_user_input");
        }
        tools.retain(|t| scope.permits_tool(&t.name));
        if goal.is_some() {
            tools.push(goals::builtin::definition());
        }
        if web {
            tools.push(ToolDef {
                name: "web_search".into(),
                description: "Search the web".into(),
                schema: Json::Null,
            });
        }
        let mut instructions = system_prompt(locale(), Some(&root), None, &tools);
        let files = Files::open(&root, Buffers::new())?;
        for (p, text) in context::guidance(&files, Path::new(".")) {
            instructions.push_str(&format!(
                "\n{}:\n{}",
                p.display(),
                text.chars().take(12000).collect::<String>()
            ));
        }
        let prompt = goal.as_ref().map_or(prompt, |p| p.instruction(false));
        let history = vec![
            ChatMessage::new("system", instructions),
            ChatMessage::new("user", prompt),
        ];
        let (_controls, commands) = std::sync::mpsc::channel();
        let goal = goal.map(|progress| {
            emit(AgentEvent::GoalProgress {
                thread: None,
                progress: Some(progress.clone()),
                report: false,
            });
            goals::builtin::Run::new(progress, commands)
        });
        agent_job(
            job::Job {
                endpoint,
                history,
                root: Some(root),
                buffers: Buffers::new(),
                store: None,
                shell,
                tools,
                mcp: external,
                scope,
                receipts: Vec::new(),
                goal,
                delegation: delegation::Context::default(),
                cancel,
                steering: rx,
            },
            emit,
            ask,
        );
    }
    if failed.load(Ordering::Relaxed) {
        Err("Agent task failed".into())
    } else {
        Ok(())
    }
}
