use super::*;
use crate::app::snapshot::{blank_app, click, paint};
use crate::layout::agent::HistoryAction;
use std::fs;

#[test]
fn navigation_reads_dirty_buffers_filters_usages_and_opens_the_selected_result() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let main = root.join("main.rs");
    fs::write(&main, "fn main() { obsolete(); }\n").unwrap();
    fs::write(root.join("配置 10%.rs"), "pub fn lookup() {}\n// lookup\n").unwrap();
    fs::write(
        root.join("usage.rs"),
        "pub fn check() { lookup(); }\n// lookup()\nconst S: &str = \"lookup\";\n",
    )
    .unwrap();
    fs::write(root.join(".gitignore"), "ignored.rs\n").unwrap();
    fs::write(root.join("ignored.rs"), "pub fn lookup() {}\n").unwrap();
    let mut app = blank_app(true);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(&root);
    app.open_path(&main);
    app.run(winc_editor::Command::SelectAll);
    app.run(winc_editor::Command::Insert(
        "fn main() { /*中*/ lookup(); }\n".into(),
    ));
    assert!(fs::read_to_string(&main).unwrap().contains("obsolete"));
    let mut files = Files::open(&root, app.agent_buffers()).unwrap();
    let query = |files: &mut Files, operation, limit| {
        let call = ai::ToolCall {
            name: "inspect_symbol".into(),
            id: "navigation".into(),
            arguments: format!(
                r#"{{"operation":"{operation}","path":"main.rs","line":1,"column":19,"limit":{limit}}}"#
            ),
        };
        let (out, change) = execute(
            files,
            &Shell::default(),
            &call,
            &Cancel::default(),
            AgentCommandPolicy::Default,
            &|_| panic!("read-only tool asked for approval"),
            Arc::new(|_| {}),
            &|_| {},
        )
        .unwrap()
        .unwrap();
        assert!(change.is_none());
        let json = Json::parse(&out).unwrap();
        assert_eq!(json.get("source").unwrap().as_str(), Some("syntax"));
        (call, out, json)
    };
    let (_, _, outline) = query(&mut files, "outline", 10);
    assert!(outline.compact().contains("main"));
    let (_, _, refs) = query(&mut files, "references", 10);
    let entries = refs.get("locations").unwrap().as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].get("column").unwrap().as_number(), Some(19.0));
    let (_, _, limited) = query(&mut files, "references", 1);
    assert_eq!(limited.get("truncated").unwrap().as_bool(), Some(true));
    let (call, out, defs) = query(&mut files, "definition", 10);
    assert_eq!(defs.get("locations").unwrap().as_array().unwrap().len(), 1);
    app.show_agent_tab();
    app.agent.chat.messages = vec![Message {
        role: Role::Tool(Activity {
            call,
            status: ToolStatus::Done,
            expanded: true,
            history: Default::default(),
        }),
        text: out.into(),
    }];
    paint(&mut app);
    let hit = app
        .hits
        .agent
        .history
        .iter()
        .find(|(r, a)| {
            r.w > 0.0
                && r.h > 0.0
                && matches!(a, HistoryAction::Link(url) if url.as_ref() == "./配置 10%25.rs:1:8")
        })
        .unwrap()
        .0;
    click(&mut app, (hit.x + 2.0, hit.y + hit.h / 2.0));
    let doc = app.editor.active().unwrap();
    assert_eq!(
        doc.path.as_deref(),
        Some(root.join("配置 10%.rs").as_path())
    );
    assert_eq!(doc.selection.head, 7);
}

