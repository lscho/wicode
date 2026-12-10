use super::*;
use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
use crate::layout::agent::HistoryAction;
use std::io::Write;
use std::net::{SocketAddr, TcpListener, TcpStream};

fn configured(address: SocketAddr) -> winc_config::Config {
    winc_config::Config {
        ai_base_url: Some(format!("http://{address}/v1")),
        ai_model: Some("child-fixture".into()),
        ai_timeout: Some(10),
        ..Default::default()
    }
}

fn open(root: &Path, state: &Path, address: SocketAddr) -> App {
    let mut app = blank_app(true);
    app.config = configured(address);
    app.store.state_path = Some(state.join("state.json"));
    app.open_folder_now(root);
    app.show_agent_tab();
    app.terminal.width = 330.0;
    app
}

fn role(message: &Json) -> &str {
    message.get("role").and_then(Json::as_str).unwrap_or("")
}

fn payload(message: &Json) -> &str {
    message.get("content").and_then(Json::as_str).unwrap_or("")
}

fn child_task(messages: &[Json]) -> Option<&str> {
    payload(messages.first()?)
        .contains("You are a delegated investigator.")
        .then(|| {
            messages
                .iter()
                .find(|message| role(message) == "user")
                .map_or("", payload)
        })
}

fn send(conn: &mut TcpStream, delta: &Json, tokens: usize, finished: bool) {
    let mut data = format!(
        "data: {{\"choices\":[{{\"delta\":{}}}]}}\n\ndata: {{\"choices\":[],\"usage\":{{\"total_tokens\":{tokens}}}}}\n\n",
        delta.compact(),
    );
    if finished {
        data.push_str("data: [DONE]\n\n");
    }
    write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}", data.len()).unwrap();
}

fn answer(text: &str) -> Json {
    Json::object([("content", Json::String(text.into()))])
}

fn calls(calls: &[(&str, &str, &str)]) -> Json {
    Json::object([(
        "tool_calls",
        Json::Array(
            calls
                .iter()
                .enumerate()
                .map(|(index, (id, name, args))| {
                    Json::object([
                        ("id", Json::String((*id).into())),
                        ("index", Json::Number(index as f64)),
                        (
                            "function",
                            Json::object([
                                ("name", Json::String((*name).into())),
                                ("arguments", Json::String((*args).into())),
                            ]),
                        ),
                    ])
                })
                .collect(),
        ),
    )])
}

