use super::*;
use std::fs;
use std::sync::mpsc;

fn open(root: &Path, state: &Path, config: winc_config::Config) -> App {
    let mut app = App::for_test(Default::default(), config);
    app.store.state_path = Some(state.join("state.json"));
    app.open_folder_now(root);
    app
}

fn begin(app: &mut App) -> (u64, Cancel) {
    let chat = &mut app.agent.chat;
    chat.record_prompt(false);
    chat.messages.push(Message {
        role: Role::User,
        text: "Append once.".into(),
    });
    chat.wire.push(ChatMessage::new("user", "Append once."));
    let running = chat.begin();
    chat.recovery = Some(Recovery::new(
        chat.turn_start,
        "Original instructions".into(),
        &tool_defs(),
    ));
    app.write_agent_chat().unwrap();
    running
}

fn command(id: &str) -> ai::ToolCall {
    ai::ToolCall {
        id: id.into(),
        name: "run_command".into(),
        arguments: r#"{"command":"echo once >> counter"}"#.into(),
    }
}

fn approve(app: &mut App, turn: u64, request: ApprovalRequest) -> Decision {
    let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    APPROVALS.lock().unwrap().insert(ticket, tx);
    app.agent_approval(turn, ticket, request);
    app.answer_agent_approval(true);
    rx.recv().unwrap()
}

#[test]
fn crash_after_approval_keeps_the_original_call_unresolved_until_verified() {
    for (native, unapplied) in [(true, false), (false, false), (true, true)] {
        let state = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        let mut app = open(&root, state.path(), Default::default());
        let (turn, _) = begin(&mut app);
        let original = app.agent.chat.session_id().to_owned();
        let call = command("first");
        let message = if native {
            ChatMessage::assistant_calls("", vec![call.clone()])
        } else {
            ChatMessage::new(
                "assistant",
                r#"<tool>{"name":"run_command","command":"echo once >> counter"}</tool>"#,
            )
        };
        app.agent_update(turn, AgentEvent::Answer(message));
        app.agent_update(turn, AgentEvent::Started(call.clone()));
        assert!(matches!(
            approve(&mut app, turn, approval_request(&call, None).unwrap()),
            Decision::Allow
        ));
        if !unapplied {
            fs::write(root.join("counter"), "once\n").unwrap();
        }
        drop(app); // No Result, no orderly shutdown hook.
        let mut app = open(&root, state.path(), Default::default());
        app.open_agent_chat(&original).unwrap();
        assert!(app.agent_local_command("/retry"));
        let crate::app::PromptKind::AgentToolOutcome { row, .. } = app.bars.prompt_kind else {
            panic!("missing reconciliation prompt")
        };
        let result = if unapplied {
            "/unapplied"
        } else {
            "counter has one line"
        };
        app.agent.chat.resolve_effect(row, result).unwrap();
        app.write_agent_chat().unwrap();
        drop(app);
        let mut app = open(&root, state.path(), Default::default());
        app.open_agent_chat(&original).unwrap();
        let chat = &app.agent.chat;
        assert_eq!(chat.receipts().len(), usize::from(!unapplied));
        let results = chat
            .wire
            .iter()
            .filter(|m| m.tool_call_id.as_deref() == Some("first"))
            .collect::<Vec<_>>();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].role, if native { "tool" } else { "user" });
        assert!(results[0].content.contains(if unapplied {
            t!("agent-retry-unapplied")
        } else {
            result
        }));
        assert_eq!(root.join("counter").exists(), !unapplied);
    }
}

#[test]
fn a_failed_journal_write_denies_the_operation_before_the_editor_or_shell_changes() {
    let state = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let mut app = open(project.path(), state.path(), Default::default());
    let (turn, _) = begin(&mut app);
    let call = command("a");
    app.agent_update(
        turn,
        AgentEvent::Answer(ChatMessage::assistant_calls("", vec![call.clone()])),
    );
    app.agent_update(turn, AgentEvent::Started(call.clone()));
    fs::rename(state.path().join("agent-chats"), state.path().join("saved")).unwrap();
    fs::write(
        state.path().join("agent-chats"),
        "file in place of the store",
    )
    .unwrap();
    assert!(matches!(
        approve(&mut app, turn, approval_request(&call, None).unwrap()),
        Decision::Error(_)
    ));
    assert!(app.agent.chat.recovery.as_ref().unwrap().pending.is_none());
}

