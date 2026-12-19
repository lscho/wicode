use super::*;

#[test]
fn automatic_decisions_record_the_pending_effect_and_keep_sensitive_requests_interactive() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut app = App::for_test(Default::default(), Default::default());
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(&root);
    let files = Files::open(&root, Default::default()).unwrap();
    let (id, _) = app.agent.chat.begin();
    app.agent.chat.recovery = Some(recovery::Recovery::new(0, String::new(), &[]));
    let attempt = |app: &mut App, profile: Profile, name: &str, arguments: &str, expected: bool| {
        let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let call = ai::ToolCall {
            id: ticket.to_string(),
            name: name.into(),
            arguments: arguments.into(),
        };
        let edit = if name == "write_file" {
            Some(files.prepare(&call).unwrap())
        } else {
            None
        };
        app.agent.chat.turn_scope = Scope::new(profile, false);
        app.agent_update(id, AgentEvent::Started(call.clone()));
        let (tx, rx) = std::sync::mpsc::channel();
        APPROVALS.lock().unwrap().insert(ticket, tx);
        app.agent_approval(id, ticket, approval_request(&call, edit).unwrap());
        if expected {
            assert!(matches!(rx.try_recv(), Ok(Decision::Allow)));
            assert!(app.agent.chat.approval.is_none());
            assert!(app.agent.chat.recovery.as_ref().unwrap().pending.is_some());
            assert!(
                matches!(&app.agent.chat.messages.last().unwrap().role, Role::Tool(tool) if tool.history.approved_automatically)
            );
        } else {
            assert!(rx.try_recv().is_err());
            assert!(app.agent.chat.approval.is_some());
            app.answer_agent_approval(false);
            assert!(matches!(rx.try_recv(), Ok(Decision::Deny)));
        }
        app.agent_update(
            id,
            AgentEvent::Result {
                id: call.id.clone(),
                status: if expected {
                    ToolStatus::Done
                } else {
                    ToolStatus::Denied
                },
                wire: ChatMessage::tool_result(&call.id, "fixture"),
                output: "fixture".into(),
            },
        );
    };
    let ordinary = r#"{"path":"notes.txt","content":"example"}"#;
    attempt(&mut app, Profile::Default, "write_file", ordinary, false);
    attempt(&mut app, Profile::AutoReview, "write_file", ordinary, true);
    attempt(
        &mut app,
        Profile::AutoReview,
        "write_file",
        r#"{"path":".env","content":"updated"}"#,
        false,
    );
    attempt(
        &mut app,
        Profile::AutoReview,
        "run_command",
        r#"{"command":"printf hello"}"#,
        cfg!(target_os = "macos"),
    );
    for (profile, arguments, automatic) in [
        (
            Profile::AutoReview,
            r#"{"command":"node --version 2>/dev/null || true"}"#,
            cfg!(target_os = "macos"),
        ),
        (Profile::Default, r#"{"command":"node --version"}"#, false),
        (
            Profile::AutoReview,
            r#"{"command":"python3 - <<'PY'\nfrom PIL import Image\nPY\nnode --version"}"#,
            false,
        ),
        (
            Profile::AutoReview,
            r#"{"command":"pwd","sandbox_permissions":"require_escalated"}"#,
            false,
        ),
        (Profile::AutoReview, r#"{"command":"pwd; rm file"}"#, false),
    ] {
        attempt(&mut app, profile, "run_command", arguments, automatic);
    }
    attempt(
        &mut app,
        Profile::FullAccess,
        "run_command",
        r#"{"command":"printf hello"}"#,
        true,
    );
    assert!(!Scope::new(Profile::FullAccess, true).full_access());
    assert!(!Scope::new(Profile::AutoReview, true).auto_review());
    let external = ai::ToolCall {
        id: "outside".into(),
        name: "run_command".into(),
        arguments: r#"{"command":"printf test","sandbox_permissions":"require_escalated"}"#.into(),
    };
    assert!(matches!(
        Scope::default().tool_policy(&external),
        Ok(AgentCommandPolicy::FullAccess)
    ));
    assert!(
        Scope::new(Profile::WorkspaceWrite, false)
            .tool_policy(&external)
            .is_err()
    );
    assert!(
        approval_request(&external, None)
            .unwrap()
            .detail
            .starts_with(t!("agent-permissions-command-expanded"))
    );
}

#[test]
fn project_presets_use_user_state_and_a_canonical_folder() {
    let base = tempfile::tempdir().unwrap();
    let state = base.path().join("user/state.json");
    let first = base.path().join("first");
    let second = base.path().join("second");
    fs::create_dir_all(first.join(".wicode")).unwrap();
    fs::create_dir(&second).unwrap();
    fs::write(first.join(".wicode/permissions"), "workspace-network").unwrap();
    assert_eq!(
        Profile::load(Some(&state), Some(&first)).unwrap(),
        Profile::Default
    );
    Profile::ReadOnly.save(&state, &first).unwrap();
    Profile::WorkspaceNetwork.save(&state, &second).unwrap();
    let load = |root: &Path| Profile::load(Some(&state), Some(root));
    assert_eq!(load(&first.join(".wicode/..")).unwrap(), Profile::ReadOnly);
    assert_eq!(load(&second).unwrap(), Profile::WorkspaceNetwork);
    let record = sessions::project_directory(&state, &first)
        .unwrap()
        .join(FILE);
    fs::write(&record, "unknown").unwrap();
    assert!(load(&first).is_err());
    Profile::WorkspaceWrite.save(&state, &first).unwrap();
    assert_eq!(load(&first).unwrap(), Profile::WorkspaceWrite);
}

#[cfg(unix)]
#[test]
fn changing_project_permissions_blocks_old_tools_when_reopening_and_retrying() {
    use crate::app::agent::test_server::serve_requests;
    use std::io::Write;
    use std::net::TcpListener;

    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("project");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("notes.txt"), "saved text").unwrap();
    let state = base.path().join("state.json");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (config, errors) = winc_config::Config::parse(&format!(
        r#"{{"ai":{{"model":"fixture","baseUrl":"http://{}/v1","timeout":10}}}}"#,
        listener.local_addr().unwrap()
    ));
    assert!(errors.is_empty(), "{errors:?}");
    let (alive, stop) = std::sync::mpsc::channel::<()>();
    let service = std::thread::spawn(move || {
        let mut requests = Vec::new();
        serve_requests(listener, stop, |conn, body| {
            let reply = match requests.len() {
                0 => tool_reply(&[("run_command", r#"{"command":"touch should-not-run"}"#)]),
                1 => "data: {\"choices\":[{\"delta\":{\"content\":\"interrupted reply\"}}]}\n\n".into(),
                2 => tool_reply(&[
                    ("write_file", r#"{"path":"notes.txt","content":"changed"}"#),
                    ("run_command", r#"{"command":"touch should-not-run"}"#),
                    ("read_file", r#"{"path":"notes.txt"}"#),
                ]),
                _ => "data: {\"choices\":[{\"delta\":{\"content\":\"Finished inspection.\"}}]}\n\ndata: [DONE]\n\n".into(),
            };
            requests.push(Json::parse(&body).unwrap());
            write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        });
        requests
    });
    let open = || {
        let mut app = App::for_test(Default::default(), config.clone());
        app.store.state_path = Some(state.clone());
        app.open_folder_now(&root);
        app
    };
    let mut app = open();
    app.agent.chat.input.set_text("Inspect notes.txt");
    app.submit_agent();
    assert!(
        app.agent.chat.retry_row().is_some(),
        "{:?}",
        app.agent.chat.messages
    );
    assert!(app.agent_local_command("/permissions read-only"));
    let id = app.agent.chat.session_id().to_owned();
    drop(app);
    let mut app = open();
    assert_eq!(app.agent.chat.session_id(), id);
    assert!(app.agent_local_command("/retry"));
    assert_eq!(
        fs::read_to_string(root.join("notes.txt")).unwrap(),
        "saved text"
    );
    assert!(!root.join("should-not-run").exists());
    assert!(app.agent.chat.retry_row().is_none());
    let blocked = |chat: &AgentChat| {
        chat.messages
            .iter()
            .filter_map(|m| match &m.role {
                Role::Tool(t) if t.status == ToolStatus::Blocked => {
                    assert_eq!(m.text, t!("agent-permissions-project-read-only"));
                    Some(t.call.name.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(blocked(&app.agent.chat), ["write_file", "run_command"]);
    assert!(app.agent.chat.messages.iter().any(|m| matches!(&m.role, Role::Tool(t) if t.call.name == "read_file" && t.status == ToolStatus::Done) && m.text.contains("saved text")));
    assert!(app.agent_local_command("/fork"));
    assert_eq!(app.agent_permission().unwrap(), Profile::ReadOnly);
    let fork = app.agent.chat.session_id().to_owned();
    assert_ne!(fork, id);
    drop(app);
    let mut app = open();
    app.open_agent_chat(&fork).unwrap();
    assert_eq!(blocked(&app.agent.chat), ["write_file", "run_command"]);

    drop(alive);
    let requests = service.join().unwrap();
    assert_eq!(requests.len(), 4);
    let advertised = |request: &Json| {
        request
            .get("tools")
            .and_then(Json::as_array)
            .unwrap_or(&[])
            .iter()
            .filter_map(|tool| {
                tool.get("function")?
                    .get("name")?
                    .as_str()
                    .map(str::to_owned)
            })
            .collect::<Vec<_>>()
    };
    assert!(advertised(&requests[0]).contains(&"run_command".to_owned()));
    let retry_tools = advertised(&requests[2]);
    assert!(retry_tools.contains(&"read_file".to_owned()));
    assert!(
        !retry_tools
            .iter()
            .any(|tool| matches!(tool.as_str(), "write_file" | "edit_file" | "run_command"))
    );
    assert!(
        requests[3]
            .compact()
            .contains(t!("agent-permissions-project-read-only"))
    );
}

#[cfg(unix)]
pub(super) fn tool_reply(calls: &[(&str, &str)]) -> String {
    let calls = Json::Array(
        calls
            .iter()
            .enumerate()
            .map(|(index, (name, args))| {
                Json::object([
                    ("index", Json::Number(index as f64)),
                    ("id", Json::String(format!("call_{name}_{index}"))),
                    (
                        "function",
                        Json::object([
                            ("name", Json::String((*name).to_owned())),
                            ("arguments", Json::String((*args).to_owned())),
                        ]),
                    ),
                ])
            })
            .collect(),
    );
    format!(
        "data: {{\"choices\":[{{\"delta\":{{\"tool_calls\":{}}}}}]}}\n\ndata: [DONE]\n\n",
        calls.compact()
    )
}

#[cfg(unix)]
#[test]
fn long_turn_can_finish_or_resume_after_a_guard_without_duplicate_effects() {
    use crate::app::agent::test_server::serve_requests;
    use std::io::Write;
    use std::net::TcpListener;
    for (batches, expected) in [
        // A single failed tool between successful groups must not stop the
        // next batch when the cumulative count reaches the old limit of 32.
        (
            vec![(16, "file"), (1, "missing"), (15, "file"), (3, "file")],
            35,
        ),
        (vec![(MAX_TOOLS + 1, "file")], 0),
        (vec![(4, "missing")], 3),
    ] {
        let count: usize = batches.iter().map(|(n, _)| n).sum();
        let requests = batches.len() + 1;
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("repo");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("file"), "example").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (config, errors) = winc_config::Config::parse(&format!(
            r#"{{"ai":{{"model":"fixture","baseUrl":"http://{}/v1","timeout":15}}}}"#,
            listener.local_addr().unwrap()
        ));
        assert!(errors.is_empty());
        let (alive, stop) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let mut n = 0;
            serve_requests(listener, stop, |conn, _| {
                let reply = if let Some(&(count, path)) = batches.get(n) {
                    let args = format!(r#"{{"path":"{path}"}}"#);
                    tool_reply(&vec![("read_file", args.as_str()); count])
                        .replace("call_read_file_", &format!("call_{n}_read_file_"))
                } else {
                    "data: {\"choices\":[{\"delta\":{\"content\":\"Done.\"}}]}\n\ndata: [DONE]\n\n"
                        .into()
                };
                n += 1;
                write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
            });
            n
        });
        let open = || {
            let mut app = App::for_test(Default::default(), config.clone());
            app.store.state_path = Some(base.path().join("state.json"));
            app.open_folder_now(&root);
            app
        };
        let mut app = open();
        app.agent.chat.input.set_text("Inspect files");
        app.submit_agent();
        let calls = |app: &App| {
            app.agent
                .chat
                .messages
                .iter()
                .filter(|m| matches!(m.role, Role::Tool(_)))
                .count()
        };
        assert_eq!(calls(&app), expected);
        if expected != count {
            assert!(app.agent.chat.retry_row().is_some());
            drop(app);
            app = open();
            assert!(app.agent_local_command("/retry"));
        }
        assert_eq!(calls(&app), expected);
        assert_eq!(
            app.agent.chat.messages.last().unwrap().text.preview(),
            "Done."
        );
        assert!(app.agent.chat.retry_row().is_none());
        drop(alive);
        assert_eq!(server.join().unwrap(), requests);
    }
}