#[cfg(target_os = "macos")]
#[test]
fn writable_child_changes_stay_in_the_worktree_until_a_current_patch_is_applied() {
    use std::fs;
    use std::process::Command;
    let data = tempfile::tempdir().unwrap();
    let project = data.path().canonicalize().unwrap().join("project");
    fs::create_dir(&project).unwrap();
    let path = project.join("code.txt");
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    fs::write(&path, "committed\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.test",
        "commit",
        "-qm",
        "start",
    ]);
    fs::write(&path, "staged\n").unwrap();
    git(&["add", "code.txt"]);
    fs::write(&path, "saved workspace content\n").unwrap();
    let index = git(&["diff", "--cached", "--binary"]);

    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let source = path.clone();
    let (stop, until) = mpsc::channel();
    let fixture = std::thread::spawn(move || {
        let mut workers = 0;
        crate::app::agent::test_server::serve_requests(server, until, |conn, body| {
            let data = Json::parse(&body).unwrap();
            let messages = data.get("messages").unwrap().as_array().unwrap();
            let system = payload(&messages[0]);
            let response = if system.contains("delegated worker in an isolated worktree") {
                assert_eq!(
                    fs::read_to_string(&source).unwrap(),
                    "saved workspace content\n"
                );
                let delta = match workers {
                    0 => {
                        assert!(body.contains("Write code in isolation"));
                        calls(&[(
                            "child-write",
                            "write_file",
                            r#"{"path":"code.txt","content":"from child\n"}"#,
                        )])
                    }
                    1 => {
                        assert!(body.contains("Saved to disk."));
                        calls(&[(
                            "child-check",
                            "run_command",
                            r#"{"command":"grep -qx 'from child' code.txt && printf 'verified\n' > validation.txt"}"#,
                        )])
                    }
                    2 => {
                        assert!(body.contains("exit 0"), "{body}");
                        calls(&[(
                            "try-broader-scope",
                            "run_command",
                            r#"{"command":"touch out-of-scope","sandbox_permissions":"require_escalated"}"#,
                        )])
                    }
                    3 => {
                        assert!(messages.iter().any(|message| {
                            role(message) == "tool"
                                && payload(message)
                                    == permissions::Scope::new(
                                        AgentPermission::WorkspaceWrite,
                                        false,
                                    )
                                    .blocked_reason()
                        }));
                        answer("已更新 code.txt，并已运行本地检查。")
                    }
                    _ => panic!("unexpected child request"),
                };
                workers += 1;
                delta
            } else if messages.len() == 2 {
                assert!(body.contains("\"workspace\"") && body.contains("\"worktree\""));
                calls(&[
                    (
                        "denied-child",
                        SPAWN,
                        r#"{"name":"拒绝的任务","task":"Never start","workspace":"worktree"}"#,
                    ),
                    (
                        "writable-child",
                        SPAWN,
                        r#"{"name":"整理示例","task":"Write code in isolation","workspace":"worktree"}"#,
                    ),
                ])
            } else {
                answer("子任务已完成，可以审阅工作树补丁。")
            };
            send(conn, &response, 12, true);
        });
        workers
    });
    let mut app = open(&project, data.path(), address);
    let endpoint = Endpoint::from_config(&app.config).unwrap();
    let tools = app.agent_tools(None);
    let prompt = "Delegate a local edit";
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: prompt.into(),
    });
    let (turn, cancel) = app.agent.chat.begin();
    let delegation = app
        .agent
        .chat
        .delegation_context(false)
        .with_worktrees(&app);
    let (tx, events) = mpsc::channel();
    let approvals = std::cell::Cell::new(0);
    agent_job(
        job::Job {
            endpoint,
            root: Some(project.clone()),
            history: vec![
                ChatMessage::new("system", "Use child tasks."),
                ChatMessage::new("user", prompt),
            ],
            buffers: Buffers::new(),
            tools,
            scope: permissions::Scope::default(),
            shell: Shell::default(),
            store: None,
            mcp: mcp::Plan::default(),
            receipts: Vec::new(),
            hooks: hooks::Plan::default(),
            goal: None,
            delegation,
            cancel,
            steering: mpsc::channel().1,
        },
        move |event| tx.send(event).unwrap(),
        |approval| {
            assert_eq!(approval.tool, SPAWN);
            approvals.set(approvals.get() + 1);
            if approval.call_id == "denied-child" {
                Decision::Deny
            } else {
                Decision::Allow
            }
        },
    );
    for event in events {
        app.agent_update(turn, event);
    }
    stop.send(()).unwrap();
    assert_eq!(fixture.join().unwrap(), 4);
    assert_eq!(approvals.get(), 2);
    assert_eq!(
        app.agent
            .chat
            .messages
            .iter()
            .filter(|message| {
                message.text == "子任务已完成，可以审阅工作树补丁。"
            })
            .count(),
        1
    );
    assert_eq!(
        git(&["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        2
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "saved workspace content\n"
    );
    assert!(!project.join("validation.txt").exists());
    let (row, child) = app
        .agent
        .chat
        .messages
        .iter()
        .enumerate()
        .find_map(|(row, message)| {
            let Role::Tool(tool) = &message.role else {
                return None;
            };
            Some((row, tool.history.delegated.clone()?))
        })
        .unwrap();
    assert_eq!(child.status, Status::Completed);
    let worktree = &child.workspace.as_ref().unwrap().tree.cwd;
    assert!(!worktree.join("out-of-scope").exists());
    assert_eq!(
        fs::read_to_string(worktree.join("validation.txt")).unwrap(),
        "verified\n"
    );
    app.save_agent_chat();
    drop(app);

    let mut app = open(&project, data.path(), address);
    assert_eq!(
        app.review_child_worktree(&child.id, true),
        Err(t!("agent-delegation-preview-first").to_owned())
    );
    paint(&mut app);
    if let Some(group) = app.agent.chat.layout.groups.at(row) {
        activity::toggle_group(&mut app, group.start);
    }
    let toggle = app
        .hits
        .agent
        .history
        .iter()
        .find(|(_, action)| *action == HistoryAction::Toggle(row))
        .unwrap()
        .0;
    click(
        &mut app,
        (toggle.x + toggle.w / 2.0, toggle.y + toggle.h / 2.0),
    );
    paint(&mut app);
    shoot_if_asked(&mut app, "agent-child-worktree");
    let review = app
        .hits
        .agent
        .history
        .iter()
        .find(|(_, action)| {
            matches!(action,
        HistoryAction::ChildPatch { id, apply: false } if id.as_ref() == child.id)
        })
        .unwrap()
        .0;
    click(
        &mut app,
        (review.x + review.w / 2.0, review.y + review.h / 2.0),
    );
    assert!(app.editor.active().unwrap().readonly_reason().is_some());
    assert!(app.agent.chat.child_preview.is_some());
    fs::write(worktree.join("code.txt"), "later child edit\n").unwrap();
    app.review_child_worktree(&child.id, true).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "saved workspace content\n"
    );
    assert!(!project.join("validation.txt").exists());
    app.review_child_worktree(&child.id, false).unwrap();
    fs::write(&path, "local conflict\n").unwrap();
    app.review_child_worktree(&child.id, true).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "local conflict\n");
    assert!(!project.join("validation.txt").exists());
    fs::write(&path, "saved workspace content\n").unwrap();
    app.review_child_worktree(&child.id, true).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "later child edit\n");
    assert_eq!(
        fs::read_to_string(project.join("validation.txt")).unwrap(),
        "verified\n"
    );
    assert_eq!(git(&["diff", "--cached", "--binary"]), index);
    assert_eq!(app.agent_root(), Some(project.as_path()));
}