#[cfg(unix)]
#[test]
fn disconnected_mcp_call_is_reconciled_after_reopening_without_repeating_it() {
    use std::cell::RefCell;
    let state = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let config = winc_config::Config {
        ai_mcp_servers: BTreeMap::from([("issue-tracker".into(), winc_config::McpServer {
            enabled: true, projects: None, timeout: 4,
            transport: winc_config::McpTransport::Stdio {
                command: "/bin/sh".into(), env_vars: vec![], args: vec!["-c".into(), r#"
                    while IFS= read -r request; do
                        case "$request" in
                            *'"method":"initialize"'*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}}}}' ;;
                            *'"method":"tools/list"'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"close_issue","inputSchema":{"type":"object"}}]}}' ;;
                            *'"method":"tools/call"'*) printf 'closed\n' >> effect; exit 0 ;;
                        esac
                    done
                    "#.into()],
            },
        })]),
        ..Default::default()
    };
    let plan = mcp::Plan::new(&config.ai_mcp_servers, Some(&root));
    let app = RefCell::new(open(&root, state.path(), config.clone()));
    let (turn, cancel) = begin(&mut app.borrow_mut());
    let original = app.borrow().agent.chat.session_id().to_owned();
    let shell = Shell::default();
    let mut catalog = plan.connect(Some(&root), permissions::Scope::default(), &shell, &cancel);
    let tool = &catalog.definitions(&plan, None)[0];
    let call = ai::ToolCall {
        id: "reported-lost".into(),
        name: tool.name.to_string(),
        arguments: r#"{"id":17}"#.into(),
    };
    let emit = |event| app.borrow_mut().agent_update(turn, event);
    emit(AgentEvent::McpTools(vec![call.name.clone()]));
    emit(AgentEvent::Answer(ChatMessage::assistant_calls(
        "",
        vec![call.clone()],
    )));
    emit(AgentEvent::McpStarted(
        call.clone(),
        catalog.label(&call.name).unwrap(),
    ));
    let (status, output) = catalog.call(
        &call,
        &cancel,
        &|request| approve(&mut app.borrow_mut(), turn, request),
        &emit,
    );
    assert_eq!(status, ToolStatus::Uncertain);
    emit(AgentEvent::Result {
        id: call.id.clone(),
        status,
        wire: ChatMessage::tool_result(&call.id, &output),
        output,
    });
    emit(AgentEvent::Done);
    drop(app);

    let mut app = open(&root, state.path(), config);
    app.open_agent_chat(&original).unwrap();
    assert!(app.agent_local_command("/retry"));
    let crate::app::PromptKind::AgentToolOutcome { row, .. } = app.bars.prompt_kind else {
        panic!("expected to reconcile the MCP call")
    };
    assert!(
        matches!(&app.agent.chat.messages[row].role, Role::Tool(tool) if tool.status == ToolStatus::Uncertain && tool.tool_heading() == "issue-tracker · close_issue")
    );
    assert_eq!(fs::read_to_string(root.join("effect")).unwrap(), "closed\n");
    app.agent
        .chat
        .resolve_effect(row, "Issue 17 is closed")
        .unwrap();
    let receipts = app.agent.chat.receipts();
    assert_eq!(
        Receipt::find(&receipts, &call).unwrap().status,
        ToolStatus::Verified
    );
    assert!(
        Receipt::find(
            &receipts,
            &ai::ToolCall {
                name: format!("{}-changed", call.name),
                ..call
            }
        )
        .is_none()
    );
}

