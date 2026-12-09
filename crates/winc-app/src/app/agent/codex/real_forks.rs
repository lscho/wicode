//! Optional integration against the installed app-server and a loopback model.
use super::*;
use crate::app::agent::test_server::serve_requests;
use std::io::Write;
use std::net::{TcpListener, TcpStream};

fn send_answer(conn: &mut TcpStream) {
    let item = r#"{"type":"message","id":"msg","role":"assistant","content":[{"type":"output_text","text":"fixture reply","annotations":[]}],"status":"completed"}"#;
    let events = [
        r#"{"type":"response.created","response":{"id":"r","object":"response","status":"in_progress","output":[]}}"#.into(),
        r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"msg","role":"assistant","content":[],"status":"in_progress"}}"#.into(),
        r#"{"type":"response.output_text.delta","item_id":"msg","output_index":0,"content_index":0,"delta":"fixture reply"}"#.into(),
        format!(r#"{{"type":"response.output_item.done","output_index":0,"item":{item}}}"#),
        format!(r#"{{"type":"response.completed","response":{{"id":"r","object":"response","status":"completed","output":[{item}],"usage":{{"input_tokens":12,"output_tokens":5,"total_tokens":17}}}}}}"#),
    ];
    send_events(conn, &events);
}

fn send_events(conn: &mut TcpStream, events: &[String]) {
    let payload: String = events
        .iter()
        .map(|e| {
            let parsed = Json::parse(e).unwrap();
            format!("event: {}\ndata: {e}\n\n", get(&parsed, "type"))
        })
        .collect();
    write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len()).unwrap();
}