#[cfg(unix)]
#[test]
#[ignore = "requires clangd and a local model fixture on a loopback socket"]
fn provider_navigates_unsaved_code_and_hierarchies_through_clangd() {
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::Instant;
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let file = root.join("main.cpp");
    let header = "/*📁*/ static inline int lookup(int n) { return n; }";
    let line = "int main(void) { /*📁*/ return lookup(42); }";
    fs::write(root.join("lookup.h"), header).unwrap();
    fs::write(&file, "int main(void) { return 0; }\n").unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let (config, _) = winc_config::Config::parse(&format!(
        r#"{{"ai":{{"model":"fixture","baseUrl":"http://{}/v1","timeout":10}}}}"#,
        listener.local_addr().unwrap()
    ));
    let endpoint = Endpoint::from_config(&config).unwrap();
    let mut app = blank_app(false);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(&root);
    app.open_path(&file);
    app.config.lsp_enabled = Some(true);
    app.config.lsp_commands.insert(
        "cpp".into(),
        vec![winc_config::LspCommand::edited(None, "clangd".into())],
    );
    let id = app.editor.active().unwrap().id;
    app.probe_lsp(id, false);
    let key = app.lsp_probed_server(id).expect("clangd on PATH").clone();
    app.enable_lsp(key);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !app.editor.active().unwrap().lsp_attached() {
        app.poll_lsp(None);
        assert!(Instant::now() < deadline, "{:?}", app.lsp_status_tip());
        std::thread::sleep(Duration::from_millis(5));
    }
    app.run(winc_editor::Command::SelectAll);
    app.run(winc_editor::Command::Insert(format!(
        "#include \"lookup.h\"\n{line}\nstruct Base {{}};\nstruct Derived : Base {{}};\n"
    )));
    let col = line[..line.find("lookup").unwrap()].chars().count() + 1;
    let (stop, until) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let mut replies = Vec::new();
        let mut operations = [
            ("outline", 2, col),
            ("definition", 2, col),
            ("references", 2, col),
            ("incoming_calls", 2, col),
            ("outgoing_calls", 2, 5),
            ("supertypes", 4, 8),
            ("subtypes", 3, 8),
        ]
        .into_iter();
        super::super::test_server::serve_requests(listener, until, |conn, body| {
            let request = Json::parse(&body).unwrap();
            let last = request
                .get("messages")
                .unwrap()
                .as_array()
                .unwrap()
                .last()
                .unwrap();
            if last.get("role").and_then(Json::as_str) == Some("tool") {
                replies.push(Json::parse(last.get("content").unwrap().as_str().unwrap()).unwrap());
            }
            let delta = match operations.next() {
                Some((op, line, column)) => {
                    assert!(
                        request
                            .get("tools")
                            .unwrap()
                            .compact()
                            .contains("inspect_symbol")
                    );
                    let args = format!(
                        r#"{{"operation":"{op}","path":"main.cpp","line":{line},"column":{column}}}"#
                    );
                    format!(
                        r#"{{"tool_calls":[{{"index":0,"id":"{op}","type":"function","function":{{"name":"inspect_symbol","arguments":{}}}}}]}}"#,
                        Json::String(args).compact()
                    )
                }
                None => r#"{"content":"Verified the call site."}"#.to_owned(),
            };
            let data = format!("data: {{\"choices\":[{{\"delta\":{delta}}}]}}\n\ndata: [DONE]\n\n");
            write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}", data.len()).unwrap();
        });
        replies
    });
    let buffers = app.agent_buffers();
    let (turn, cancel) = app.agent.chat.begin();
    let (_steer, input) = mpsc::channel();
    let (send, events) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        agent_job(
            job::Job {
                endpoint,
                history: vec![ChatMessage::new(
                    "user",
                    "Check the definition and callers of lookup.",
                )],
                root: Some(root),
                buffers,
                store: None,
                shell: Shell::default(),
                tools: tool_defs(),
                mcp: mcp::Plan::default(),
                scope: permissions::Scope::default(),
                receipts: Vec::new(),
                hooks: hooks::Plan::default(),
                goal: None,
                delegation: delegation::Context::default(),
                cancel,
                steering: input,
            },
            move |event| {
                let _ = send.send(event);
            },
            |_| Decision::Deny,
        )
    });
    loop {
        app.poll_lsp(None);
        if let Ok(event) = events.recv_timeout(Duration::from_millis(5)) {
            let done = matches!(event, AgentEvent::Done);
            app.agent_update(turn, event);
            if done {
                break;
            }
        }
        assert!(
            Instant::now() < deadline + Duration::from_secs(15),
            "agent timed out"
        );
    }
    worker.join().unwrap();
    stop.send(()).unwrap();
    let replies = server.join().unwrap();
    assert_eq!(replies.len(), 7);
    for reply in &replies {
        assert_eq!(
            reply.get("source").unwrap().as_str(),
            Some("language_server")
        );
    }
    assert!(replies[0].compact().contains("main"));
    let loc = &replies[1].get("locations").unwrap().as_array().unwrap()[0];
    assert_eq!(loc.get("path").unwrap().as_str(), Some("lookup.h"));
    assert_eq!(
        loc.get("column").unwrap().as_number(),
        Some((header[..header.find("lookup").unwrap()].chars().count() + 1) as f64)
    );
    assert!(
        replies[2]
            .get("locations")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(
                |loc| loc.get("path").and_then(Json::as_str) == Some("main.cpp")
                    && loc.get("column").and_then(Json::as_number) == Some(col as f64)
            )
    );
    let at_call = |reply: &Json| {
        reply
            .get("locations")
            .and_then(Json::as_array)
            .unwrap()
            .iter()
            .any(|entry| {
                entry.get("path").and_then(Json::as_str) == Some("main.cpp")
                    && entry.get("column").and_then(Json::as_number) == Some(col as f64)
            })
    };
    assert!(replies[3].compact().contains("\"detail\":\"main\"") && at_call(&replies[3]));
    assert!(replies[4].compact().contains("\"detail\":\"lookup\"") && at_call(&replies[4]));
    assert!(replies[5].compact().contains("\"detail\":\"Base\""));
    assert!(replies[6].compact().contains("\"detail\":\"Derived\""));
    assert!(!fs::read_to_string(file).unwrap().contains("lookup"));
    app.stop_all_lsp();
}