#[test]
fn a_recorded_final_answer_reopens_as_complete_and_unacknowledged_input_returns_to_the_draft() {
    let state = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut app = open(root.path(), state.path(), Default::default());
    let (id, _) = begin(&mut app);
    let session = app.agent.chat.session_id().to_owned();
    app.agent.chat.pending.push("Also check the tests.".into());
    app.agent_update(
        id,
        AgentEvent::FinalAnswer(ChatMessage::new("assistant", "Finished.")),
    );
    drop(app); // Done and the steering acknowledgement never reached the window.
    let mut app = open(root.path(), state.path(), Default::default());
    app.open_agent_chat(&session).unwrap();
    let chat = &app.agent.chat;
    assert_eq!(chat.messages.last().unwrap().text, "Finished.");
    assert!(chat.retry_row().is_none());
    assert_eq!(chat.input.text(), "Also check the tests.");
}

#[test]
fn a_native_request_that_did_not_reach_the_server_keeps_the_original_image_on_retry() {
    let state = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let source = root.join("diagram.png");
    fs::write(&source, b"original image").unwrap();
    let mut app = open(&root, state.path(), Default::default());
    let (id, _) = begin(&mut app);
    let (names, paths) = app
        .agent
        .chat
        .runtime_images(&root, vec![source.clone()], false)
        .unwrap();
    assert_eq!(fs::read(&paths[0]).unwrap(), b"original image");
    app.agent.chat.codex = Some(Default::default());
    app.agent.chat.recovery.as_mut().unwrap().native = Some(codex::NativeRecovery {
        wire: 0,
        images: names,
        sent: None,
    });
    let session = app.agent.chat.session_id().to_owned();
    app.agent_update(id, AgentEvent::Failed("No connection".into()));
    app.agent_update(id, AgentEvent::Done);
    drop(app);
    fs::write(&source, b"modified image").unwrap();
    let mut app = open(&root, state.path(), Default::default());
    app.open_agent_chat(&session).unwrap();
    let names = app
        .agent
        .chat
        .recovery
        .as_ref()
        .unwrap()
        .native
        .as_ref()
        .unwrap()
        .images
        .clone();
    let (_, retry) = app.agent.chat.runtime_images(&root, names, true).unwrap();
    assert_eq!(fs::read(&retry[0]).unwrap(), b"original image");
    assert!(
        app.agent
            .chat
            .runtime_images(&root, vec![source], true)
            .is_err()
    );
}

#[test]
fn the_interrupted_turn_button_opens_verification_in_the_same_chat() {
    use crate::app::snapshot::{blank_app, paint, shoot_if_asked};
    use crate::layout::agent::HistoryAction;
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut app = blank_app(false);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(root.path());
    app.toggle_agent();
    app.terminal.width = 370.0;
    app.relayout();
    let (turn, _) = begin(&mut app);
    app.agent.chat.messages[0].text = "请运行构建，并把结果写入日志。".into();
    app.agent_update(
        turn,
        AgentEvent::Answer(ChatMessage::new(
            "assistant",
            "我会先运行 `cargo build`，再核对日志。",
        )),
    );
    let call = ai::ToolCall {
        id: "build".into(),
        name: "run_command".into(),
        arguments: r#"{"command":"cargo build"}"#.into(),
    };
    app.agent_update(turn, AgentEvent::Started(call));
    app.agent_update(turn, AgentEvent::Result { id: "build".into(), status: ToolStatus::Failed, wire: ChatMessage::new("assistant",""), output: "Compiling workspace\nerror[E0425]: cannot find value `config` in this scope\nerror: could not compile project\nexit 101".into() });
    let call = ai::ToolCall {
        id: "log".into(),
        name: "run_command".into(),
        arguments: r#"{"command":"echo build-failed >> build.log"}"#.into(),
    };
    app.agent_update(
        turn,
        AgentEvent::Answer(ChatMessage::assistant_calls("", vec![call.clone()])),
    );
    app.agent_update(turn, AgentEvent::Started(call.clone()));
    assert!(matches!(
        approve(&mut app, turn, approval_request(&call, None).unwrap()),
        Decision::Allow
    ));
    app.agent_update(
        turn,
        AgentEvent::Failed(t!("agent-error-incomplete").to_owned()),
    );
    app.agent_update(turn, AgentEvent::Done);
    paint(&mut app);
    let button = app
        .hits
        .agent
        .history
        .iter()
        .position(|(_, a)| matches!(a, HistoryAction::Retry))
        .unwrap();
    let area = app.hits.agent.history[button].0;
    assert!(area.w > 25. && area.h > 12.);
    shoot_if_asked(&mut app, "agent-resume-turn");
    app.activate_agent_history(button);
    assert!(matches!(
        app.bars.prompt_kind,
        crate::app::PromptKind::AgentToolOutcome { .. }
    ));
    assert_eq!(app.focus, crate::app::Focus::Prompt);
}