fn send_command(conn: &mut TcpStream, id: &str, command: &str) {
    let call = Json::object([
        ("type", s("function_call")),
        ("id", s(&format!("fc_{id}"))),
        ("call_id", s(id)),
        ("name", s("exec_command")),
        (
            "arguments",
            s(&Json::object([("cmd", s(command))]).compact()),
        ),
        ("status", s("completed")),
    ])
    .compact();
    send_events(conn, &[
        r#"{"type":"response.created","response":{"id":"r_cmd","object":"response","status":"in_progress","output":[]}}"#.into(),
        format!(r#"{{"type":"response.output_item.done","output_index":0,"item":{call}}}"#),
        format!(r#"{{"type":"response.completed","response":{{"id":"r_cmd","object":"response","status":"completed","output":[{call}],"usage":{{"input_tokens":12,"output_tokens":5,"total_tokens":17}}}}}}"#),
    ]);
}

#[test]
#[cfg(unix)]
#[ignore = "requires the installed Codex CLI, its sandbox, and a loopback model"]
fn project_permissions_control_native_writes_and_network_after_resume_and_fork() {
    let state = tempfile::tempdir().unwrap();
    let base = state.path().canonicalize().unwrap();
    let first = base.join("first");
    let second = base.join("second");
    for root in [&first, &second] {
        std::fs::create_dir(root).unwrap();
    }
    for args in [
        &["init", "-q"][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-qm",
            "start",
        ],
    ] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&first)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::fs::write(base.join("config.toml"), format!("model = \"gpt-5.4\"\nmodel_provider = \"fixture\"\n[model_providers.fixture]\nname = \"Loopback\"\nbase_url = \"http://{address}/v1\"\nwire_api = \"responses\"\nsupports_websockets = false\nrequest_max_retries = 0\nstream_max_retries = 0\n[analytics]\nenabled = false\n[sandbox_workspace_write]\nnetwork_access = true\nwritable_roots = [\"{}\"]\n", base.display())).unwrap();
    let command = format!(
        "printf 'project-write' > probe.txt; printf 'outside-write' > '{}'; curl -fsS --noproxy '*' --max-time 2 -d probe http://{address}/probe",
        base.join("outside.txt").display(),
    );
    let (alive, stop) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let mut requests = 0;
        let mut connections = 0;
        serve_requests(listener, stop, |conn, body| {
            if body == "probe" {
                write!(conn, "HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\ncommand-network").unwrap();
                connections += 1;
            } else {
                if requests % 2 == 0 {
                    send_command(conn, &format!("probe_{requests}"), &command);
                } else {
                    send_answer(conn);
                }
                requests += 1;
            }
        });
        (requests, connections)
    });
    let open = |root: &Path| {
        let mut app = App::for_test(Default::default(), Default::default());
        app.store.state_path = Some(base.join("state.json"));
        app.format.formatter = winc_editor::format::Formatter::with_vars(vec![
            ("PATH".into(), std::env::var_os("PATH").unwrap()),
            ("CODEX_HOME".into(), base.clone().into_os_string()),
        ]);
        app.open_folder_now(root);
        app
    };
    let probe = |app: &mut App, prompt: &str, (writable, network, outside): (bool, bool, bool)| {
        let root = app.agent_root().unwrap().to_owned();
        assert!(!root.join("probe.txt").exists());
        let at = app.agent.chat.messages.len();
        app.agent.chat.input.set_text(prompt);
        app.submit_agent();
        let rows = &app.agent.chat.messages[at..];
        assert!(rows.iter().any(|m| m.text == "fixture reply"), "{rows:?}");
        let commands = rows
            .iter()
            .filter(|m| matches!(&m.role, Role::Tool(t) if t.call.name == "run_command"))
            .collect::<Vec<_>>();
        assert_eq!(commands.len(), 1, "{rows:?}");
        assert_eq!(
            rows.iter().any(|m| m.text.contains("command-network")),
            network,
            "{rows:?}"
        );
        assert_eq!(root.join("probe.txt").exists(), writable, "{rows:?}");
        if writable {
            assert_eq!(
                std::fs::read_to_string(root.join("probe.txt")).unwrap(),
                "project-write"
            );
            std::fs::remove_file(root.join("probe.txt")).unwrap();
        }
        let external = base.join("outside.txt");
        assert_eq!(external.exists(), outside, "{rows:?}");
        if outside {
            assert_eq!(std::fs::read_to_string(&external).unwrap(), "outside-write");
            std::fs::remove_file(external).unwrap();
        }
        app.agent
            .chat
            .codex
            .as_ref()
            .unwrap()
            .thread
            .clone()
            .unwrap()
    };
    let mut app = open(&first);
    assert!(app.agent_local_command("/permissions read-only"));
    app.new_codex_chat();
    let original = probe(&mut app, "Check the workspace", (false, false, false));
    drop(app);

    let mut app = open(&first);
    assert_eq!(app.agent_permission().unwrap(), AgentPermission::ReadOnly);
    assert!(app.agent_local_command("/permissions workspace-write"));
    assert_eq!(
        probe(&mut app, "Check the workspace again", (true, false, false)),
        original
    );
    assert!(app.agent_local_command("/fork"));
    let fork = probe(&mut app, "Check the fork", (true, false, false));
    assert_ne!(fork, original);
    assert!(app.agent_local_command("/handoff worktree"));
    assert_ne!(app.agent_root(), Some(first.as_path()));
    assert_eq!(
        probe(
            &mut app,
            "Check the worktree permissions",
            (true, false, false)
        ),
        fork
    );

    let mut other = open(&second);
    assert_eq!(other.agent_permission().unwrap(), AgentPermission::Default);
    assert!(other.agent_local_command("/permissions workspace-network"));
    other.new_codex_chat();
    let thread = probe(&mut other, "Check the other project", (true, true, false));
    probe(&mut other, "/plan Check permissions", (false, false, false));
    assert!(other.agent_local_command("/permissions auto-review"));
    assert_eq!(
        probe(
            &mut other,
            "Check automatic review settings",
            (true, false, false)
        ),
        thread
    );
    assert!(other.agent_local_command("/permissions full-access"));
    assert_eq!(
        probe(
            &mut other,
            "Write to both fixture locations",
            (true, true, true)
        ),
        thread
    );
    assert_eq!(
        app.agent_permission().unwrap(),
        AgentPermission::WorkspaceWrite
    );
    drop(alive);
    assert_eq!(server.join().unwrap(), (16, 2));
}

