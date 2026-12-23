//! Noninteractive entry point. Events go to stdout; configuration errors go to stderr.
use super::*;
use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};
use std::sync::atomic::AtomicBool;

mod arguments;
mod journal;

use arguments::{Arguments, Session};
use journal::{Journal, Turn};

fn session_data(id: String, title: String) -> Json {
    Json::object([("id", Json::String(id)), ("title", Json::String(title))])
}

fn json_event(event: &str, data: Json) {
    println!(
        "{}",
        Json::object([("event", Json::String(event.to_owned())), ("data", data)]).compact()
    );
}

fn announce(journal: Option<&Journal>, json: bool) {
    if let Some(journal) = journal {
        let id = journal.id();
        if json {
            json_event("session", session_data(id.to_owned(), journal.title()));
        } else {
            eprintln!("{}", t!("agent-cli-session-saved", id = id));
        }
    }
}

pub(crate) fn run(args: impl Iterator<Item = OsString>) -> Result<(), String> {
    let Some(options) = Arguments::parse(args)? else {
        println!("{}", t!("agent-cli-help"));
        return Ok(());
    };
    let json = options.json;
    let (project, root) = arguments::project(options.directory.clone())?;
    let state = winc_config::state_path();
    if matches!(options.session, Some(Session::List)) {
        let entries = journal::list(state.as_deref(), &project, &root)?;
        if json {
            let data = entries
                .into_iter()
                .map(|(id, title)| session_data(id, title))
                .collect();
            json_event("sessions", Json::Array(data));
        } else {
            for (id, title) in entries {
                println!("{id}\t{title}");
            }
        }
        return Ok(());
    }
    let given = options.read_prompt()?;
    let retry = given.trim() == "/retry";
    if options.outcome.is_some() && !retry {
        return Err(t!("agent-cli-session-outcome").to_owned());
    }
    let saved = match &options.session {
        Some(Session::Save | Session::Resume(_)) => {
            let id = match &options.session {
                Some(Session::Resume(id)) => Some(id.as_str()),
                _ => None,
            };
            Some(Arc::new(Journal::open(
                state.as_deref(),
                &project,
                &root,
                id,
            )?))
        }
        _ => None,
    };
    let journal = saved.as_deref();
    let typed = if retry {
        journal
            .filter(|_| matches!(options.session, Some(Session::Resume(_))))
            .ok_or(t!("agent-retry-unavailable"))?
            .retry_prompt(options.outcome.as_deref())?
    } else {
        given
    };

    let approve = options.interactive && io::stdin().is_terminal();
    let failed = Arc::new(AtomicBool::new(false));
    let output = output(
        json,
        journal.map_or_else(String::new, |j| j.id().to_owned()),
        failed.clone(),
    );
    let (action, review) = review::split_request(commands::request(typed.trim())?);
    let directory = state
        .as_deref()
        .and_then(|state| sessions::project_directory(state, &project));
    let action = match action {
        Some(commands::Request::Memory(request)) => {
            let book = memory::apply(directory.as_deref(), request)?;
            if json {
                json_event("memory", book.records());
            } else {
                println!("{}", book.text());
            }
            return Ok(());
        }
        Some(commands::Request::Hooks(request)) => {
            let plan = hooks::apply(directory.as_deref(), request)?;
            if json {
                json_event("hooks", plan.encode());
            } else {
                println!("{}", plan.text());
            }
            return Ok(());
        }
        other => other,
    };
    let after_hook = retry && journal.is_some_and(Journal::recovering_hook);
    let goal_request = match &action {
        Some(commands::Request::Goal(request)) if !after_hook => Some(request),
        _ => None,
    };
    if let Some(request) = goal_request.filter(|request| !request.starts_run()) {
        let saved_session = journal.filter(|_| matches!(options.session, Some(Session::Resume(_))));
        if !matches!(request, goals::Request::Status) {
            saved_session
                .ok_or(t!("agent-cli-goal-saved"))?
                .manage_goal(request)?;
        }
        announce(saved_session, json);
        output(AgentEvent::GoalProgress {
            progress: saved_session.and_then(Journal::goal),
            report: true,
        });
        output(AgentEvent::Done);
        return Ok(());
    }

    let continuing_goal =
        retry && goal_request.is_some() || matches!(goal_request, Some(goals::Request::Resume));
    let retry_turn = retry || continuing_goal && journal.is_some_and(Journal::recovering_goal);
    let goal = goal_request
        .map(|request| {
            let previous = journal.and_then(Journal::goal);
            let request = if continuing_goal {
                &goals::Request::Resume
            } else {
                request
            };
            AgentGoalProgress::start_builtin(request, previous.as_ref())
        })
        .transpose()?;

    let config = match options.config {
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
    winc_editor::proxy::configure(&config);
    let mcp_action = mcp::Action::from(action.as_ref());
    if matches!(mcp_action, Some(mcp::Action::Login(_))) {
        return Err(t!("agent-mcp-login-desktop").to_owned());
    }
    let web_query = web_search::query(&typed)?;
    let plan = typed.starts_with("/plan ");
    let profile = AgentPermission::load(state.as_deref(), Some(&root))?;
    let scope = permissions::Scope::new(profile, plan || !approve);
    let (endpoint, child_roles) = if mcp_action.is_none() {
        let service = config
            .ai_project_service(Some(&project))
            .ok_or(t!("agent-not-configured"))?;
        let mut endpoint = Endpoint::from_service(service).ok_or(t!("agent-not-configured"))?;
        crate::credentials::unlock_ai_key(&mut endpoint, service.key_reference())?;
        (Some(endpoint), delegation::configured_roles(Some(service)))
    } else {
        (None, delegation::RoleModels::new())
    };
    let web = web_search::Request::select(
        web_query,
        endpoint.as_ref().map(|endpoint| endpoint.protocol),
        config.ai_web_search.as_deref().filter(|_| !retry_turn),
        journal
            .filter(|_| retry_turn)
            .and_then(Journal::recorded_search),
    )?;
    if matches!(action, Some(commands::Request::Compact)) {
        return Err(t!("agent-cli-help").to_owned());
    }
    let prompt = if let Some(goal) = &goal {
        goal.instruction(continuing_goal)
    } else if let Some(task) = typed.strip_prefix("/plan ") {
        format!("Inspect the project read-only and return a plan.\n{task}")
    } else if let Some(task) = web_query {
        format!("Search the web and cite your sources.\n{task}")
    } else {
        typed.clone()
    };
    let recorded = journal.filter(|_| retry_turn).map(Journal::recorded_tools);
    let project_memory = memory::instructions(directory.as_deref());
    let mut external = mcp::Plan::new(&config.ai_mcp_servers, Some(&root));
    let mut schedule = delegation::Schedule::default();
    let (tools, instructions) = if mcp_action.is_some() || review.is_some() {
        (Vec::new(), String::new())
    } else {
        let mut tools = tool_defs();
        let vision = config
            .ai_project_service(Some(&project))
            .and_then(winc_config::AiService::accepts_images);
        if vision == Some(false) {
            if let Some(journal) = journal {
                journal.ensure_text_history()?;
            }
        } else if approve && !scope.read_only() {
            visual::offer(&mut tools, None);
        }
        tools.extend(delegation::definitions());
        if goal.is_some() {
            tools.push(goals::builtin::definition());
        }
        if web_query.is_some() && web.is_none() {
            tools.push(web_search::definition());
        }
        tools.retain(|tool| {
            scope.permits_tool(&tool.name)
                && (approve || tool.name.as_ref() != "request_user_input")
                && recorded
                    .as_ref()
                    .is_none_or(|saved| saved.iter().any(|name| name == tool.name.as_ref()))
        });
        external = external.permitted(None, recorded.as_deref());
        let files = Files::open(&root, Buffers::new())?;
        let guidance = context::guidance(&files, Path::new("."));
        let task = if retry_turn || continuing_goal || web_query.is_some() {
            ""
        } else if let Some(goal) = &goal {
            &goal.objective
        } else {
            typed.strip_prefix("/plan ").unwrap_or(&typed)
        };
        schedule = delegation::Schedule::prepare(
            config.ai_agent,
            task,
            plan,
            guidance
                .iter()
                .any(|(_, text)| delegation::forbids_children(text)),
            &mut tools,
        );
        let mut instructions = system_prompt(locale(), Some(&root), None, &tools);
        memory::append(&mut instructions, &project_memory);
        for (path, text) in guidance {
            instructions.push_str(&format!(
                "\n{}:\n{}",
                path.display(),
                text.chars().take(12000).collect::<String>()
            ));
        }
        (tools, instructions)
    };
    external.web = web.clone();
    let hook_plan = if scope.read_only() || review.is_some() || mcp_action.is_some() {
        hooks::Plan::default()
    } else {
        hooks::Plan::load(directory.as_deref())
    };
    let turn = match journal {
        Some(journal) => journal.prepare(
            &typed,
            &prompt,
            &instructions,
            &tools,
            retry_turn,
            goal.as_ref(),
            hook_plan,
            web,
        )?,
        None => Turn::once(instructions, prompt, hook_plan),
    };
    announce(journal, json);

    let store = journal.map(Journal::store);
    let archive = saved.clone();
    let update = logs::capture(store.clone(), move |event| {
        if let Some(journal) = &archive {
            journal.update(event);
        }
    });
    let has_session = journal.is_some();
    let emit = move |event: AgentEvent| {
        if has_session {
            update(event.clone());
        }
        output(event);
    };
    let approvals = saved.clone();
    let ask = move |request: ApprovalRequest| {
        let automatic = approve && scope.approves(&request);
        let decision = terminal_decision(&request, approve, automatic);
        if matches!(decision, Decision::Allow)
            && let Some(journal) = &approvals
        {
            journal.authorize(&request, automatic)
        } else {
            decision
        }
    };
    let (_, steering) = std::sync::mpsc::channel();
    let shell = Shell::default();
    let result = if let Some(action) = mcp_action {
        let result = external.run_action(
            action,
            Some(&root),
            permissions::Scope::new(profile, false),
            &shell,
            &turn.cancel,
            &emit,
            &ask,
            store.as_ref(),
        );
        if has_session && let Err(error) = &result {
            emit(AgentEvent::Failed(error.clone()));
        }
        emit(AgentEvent::Done);
        result
    } else {
        let endpoint = endpoint.expect("model command must resolve a provider");
        if let Some(target) = review {
            let request = match journal {
                Some(journal) => journal
                    .review_request(target, config.git_path, retry_turn)
                    .with_memory(project_memory),
                None => review::Request::new(target, config.git_path, project_memory),
            };
            let result = request.run(&endpoint, &root, &shell, &turn.cancel, &steering, &emit);
            if let Err(error) = &result {
                emit(AgentEvent::Failed(error.clone()));
            }
            emit(AgentEvent::Done);
            result
        } else {
            let (_controls, commands) = std::sync::mpsc::channel();
            let goal = goal.map(|progress| {
                emit(AgentEvent::GoalProgress {
                    progress: Some(progress.clone()),
                    report: false,
                });
                goals::builtin::Run::new(progress, commands)
            });
            agent_job(
                job::Job {
                    endpoint,
                    history: turn.history,
                    root: Some(root),
                    buffers: Buffers::new(),
                    store: None,
                    shell,
                    tools,
                    mcp: external,
                    scope,
                    receipts: turn.receipts,
                    hooks: turn.hooks,
                    goal,
                    delegation: delegation::Context::default()
                        .with_schedule(schedule)
                        .with_roles(child_roles)
                        .with_memory(project_memory),
                    cancel: turn.cancel,
                    steering,
                },
                emit,
                ask,
            );
            Ok(())
        }
    };
    if let Some(journal) = journal {
        journal.finish()?;
    }
    result?;
    if failed.load(Ordering::Relaxed) {
        Err("Agent task failed".into())
    } else {
        Ok(())
    }
}

fn output(
    json: bool,
    session: String,
    errors: Arc<AtomicBool>,
) -> impl Fn(AgentEvent) + Send + Sync + 'static {
    move |event: AgentEvent| {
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
            AgentEvent::GoalProgress { progress, report } => {
                if progress
                    .as_ref()
                    .is_some_and(|p| matches!(p.status.as_str(), "blocked" | "budgetLimited"))
                {
                    errors.store(true, Ordering::Relaxed);
                }
                if json {
                    let goal = progress
                        .as_ref()
                        .map_or(Json::Null, |goal| goal.encode(&session));
                    println!(
                        "{}",
                        Json::object([("event", Json::String("goal".into())), ("data", goal)])
                            .compact()
                    );
                }
                if !report && (json || progress.as_ref().is_none_or(|p| p.active())) {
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
            AgentEvent::ModelRetry(s) => ("retry", s),
            AgentEvent::Usage(n) => ("tokens", n.to_string()),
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
        } else if kind == "sources" {
            println!("\n{}\n{value}", t!("agent-sources"));
        } else if kind == "retry" {
            eprintln!("{} {value}", t!("agent-model-retrying"));
        } else if matches!(kind, "error" | "mcp_warning") {
            eprintln!("{value}");
        }
    }
}

fn terminal_decision(request: &ApprovalRequest, approve: bool, automatic: bool) -> Decision {
    if !approve {
        return Decision::Deny;
    }
    if automatic {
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
}