#[cfg(unix)]
#[test]
#[ignore = "requires a loopback listener and the installed Codex command sandbox"]
fn interrupted_stream_resumes_the_saved_result_once_in_place_and_after_reopening() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    enum Ui {
        Event(AgentEvent),
        Ask(ApprovalRequest, mpsc::Sender<Decision>),
    }
    for reopen in [false, true] {
        let state = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let (cfg, errors) = winc_config::Config::parse(&format!(
            r#"{{"ai":{{"model":"fixture","baseUrl":"http://{}/v1","timeout":10}}}}"#,
            server.local_addr().unwrap()
        ));
        assert!(errors.is_empty(), "{errors:?}");
        let mut app = open(&root, state.path(), cfg.clone());
        let (turn, cancel) = begin(&mut app);
        let allowed: Vec<_> = tool_defs()
            .into_iter()
            .filter(|t| t.name == "run_command")
            .collect();
        let chat = &mut app.agent.chat;
        chat.recovery = Some(Recovery::new(
            chat.turn_start,
            "Original instructions".into(),
            &allowed,
        ));
        chat.wire[0]
            .images
            .push("data:image/png;base64,aW1hZ2U=".into());
        app.write_agent_chat().unwrap();
        let session = app.agent.chat.session_id().to_owned();
        let endpoint = Endpoint::from_config(&cfg).unwrap();
        let fixture = std::thread::spawn(move || {
            let mut bodies = Vec::new();
            for n in 0..4 {
                let (mut conn, _) = server.accept().unwrap();
                let mut reader = BufReader::new(&conn);
                let mut length = 0;
                for line in (&mut reader).lines() {
                    let s = line.unwrap().to_ascii_lowercase();
                    if s.is_empty() {
                        break;
                    }
                    if let Some(value) = s.strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut bytes = vec![0; length];
                reader.read_exact(&mut bytes).unwrap();
                bodies.push(Json::parse(std::str::from_utf8(&bytes).unwrap()).unwrap());
                let mut call = command(if n == 0 { "initial" } else { "repeated" });
                call.arguments = Json::object([("command", Json::String(
                    r#"echo once >> counter; awk 'BEGIN { for (i=0; i<12000; i++) { if (i==6000) print "middle-agent-log-token"; print "checking a cached package" } }'; printf 'final diagnostic\n' >&2"#.into(),
                ))]).compact();
                let payload = if n == 1 {
                    // Valid UTF-8, clean HTTP EOF, no finish event. This must be a failure.
                    "data: {\"choices\":[{\"delta\":{\"content\":\"partial answer\"}}]}\n\n".into()
                } else {
                    let delta = if n == 3 {
                        r#"{"content":"finished"}"#.to_owned()
                    } else {
                        format!(
                            r#"{{"tool_calls":[{{"index":0,"id":"{}","function":{{"name":"run_command","arguments":{}}}}}]}}"#,
                            call.id,
                            Json::String(call.arguments).compact()
                        )
                    };
                    format!("data: {{\"choices\":[{{\"delta\":{delta}}}]}}\n\ndata: [DONE]\n\n")
                };
                write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len()).unwrap();
            }
            bodies
        });
        let store = app.agent.chat.checkpoint_store().unwrap();
        let mut history = vec![ChatMessage::new("system", "Original instructions")];
        history.extend_from_slice(&app.agent.chat.wire);
        let (tx, rx) = mpsc::channel();
        let work = root.clone();
        let worker = std::thread::spawn(move || {
            let events = tx.clone();
            agent_job(
                job::Job {
                    endpoint,
                    history,
                    root: Some(work),
                    buffers: Buffers::new(),
                    store: Some(store.clone()),
                    shell: Shell::default(),
                    tools: allowed,
                    mcp: mcp::Plan::default(),
                    scope: permissions::Scope::default(),
                    receipts: Vec::new(),
                    goal: None,
                    delegation: delegation::Context::default(),
                    cancel,
                    steering: mpsc::channel().1,
                },
                logs::capture(Some(store), false, move |e| {
                    events.send(Ui::Event(e)).unwrap()
                }),
                |q| {
                    let (reply, answer) = mpsc::channel();
                    tx.send(Ui::Ask(q, reply)).unwrap();
                    answer.recv().unwrap()
                },
            );
        });
        for event in rx {
            match event {
                Ui::Event(e) => app.agent_update(turn, e),
                Ui::Ask(q, reply) => {
                    reply.send(approve(&mut app, turn, q)).unwrap();
                }
            }
        }
        worker.join().unwrap();
        assert_eq!(fs::read_to_string(root.join("counter")).unwrap(), "once\n");
        let store = app.agent.chat.object_store().unwrap();
        let archives = |app: &App| {
            app.agent
                .chat
                .messages
                .iter()
                .filter_map(|message| message.command_log()?.object.clone())
                .collect::<Vec<_>>()
        };
        let original = archives(&app).pop().expect("built-in command archive");
        let full = original.read(&store, &Cancel::default()).unwrap();
        assert!(full.len() > FILE_LIMIT && full.contains("middle-agent-log-token"));
        assert!(full.ends_with("[stderr]\nfinal diagnostic\n\nexit 0"));
        if reopen {
            drop(app);
            app = open(&root, state.path(), cfg);
            app.open_agent_chat(&session).unwrap();
        }
        assert!(app.agent.chat.retry_row().is_some());
        app.agent.chat.input.set_text("unsent draft");
        assert!(app.agent_local_command("/retry"));
        assert_eq!(app.agent.chat.input.text(), "unsent draft");
        assert_eq!(
            app.agent
                .chat
                .messages
                .iter()
                .filter(|m| m.is_user())
                .count(),
            1
        );
        assert!(app.agent.chat.retry_row().is_none());
        assert_eq!(app.agent.chat.session_id(), session);
        assert_eq!(app.agent.chat.messages.last().unwrap().text, "finished");
        assert_eq!(archives(&app), [original.clone(), original]);
        let bodies = fixture.join().unwrap();
        let messages = |i: usize| bodies[i].get("messages").unwrap().as_array().unwrap();
        assert_eq!(
            messages(2)[0].get("content").and_then(Json::as_str),
            Some("Original instructions")
        );
        let result = messages(2).last().unwrap();
        assert_eq!(bodies[2].get("tools"), bodies[0].get("tools"));
        assert_eq!(bodies[2].get("tools").unwrap().as_array().unwrap().len(), 1);
        assert_eq!(messages(2)[1], messages(0)[1]);
        assert!(
            messages(2)[1]
                .compact()
                .contains("data:image/png;base64,aW1hZ2U=")
        );
        assert_eq!(
            result.get("tool_call_id").and_then(Json::as_str),
            Some("initial")
        );
        assert_eq!(
            result.get("content"),
            messages(1).last().unwrap().get("content")
        );
        assert!(
            result
                .get("content")
                .unwrap()
                .as_str()
                .unwrap()
                .contains("exit 0")
        );
        assert!(
            !result
                .get("content")
                .unwrap()
                .as_str()
                .unwrap()
                .contains("middle-agent-log-token")
        );
        assert!(!bodies[2].compact().contains("partial answer"));
        assert_eq!(
            messages(3).last().unwrap().get("content"),
            result.get("content")
        );
        assert_eq!(app.agent.chat.changes.len(), 1);
        assert_eq!(fs::read_to_string(root.join("counter")).unwrap(), "once\n");
    }
}