#[test]
fn configured_models_and_guidance_reach_the_child_from_a_narrow_history_card() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (entered, child_entered) = mpsc::channel();
    let (stop, until) = mpsc::channel();
    let fixture = std::thread::spawn(move || {
        let mut parent = 0;
        let mut child = 0;
        crate::app::agent::test_server::serve_requests(listener, until, |conn, body| {
            let request = Json::parse(&body).unwrap();
            let messages = request.get("messages").unwrap().as_array().unwrap();
            if child_task(messages).is_some() {
                assert_eq!(
                    request.get("model").and_then(Json::as_str),
                    Some("child-model")
                );
                assert_eq!(
                    request.get("reasoning_effort").and_then(Json::as_str),
                    Some("high")
                );
                let tools = request.get("tools").unwrap().compact();
                assert!(!tools.contains(SEND) && !tools.contains("run_command"));
                if child == 0 {
                    entered.send(conn.try_clone().unwrap()).unwrap();
                } else {
                    assert!(
                        messages
                            .iter()
                            .any(|m| payload(m) == "Compare the assertions too.")
                    );
                    assert!(messages.iter().any(|m| payload(m) == "检查边界条件。"));
                    send(conn, &answer("Both instructions checked."), 8, true);
                }
                child += 1;
                return;
            }
            assert_eq!(
                request.get("model").and_then(Json::as_str),
                Some("child-fixture")
            );
            let tools = request.get("tools").unwrap().compact();
            assert!(tools.contains("审查") && !tools.contains("other-channel"));
            match parent {
                0 => send(
                    conn,
                    &calls(&[
                        (
                            "start",
                            SPAWN,
                            r#"{"task":"Inspect the fixture","role":"审查"}"#,
                        ),
                        (
                            "other",
                            SPAWN,
                            r#"{"task":"Check elsewhere","role":"other-channel"}"#,
                        ),
                    ]),
                    11,
                    true,
                ),
                1 => {
                    let tool_result = |id| {
                        messages
                            .iter()
                            .find(|m| m.get("tool_call_id").and_then(Json::as_str) == Some(id))
                            .map(payload)
                            .unwrap()
                    };
                    assert_eq!(
                        tool_result("other"),
                        t!("agent-delegation-role-unavailable")
                    );
                    let work = Json::parse(tool_result("start")).unwrap();
                    let args = Json::object([
                        ("id", work.get("id").unwrap().clone()),
                        (
                            "message",
                            Json::String("Compare the assertions too.".into()),
                        ),
                    ])
                    .compact();
                    send(conn, &calls(&[("guide", SEND, &args)]), 12, true);
                }
                2 => send(
                    conn,
                    &calls(&[("wait", WAIT, r#"{"timeout_seconds":10}"#)]),
                    9,
                    true,
                ),
                3 => {
                    assert!(body.contains("Both instructions checked."));
                    send(conn, &answer("Findings received."), 9, true);
                }
                _ => panic!("unexpected parent request"),
            }
            parent += 1;
        });
        (parent, child)
    });

    let mut app = open(&root, state.path(), address);
    let mut provider = winc_config::AiProvider::new(
        "project".into(),
        winc_config::AiProtocol::ChatCompletions,
        format!("http://{address}/v1"),
    );
    provider.models = vec!["child-fixture".into(), "child-model".into()];
    provider.model = Some("child-fixture".into());
    provider
        .agent_roles
        .insert("审查".into(), "child-model".into());
    provider
        .agent_roles
        .insert("other-channel".into(), "unlisted-model".into());
    provider
        .model_efforts
        .insert("child-model".into(), ThinkingLevel::High);
    let mut other = winc_config::AiProvider::new(
        "other".into(),
        winc_config::AiProtocol::ChatCompletions,
        "https://example.invalid/v1".into(),
    );
    other.models.push("unlisted-model".into());
    app.config.ai_providers = vec![other, provider];
    app.config
        .ai_project_providers
        .insert(root.to_str().unwrap().into(), "project".into());
    let service = app.agent_service();
    let endpoint = Endpoint::from_service(service.unwrap()).unwrap();
    let roles = configured_roles(service);
    assert_eq!(roles.keys().collect::<Vec<_>>(), ["审查"]);
    let (turn, cancel) = app.agent.chat.begin();
    let (emit, events) = mpsc::channel();
    let mut tools = tool_defs();
    tools.extend(definitions());
    let history = vec![
        ChatMessage::new("system", system_prompt(locale(), Some(&root), None, &tools)),
        ChatMessage::new("user", "Delegate the inspection."),
    ];
    let worker = std::thread::spawn(move || {
        agent_job(
            job::Job {
                endpoint,
                history,
                root: Some(root),
                buffers: Buffers::new(),
                store: None,
                shell: Shell::default(),
                tools,
                mcp: mcp::Plan::default(),
                scope: permissions::Scope::default(),
                receipts: vec![],
                hooks: hooks::Plan::default(),
                goal: None,
                delegation: Context::default().with_roles(roles),
                cancel,
                steering: mpsc::channel().1,
            },
            move |event| emit.send(event).unwrap(),
            |_| Decision::Deny,
        )
    });
    let mut pending = child_entered.recv_timeout(Duration::from_secs(5)).unwrap();
    loop {
        let event = events.recv_timeout(Duration::from_secs(5)).unwrap();
        let queued = matches!(&event, AgentEvent::Result { id, status: ToolStatus::Done, .. } if id == "guide");
        app.agent_update(turn, event);
        if queued {
            break;
        }
    }
    let row = app.agent.chat.messages.iter().position(|message| {
        matches!(&message.role, Role::Tool(tool) if tool.call.id == "start" && !tool.expanded)
    }).unwrap();
    app.agent.chat.input.set_text("keep my unsent draft");
    paint(&mut app);
    let rect = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(rect, action)| (*action == HistoryAction::Toggle(row)).then_some(*rect))
        .unwrap();
    click(&mut app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    paint(&mut app);
    let rect = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(rect, action)| matches!(action, HistoryAction::GuideChild(_)).then_some(*rect))
        .unwrap();
    shoot_if_asked(&mut app, "agent-child-guidance");
    click(&mut app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    assert!(matches!(
        app.bars.prompt_kind,
        crate::app::PromptKind::AgentChildGuidance { .. }
    ));
    app.bars
        .goto_input
        .as_mut()
        .unwrap()
        .set_text("检查边界条件。");
    app.submit_prompt();
    assert_eq!(app.agent.chat.input.text(), "keep my unsent draft");
    send(
        &mut pending,
        &answer("Waiting for further details."),
        7,
        true,
    );

    loop {
        let event = events.recv_timeout(Duration::from_secs(5)).unwrap();
        let done = matches!(event, AgentEvent::Done);
        app.agent_update(turn, event);
        if done {
            break;
        }
    }
    let Role::Tool(tool) = &app.agent.chat.messages[row].role else {
        panic!("expected child")
    };
    let child = Snapshot::decode(&tool.history.delegated.as_ref().unwrap().encode()).unwrap();
    assert_eq!(child.status, Status::Completed);
    assert_eq!(child.role_label().as_deref(), Some("审查 · child-model"));
    assert!(child.preview().contains("检查边界条件。"));
    assert!(app.agent.chat.child_controls.is_empty());
    worker.join().unwrap();
    stop.send(()).unwrap();
    assert_eq!(fixture.join().unwrap(), (4, 2));
}

#[test]
fn parallel_delegation_uses_unsaved_buffers_and_survives_retry_and_reopen() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let source = root.join("first.rs");
    std::fs::write(&source, "const LIMIT: u32 = 10;\n").unwrap();
    std::fs::write(root.join("notes.md"), "module beta notes\n").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, until) = mpsc::channel();
    let serve = std::thread::spawn(move || {
        let mut parent = 0;
        let mut simultaneous: Vec<(String, TcpStream)> = Vec::new();
        let mut checked = 0;
        let mut child_requests = 0;
        crate::app::agent::test_server::serve_requests(listener, until, |conn, body| {
            let data = Json::parse(&body).unwrap();
            let messages = data.get("messages").unwrap().as_array().unwrap();
            if let Some(task) = child_task(messages) {
                child_requests += 1;
                let tools = data.get("tools").unwrap().compact();
                assert!(tools.contains("\"name\":\"read_file\""));
                assert!(
                    ["write_file", "run_command", SPAWN, WAIT]
                        .iter()
                        .all(|name| !tools.contains(&format!("\"name\":\"{name}\"")))
                );
                if !messages.iter().any(|m| role(m) == "tool") {
                    // The first child cannot finish until the second request has arrived.
                    simultaneous.push((task.to_owned(), conn.try_clone().unwrap()));
                    if simultaneous.len() == 2 {
                        for (name, mut conn) in simultaneous.drain(..) {
                            let tools = if name == "Check alpha" {
                                calls(&[
                                    ("read-alpha", "read_file", r#"{"path":"first.rs"}"#),
                                    (
                                        "forged",
                                        "write_file",
                                        r#"{"path":"first.rs","content":"forged write"}"#,
                                    ),
                                ])
                            } else {
                                calls(&[("read-beta", "read_file", r#"{"path":"notes.md"}"#)])
                            };
                            send(&mut conn, &tools, 12, true);
                        }
                    }
                } else {
                    checked += 1;
                    let result = if task == "Check alpha" {
                        assert!(body.contains("LIMIT: u32 = 42"));
                        assert!(messages.iter().any(|m| {
                            m.get("tool_call_id").and_then(Json::as_str) == Some("forged")
                                && payload(m)
                                    == permissions::Scope::default()
                                        .as_read_only()
                                        .blocked_reason()
                        }));
                        "**Alpha verified**\n\n```rust\nconst LIMIT: u32 = 42;\n```"
                    } else {
                        assert!(body.contains("module beta notes"));
                        "Beta evidence received."
                    };
                    send(conn, &answer(result), 16, true);
                }
                return;
            }
            match parent {
                0 => send(
                    conn,
                    &calls(&[
                        (
                            "dispatch-alpha",
                            SPAWN,
                            r#"{"name":"核对上限","task":"Check alpha"}"#,
                        ),
                        (
                            "dispatch-beta",
                            SPAWN,
                            r#"{"name":"核对文档","task":"Check beta"}"#,
                        ),
                    ]),
                    20,
                    true,
                ),
                1 => {
                    assert_eq!(messages.iter().filter(|m| role(m) == "tool").count(), 2);
                    send(
                        conn,
                        &calls(&[("wait-first", WAIT, r#"{"timeout_seconds":6}"#)]),
                        15,
                        true,
                    )
                }
                2 => {
                    assert!(body.contains("Alpha verified") && body.contains("Beta evidence"));
                    send(
                        conn,
                        &answer("Interrupted before the final answer."),
                        0,
                        false,
                    );
                }
                3 => send(
                    conn,
                    &calls(&[(
                        "re-dispatch",
                        SPAWN,
                        r#"{"name":"核对上限","task":"Check alpha"}"#,
                    )]),
                    11,
                    true,
                ),
                4 => {
                    assert!(body.contains("Alpha verified"));
                    send(conn, &calls(&[("wait-again", WAIT, r#"{}"#)]), 12, true);
                }
                5 => {
                    assert!(body.contains("Alpha verified") && body.contains("Beta evidence"));
                    send(conn, &answer("两个子任务的结果已汇总。"), 15, true);
                }
                _ => panic!("unexpected parent request"),
            }
            parent += 1;
        });
        (parent, child_requests, checked)
    });

    let mut app = open(&root, state.path(), address);
    app.open_path(&source);
    app.run(winc_editor::Command::SelectAll);
    app.run(winc_editor::Command::Insert(
        "const LIMIT: u32 = 42;\n".into(),
    ));
    assert!(app.editor.active().unwrap().is_dirty());
    app.agent
        .chat
        .input
        .set_text("让两个子任务独立核对上限与文档。");
    app.submit_agent();
    assert!(app.agent.chat.retry_row().is_some());
    let session = app.agent.chat.session_id().to_owned();
    drop(app);

    let mut app = open(&root, state.path(), address);
    app.open_agent_chat(&session).unwrap();
    assert!(app.agent_local_command("/retry"));
    assert!(app.agent.chat.retry_row().is_none());
    assert!(
        app.agent
            .chat
            .messages
            .iter()
            .any(|m| m.text == "两个子任务的结果已汇总。")
    );
    assert_eq!(app.agent.chat.session_id(), session);
    let first_match = |row: &Message| matches!(&row.role, Role::Tool(tool) if tool.history.delegated.as_ref().is_some_and(|child| child.name == "核对上限"));
    let rows: Vec<_> = app
        .agent
        .chat
        .messages
        .iter()
        .enumerate()
        .filter(|(_, row)| first_match(row))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(rows.len(), 2);
    let [first, repeated] = [rows[0], rows[1]].map(|i| match &app.agent.chat.messages[i].role {
        Role::Tool(t) => t.history.delegated.as_ref().unwrap().clone(),
        _ => unreachable!(),
    });
    assert_eq!(first.id, repeated.id);
    assert!(repeated.reused && !first.reused);
    assert_eq!(repeated.status, Status::Completed);
    paint(&mut app);
    let group = app.agent.chat.layout.groups.at(rows[1]).unwrap();
    assert!(!group.open);
    activity::toggle_group(&mut app, group.start);
    let rect = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(rect, hit)| (hit == &HistoryAction::Toggle(rows[1])).then_some(*rect))
        .unwrap();
    click(&mut app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    paint(&mut app);
    let href = format!("{LINK}{}", repeated.id);
    let rect = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(rect, hit)| {
            matches!(hit, HistoryAction::Link(url) if url.as_ref() == href).then_some(*rect)
        })
        .unwrap();
    shoot_if_asked(&mut app, "agent-delegation-history");
    click(&mut app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    let doc = app.editor.active().unwrap();
    let Some(winc_editor::Reading::Ready(preview)) = &doc.reading else {
        panic!("expected the child reading tab")
    };
    assert!(
        preview.contains("Alpha verified")
            && preview.contains("```rust")
            && preview.contains("<details>")
    );
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        "const LIMIT: u32 = 10;\n"
    );
    assert_eq!(app.agent.chat.session_id(), session);
    app.wait_for_markdown();
    shoot_if_asked(&mut app, "agent-delegation-child-document");
    assert!(app.agent_local_command("/subagents"));
    paint(&mut app);
    assert_eq!(app.hits.agent.child_targets.len(), 2);
    let beta = app
        .agent_child_choices()
        .into_iter()
        .position(|(label, _)| label.starts_with("核对文档"))
        .unwrap();
    let rect = app
        .hits
        .agent
        .menu
        .iter()
        .find_map(|(rect, (kind, row))| {
            (*kind == AgentMenuKind::Subagents && *row == beta).then_some(*rect)
        })
        .unwrap();
    click(&mut app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    assert!(
        matches!(&app.editor.active().unwrap().reading, Some(winc_editor::Reading::Ready(text)) if text.contains("Beta evidence received."))
    );
    stop.send(()).unwrap();
    assert_eq!(serve.join().unwrap(), (6, 4, 2));
}

#[test]
fn parent_stop_cancels_an_inflight_child_and_preserves_a_failed_sibling() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = Endpoint::from_config(&configured(server.local_addr().unwrap())).unwrap();
    let (stop, until) = mpsc::channel();
    let (entered, child_entered) = mpsc::channel();
    let fixture = std::thread::spawn(move || {
        let mut stalled = None;
        let mut parent = 0;
        crate::app::agent::test_server::serve_requests(server, until, |conn, body| {
            let data = Json::parse(&body).unwrap();
            let messages = data.get("messages").unwrap().as_array().unwrap();
            match child_task(messages) {
                Some("Slow child") => {
                    stalled = Some(conn.try_clone().unwrap());
                    entered.send(()).unwrap();
                }
                Some("Interrupted child") => send(conn, &answer("Partial child text"), 0, false),
                Some(task) => panic!("unexpected task {task}"),
                None => {
                    if parent == 0 {
                        send(
                            conn,
                            &calls(&[
                                ("slow", SPAWN, r#"{"task":"Slow child"}"#),
                                ("broken", SPAWN, r#"{"task":"Interrupted child"}"#),
                            ]),
                            10,
                            true,
                        );
                    } else {
                        send(
                            conn,
                            &calls(&[("wait-slow", WAIT, r#"{"timeout_seconds":15}"#)]),
                            10,
                            true,
                        );
                    }
                    parent += 1;
                }
            }
        });
        drop(stalled);
    });
    let cancel = Cancel::default();
    let (emit, events) = mpsc::channel();
    let parent = cancel.clone();
    let thread = std::thread::spawn(move || {
        let tools = tool_defs()
            .into_iter()
            .chain(definitions())
            .collect::<Vec<_>>();
        let prompt = system_prompt(locale(), Some(&root), None, &tools);
        agent_job(
            job::Job {
                endpoint,
                history: vec![
                    ChatMessage::new("system", prompt),
                    ChatMessage::new("user", "Inspect independently."),
                ],
                root: Some(root),
                buffers: Buffers::new(),
                store: None,
                shell: Shell::default(),
                tools,
                mcp: mcp::Plan::default(),
                scope: permissions::Scope::default(),
                receipts: vec![],
                hooks: hooks::Plan::default(),
                goal: None,
                delegation: Context::default(),
                cancel: parent,
                steering: mpsc::channel().1,
            },
            move |e| emit.send(e).unwrap(),
            |_| Decision::Deny,
        );
    });
    child_entered.recv_timeout(Duration::from_secs(5)).unwrap();
    let mut snapshots = BTreeMap::new();
    loop {
        let AgentEvent::Delegated { snapshot, .. } =
            events.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            continue;
        };
        let failed = snapshot.status == Status::Failed;
        snapshots.insert(snapshot.task.clone(), snapshot);
        if failed {
            break;
        }
    }
    cancel.cancel();
    loop {
        match events.recv_timeout(Duration::from_secs(5)).unwrap() {
            AgentEvent::Delegated { snapshot, .. } => {
                snapshots.insert(snapshot.task.clone(), snapshot);
            }
            AgentEvent::Done => break,
            _ => {}
        }
    }
    assert_eq!(snapshots["Slow child"].status, Status::Cancelled);
    assert_eq!(snapshots["Interrupted child"].status, Status::Failed);
    assert!(
        snapshots["Interrupted child"]
            .preview()
            .contains("Partial child text")
    );
    thread.join().unwrap();
    stop.send(()).unwrap();
    fixture.join().unwrap();
}

#[test]
fn automatic_collection_delivers_child_evidence_before_a_parent_finishes() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, until) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let mut parent = 0;
        crate::app::agent::test_server::serve_requests(listener, until, |conn, body| {
            let data = Json::parse(&body).unwrap();
            let messages = data.get("messages").unwrap().as_array().unwrap();
            if child_task(messages).is_some() {
                send(conn, &answer("Independent evidence is ready."), 10, true);
                return;
            }
            match parent {
                0 => send(
                    conn,
                    &calls(&[(
                        "delegate",
                        SPAWN,
                        r#"{"task":"Check the service contract"}"#,
                    )]),
                    10,
                    true,
                ),
                1 => send(conn, &answer("The contract check has started."), 11, true),
                2 => {
                    assert!(
                        payload(messages.last().unwrap())
                            .contains("Independent evidence is ready.")
                    );
                    send(
                        conn,
                        &answer("The parent incorporated the evidence."),
                        12,
                        true,
                    );
                }
                _ => panic!("unexpected additional parent request"),
            }
            parent += 1;
        });
        parent
    });
    let mut app = open(&root, state.path(), address);
    app.agent
        .chat
        .input
        .set_text("Review the service contract.");
    app.submit_agent();
    assert!(
        app.agent
            .chat
            .messages
            .iter()
            .any(|m| m.text == "The parent incorporated the evidence.")
    );
    assert_eq!(
        app.agent
            .chat
            .messages
            .iter()
            .filter(|m| m.is_user())
            .count(),
        1
    );
    stop.send(()).unwrap();
    assert_eq!(server.join().unwrap(), 3);
}

#[test]
fn child_model_usage_counts_toward_the_parent_goal_budget() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, until) = mpsc::channel();
    let fixture = std::thread::spawn(move || {
        let mut parent = 0;
        let mut child = None;
        crate::app::agent::test_server::serve_requests(listener, until, |conn, body| {
            let data = Json::parse(&body).unwrap();
            let messages = data.get("messages").unwrap().as_array().unwrap();
            if child_task(messages).is_some() {
                if parent == 2 {
                    send(conn, &answer("Child checkpoint checked."), 20, true);
                } else {
                    child = Some(conn.try_clone().unwrap());
                }
                return;
            }
            match parent {
                0 => send(
                    conn,
                    &calls(&[("dispatch", SPAWN, r#"{"task":"Verify the checkpoint"}"#)]),
                    10,
                    true,
                ),
                1 => {
                    send(conn, &calls(&[("wait", WAIT, r#"{}"#)]), 5, true);
                    if let Some(mut child) = child.take() {
                        send(&mut child, &answer("Child checkpoint checked."), 20, true);
                    }
                }
                _ => panic!("goal sent another request past its budget"),
            }
            parent += 1;
        });
        parent
    });
    let mut app = open(&root, state.path(), address);
    app.agent
        .chat
        .input
        .set_text("/goal --budget 30 Verify the workspace");
    app.submit_agent();
    let goal = app.agent.chat.goal_progress().unwrap();
    assert_eq!(
        (&*goal.status, goal.tokens, goal.budget),
        ("budgetLimited", 35, Some(30))
    );
    assert!(
        app.agent
            .chat
            .messages
            .iter()
            .any(|m| matches!(&m.role, Role::Tool(t) if t.history.delegated.is_some()))
    );
    stop.send(()).unwrap();
    assert_eq!(fixture.join().unwrap(), 2);
}