#[test]
#[cfg(unix)]
#[ignore = "requires the installed Codex CLI, its sandbox, and a loopback model"]
fn native_shell_handoff_resumes_the_same_thread_in_both_checkouts() {
    let state = tempfile::tempdir().unwrap();
    let base = state.path().canonicalize().unwrap();
    let root = base.join("repo");
    std::fs::create_dir(&root).unwrap();
    for args in [
        &["init", "-q"][..],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-qm",
            "start",
        ],
    ] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = listener.local_addr().unwrap();
    std::fs::write(base.join("config.toml"), format!("model = \"gpt-5.4\"\nmodel_provider = \"fixture\"\n[model_providers.fixture]\nname = \"Loopback\"\nbase_url = \"http://{url}/v1\"\nwire_api = \"responses\"\nsupports_websockets = false\nrequest_max_retries = 0\nstream_max_retries = 0\n[analytics]\nenabled = false\n")).unwrap();
    let (alive, stop) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let mut calls = 0;
        serve_requests(listener, stop, |conn, _body| {
            if calls % 2 == 0 {
                send_command(conn, &format!("cwd_{calls}"), "pwd");
            } else {
                send_answer(conn);
            }
            calls += 1;
        });
        calls
    });
    let _idle_connection = TcpStream::connect(url).unwrap();
    let open = || {
        let mut app = App::for_test(Default::default(), Default::default());
        app.format.formatter = winc_editor::format::Formatter::with_vars(vec![
            ("PATH".into(), std::env::var_os("PATH").unwrap()),
            ("HOME".into(), base.clone().into_os_string()),
            ("CODEX_HOME".into(), base.clone().into_os_string()),
            ("HTTP_PROXY".into(), "http://127.0.0.1:1".into()),
            ("HTTPS_PROXY".into(), "http://127.0.0.1:1".into()),
            ("NO_PROXY".into(), "localhost,127.0.0.1".into()),
        ]);
        app.store.state_path = Some(base.join("state.json"));
        app.open_folder_now(&root);
        app
    };
    let mut app = open();
    app.new_codex_chat();
    let id = app.agent.chat.session_id().to_owned();
    let mut thread = None;
    for transfer in [None, Some("/handoff worktree"), Some("/handoff local")] {
        if let Some(command) = transfer {
            assert!(app.agent_local_command(command));
            assert_eq!(app.agent_root() == Some(&root), command == "/handoff local");
            drop(app);
            app = open();
        }
        let expected = app.agent_root().unwrap().display().to_string();
        let start = app.agent.chat.messages.len();
        app.agent
            .chat
            .input
            .set_text("/plan Report your current working directory.");
        app.submit_agent();
        let rows = &app.agent.chat.messages[start..];
        assert!(rows.iter().any(|m| matches!(&m.role, Role::Tool(t) if t.call.name == "run_command" && t.status == ToolStatus::Done)
            && m.text.lines().any(|line| line.trim() == expected)), "{rows:?}");
        assert_eq!(app.agent.chat.session_id(), id);
        let current = app
            .agent
            .chat
            .codex
            .as_ref()
            .unwrap()
            .thread
            .clone()
            .unwrap();
        assert_eq!(&current, thread.get_or_insert_with(|| current.clone()));
    }
    drop(alive);
    assert_eq!(server.join().unwrap(), 6);
}