#[test]
fn diagnostics_use_current_open_document_and_character_columns() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let path = root.join("main.rs");
    fs::write(&path, "🙂let a;").unwrap();
    let mut app = blank_app(true);
    app.open_folder_now(&root);
    app.open_path(&path);
    let doc = app.editor.active_mut().unwrap();
    doc.attach_lsp(17, PositionEncoding::Utf16, winc_lsp::SyncKind::Incremental)
        .unwrap();
    let point = winc_lsp::Position {
        line: 0,
        character: 2,
    };
    assert!(doc.set_lsp_diagnostics(
        17,
        doc.revision,
        vec![winc_lsp::Diagnostic {
            range: winc_lsp::Range {
                start: point,
                end: point
            },
            message: "Missing type".into(),
            severity: Some(winc_lsp::Severity::Error),
            source: None,
            code: None,
            tags: Default::default()
        }]
    ));
    let files = Files::open(&root, app.agent_buffers()).unwrap();
    let args = ToolArgs(Json::parse(r#"{"operation":"diagnostics","path":"main.rs"}"#).unwrap());
    let run = |app: &App| {
        inspect(&files, &args, &Cancel::default(), &|event| {
            let AgentEvent::DiagnosticsQuery(q) = event else {
                panic!()
            };
            q.answer(app);
        })
    };
    let result = Json::parse(&run(&app).unwrap()).unwrap();
    let row = &result.get("locations").unwrap().as_array().unwrap()[0];
    assert_eq!(row.get("column").unwrap().as_number(), Some(2.0));
    assert!(
        row.get("detail")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("Missing type")
    );
    app.run(winc_editor::Command::Insert("changed".into()));
    assert!(run(&app).unwrap_err().contains("changed"));
}