#[test]
#[cfg(unix)]
#[ignore = "requires the installed Codex CLI and a loopback model"]
fn native_retry_recovers_a_failed_command_turn_and_collects_a_lost_final_reply() {
    use std::cell::RefCell;
    let state = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = listener.local_addr().unwrap();
    std::fs::write(state.path().join("config.toml"), format!("model = \"gpt-5.4\"\nmodel_provider = \"fixture\"\n[model_providers.fixture]\nname = \"Loopback\"\nbase_url = \"http://{url}/v1\"\nwire_api = \"responses\"\nsupports_websockets = false\nrequest_max_retries = 0\nstream_max_retries = 0\n[analytics]\nenabled = false\n")).unwrap();
    let (alive, stop) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let mut bodies = Vec::new();
        serve_requests(listener, stop, |c, body| {
            bodies.push(body);
            match bodies.len() {
                1 => send_command(c, "cmd_once", "echo native-once >> counter && cat counter"),
                2 => {
                    let error = r#"{"error":{"message":"fixture disconnected after command","type":"invalid_request_error"}}"#;
                    write!(c, "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{error}", error.len()).unwrap();
                }
                _ => send_answer(c),
            }
        });
        bodies
    });
    let open = || {
        let mut app = App::for_test(Default::default(), Default::default());
        app.store.state_path = Some(state.path().join("state.json"));
        app.open_folder_now(&root);
        app
    };
    let mut app = open();
    app.new_codex_chat();
    let session = app.agent.chat.session_id().to_owned();
    let prompt = "Append one line to counter, then report.";
    let image = root.join("context.png");
    std::fs::write(
        &image,
        winc_editor::paste::encode_png(4, 4, &[140; 64]).unwrap(),
    )
    .unwrap();
    let (image_names, paths) = app
        .agent
        .chat
        .runtime_images(&root, vec![image.clone()], false)
        .unwrap();
    std::fs::remove_file(image).unwrap();
    let run = |app: &mut App, last_reply_lost: bool, recover: bool| {
        let tracking = if recover {
            Tracking::Recover(
                app.agent
                    .chat
                    .recovery
                    .as_ref()
                    .unwrap()
                    .native
                    .as_ref()
                    .unwrap()
                    .sent
                    .clone()
                    .unwrap(),
            )
        } else {
            Tracking::Start
        };
        let native_session = app.agent.chat.codex.clone().unwrap();
        let turn = Turn {
            session: native_session,
            root: root.clone(),
            prompt: prompt.into(),
            images: paths.clone(),
            scope: permissions::Scope::default(),
            action: None,
            tracking: Some(tracking),
            goal_commands: None,
            native_review: None,
        };
        let id = app.agent.chat.running.as_ref().unwrap().0;
        let window = RefCell::new(app);
        let mut cmd = Command::new("codex");
        cmd.args(["app-server", "--stdio"])
            .current_dir(&root)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("CODEX_HOME", state.path())
            .env("HTTP_PROXY", "http://127.0.0.1:1")
            .env("HTTPS_PROXY", "http://127.0.0.1:1")
            .env("NO_PROXY", "127.0.0.1,localhost");
        turn.drive(
            &mut cmd,
            &Cancel::default(),
            mpsc::channel().1,
            &|e| {
                if !last_reply_lost
                    || !matches!(
                        e,
                        AgentEvent::Delta(_)
                            | AgentEvent::Answer(_)
                            | AgentEvent::CodexTurnFinished(_)
                    )
                {
                    window.borrow_mut().agent_update(id, e);
                }
            },
            &|_| Decision::Allow,
            None,
        )
    };
    let chat = &mut app.agent.chat;
    chat.record_prompt(false);
    chat.messages.push(Message {
        role: Role::User,
        text: prompt.into(),
    });
    chat.wire.push(ChatMessage::new("user", prompt));
    let (id, _) = chat.begin();
    let mut r = recovery::Recovery::new(chat.turn_start, String::new(), &[]);
    r.native = Some(NativeRecovery {
        wire: 0,
        images: image_names,
        sent: None,
    });
    chat.recovery = Some(r);
    let error = run(&mut app, false, false).unwrap_err();
    assert!(error.contains("fixture disconnected"), "{error}");
    app.agent_update(id, AgentEvent::Failed(error));
    app.agent_update(id, AgentEvent::Done);
    assert_eq!(
        std::fs::read_to_string(root.join("counter")).unwrap(),
        "native-once\n"
    );
    drop(app);
    let mut app = open();
    app.open_agent_chat(&session).unwrap();
    let resume = |chat: &mut AgentChat| {
        assert!(chat.retry_row().is_some());
        let (id, _) = chat.begin();
        let r = chat.recovery.as_mut().unwrap();
        chat.turn_start = r.start;
        r.notice = None;
        id
    };
    resume(&mut app.agent.chat);
    run(&mut app, true, true).unwrap();
    drop(app); // Server completed. Winc last persisted the dispatch/turn ID.
    let mut app = open();
    app.open_agent_chat(&session).unwrap();
    let id = resume(&mut app.agent.chat);
    run(&mut app, false, true).unwrap();
    app.agent_update(id, AgentEvent::Done);
    assert!(app.agent.chat.retry_row().is_none());
    assert_eq!(
        app.agent.chat.messages.last().unwrap().text,
        "fixture reply"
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
    assert_eq!(
        std::fs::read_to_string(root.join("counter")).unwrap(),
        "native-once\n"
    );
    drop(alive);
    let bodies = server.join().unwrap();
    assert!(bodies[0].contains("input_image") && bodies[0].contains("data:image/"));
    assert_eq!(
        bodies.len(),
        3,
        "collecting a completed turn called the model again"
    );
    assert!(bodies[2].contains("native-once") && bodies[2].contains("Recorded run_command"));
}

#[test]
#[ignore = "requires the installed Codex CLI and a loopback listener"]
fn native_legacy_lookup_and_injected_partial_turn_reach_the_model_without_future_messages() {
    let state = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = listener.local_addr().unwrap();
    std::fs::write(state.path().join("config.toml"), format!("model = \"gpt-5.4\"\nmodel_provider = \"fixture\"\n[model_providers.fixture]\nname = \"Loopback\"\nbase_url = \"http://{url}/v1\"\nwire_api = \"responses\"\nsupports_websockets = false\n[analytics]\nenabled = false\n")).unwrap();
    let (alive, stop) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let mut bodies = Vec::new();
        serve_requests(listener, stop, |c, body| {
            bodies.push(body);
            send_answer(c);
        });
        bodies
    });
    let run = |session: Session, prompt: &str| {
        let mut cmd = Command::new("codex");
        cmd.args(["app-server", "--stdio"])
            .current_dir(project.path())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("CODEX_HOME", state.path())
            .env("HTTPS_PROXY", "http://127.0.0.1:1")
            .env("HTTP_PROXY", "http://127.0.0.1:1")
            .env("NO_PROXY", "127.0.0.1,localhost");
        let turn = Turn {
            session,
            root: project.path().to_owned(),
            prompt: prompt.into(),
            images: vec![],
            scope: permissions::Scope::default(),
            action: None,
            tracking: None,
            goal_commands: None,
            native_review: None,
        };
        let (_, rx) = mpsc::channel();
        let events = Mutex::new(Vec::new());
        turn.drive(
            &mut cmd,
            &Cancel::default(),
            rx,
            &|e| events.lock().unwrap().push(e),
            &|_| Decision::Deny,
            None,
        )
        .unwrap();
        let events = events.into_inner().unwrap();
        let thread = events
            .iter()
            .find_map(|e| {
                if let AgentEvent::Thread(id) = e {
                    Some(id.clone())
                } else {
                    None
                }
            })
            .unwrap();
        let turn = events
            .iter()
            .find_map(|e| {
                if let AgentEvent::CodexTurnFinished(id) = e {
                    Some(id.clone())
                } else {
                    None
                }
            })
            .unwrap();
        (thread, turn)
    };
    let (parent, first) = run(Default::default(), "KEEP-FIRST-PROMPT");
    run(
        Session {
            thread: Some(parent.clone()),
            ..Default::default()
        },
        "FUTURE-SECOND-PROMPT",
    );
    let legacy = LegacyFork::new(
        parent.clone(),
        &[
            ChatMessage::new("user", "KEEP-FIRST-PROMPT"),
            ChatMessage::new("user", "FUTURE-SECOND-PROMPT"),
        ],
    );
    let (child, _) = run(
        Session {
            legacy: Some(legacy),
            replay: vec![replay_message(&ChatMessage::new(
                "assistant",
                "FALLBACK-ONLY",
            ))],
            ..Default::default()
        },
        "EDIT-LEGACY",
    );
    assert_ne!(parent, child);
    run(
        Session {
            thread: Some(parent.clone()),
            fork: true,
            through: Some(first),
            replay: vec![replay_message(&ChatMessage::new(
                "assistant",
                "PARTIAL-TOOL-RECORD",
            ))],
            ..Default::default()
        },
        "EDIT-STEERING",
    );
    run(
        Session {
            replay: vec![replay_message(&ChatMessage::new("user", "OFFLINE-HISTORY"))],
            ..Default::default()
        },
        "EDIT-WITHOUT-SOURCE",
    );
    drop(alive);
    let sent = server.join().unwrap();
    for (typed, keep, omit) in [
        ("EDIT-LEGACY", "KEEP-FIRST-PROMPT", "FALLBACK-ONLY"),
        (
            "EDIT-STEERING",
            "PARTIAL-TOOL-RECORD",
            "FUTURE-SECOND-PROMPT",
        ),
        (
            "EDIT-WITHOUT-SOURCE",
            "OFFLINE-HISTORY",
            "KEEP-FIRST-PROMPT",
        ),
    ] {
        let body = sent.iter().find(|s| s.contains(typed)).unwrap();
        assert!(
            body.contains(keep) && !body.contains(omit) && !body.contains("FUTURE-SECOND-PROMPT"),
            "unexpected model request for {typed}: {body}"
        );
    }
}
