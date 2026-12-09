use super::*;
#[cfg(unix)]
use std::process::Command;

#[test]
fn the_native_catalog_controls_each_models_effort_options() {
    let default = Json::parse(
        r#"{"model":"first","isDefault":true,"defaultReasoningEffort":"medium",
        "supportedReasoningEfforts":[{"reasoningEffort":"medium"},{"reasoningEffort":"ultra"}]}"#,
    )
    .unwrap();
    let second = Json::parse(
        r#"{"model":"second","defaultReasoningEffort":"minimal",
        "supportedReasoningEfforts":[{"reasoningEffort":"minimal"},{"reasoningEffort":"low"}]}"#,
    )
    .unwrap();
    let mut app = App::for_test(Default::default(), Default::default());
    app.agent.chat.codex = Some(Session::default());
    app.agent.chat.update(AgentEvent::Models(vec![
        Model::from_wire(&default).unwrap(),
        Model::from_wire(&second).unwrap(),
    ]));
    let native = |value: &str| AgentThinking::Codex(Some(value.to_owned()));
    assert_eq!(
        app.agent_thinking_choices(),
        [
            AgentThinking::Codex(None),
            native("medium"),
            native("ultra")
        ]
    );
    let custom = native("ultra");
    assert_eq!(custom.label(), "ultra");
    app.set_agent_thinking(custom.clone());
    assert_eq!(app.agent_thinking(), custom);
    app.set_agent_model("second".into());
    assert_eq!(
        app.agent_thinking_choices(),
        [AgentThinking::Codex(None), native("minimal"), native("low")]
    );
    assert_eq!(app.agent_thinking(), AgentThinking::Codex(None));
}
#[test]
fn runtime_classified_reads_are_distinguished_from_other_successful_steps() {
    let chat = std::cell::RefCell::new(AgentChat::default());
    chat.borrow_mut().codex = Some(Session::default());
    let emit = |e| chat.borrow_mut().update(e);
    let mut items = BTreeMap::new();
    let sample = |id: &str, actions: &str, exit| {
        Json::parse(&format!(
        r#"{{"type":"commandExecution","id":"{id}","command":"cat src/main.rs","commandActions":{actions},"exitCode":{exit}}}"#
    )).unwrap()
    };
    let read = r#"[{"type":"read","path":"src/main.rs","command":"cat src/main.rs"}]"#;
    item_event(&sample("one", read, 0), true, &mut items, &emit, None);
    assert!(chat.borrow().messages[0].step_kind(true).is_none());
    item_event(
        &Json::parse(r#"{"type":"commandExecution","id":"one","exitCode":0}"#).unwrap(),
        false,
        &mut items,
        &emit,
        None,
    );
    item_event(&sample("two", read, 0), false, &mut items, &emit, None);
    item_event(
        &sample("mixed", r#"[{"type":"read"},{"type":"unknown"}]"#, 0),
        false,
        &mut items,
        &emit,
        None,
    );
    item_event(&sample("failed", read, 1), false, &mut items, &emit, None);
    item_event(
        &Json::parse(
            r#"{"type":"mcpToolCall","id":"mcp","server":"fixture","tool":"read_file","arguments":{"path":"x"}}"#,
        )
        .unwrap(),
        false,
        &mut items,
        &emit,
        None,
    );
    let chat = chat.borrow();
    let kinds: Vec<_> = chat.messages.iter().map(|m| m.step_kind(true)).collect();
    assert_eq!(
        kinds,
        [
            Some(StepKind::Read),
            Some(StepKind::Read),
            Some(StepKind::Command),
            None,
            Some(StepKind::Mcp)
        ]
    );
    let Role::Tool(t) = &chat.messages[0].role else {
        panic!("missing command")
    };
    assert_eq!(
        t.history.command_read.as_ref().unwrap().target,
        "src/main.rs"
    );
    assert_eq!(t.call.name, "run_command");
    assert!(t.detail().contains("cat src/main.rs"));
}

#[test]
fn native_mcp_results_preserve_the_service_and_render_binary_content_from_the_store() {
    use base64ct::{Base64, Encoding};

    let png = winc_editor::paste::encode_png(1, 1, &[31, 97, 175, 255]).unwrap();
    let encoded = Base64::encode_string(&png);
    let mut item = Json::parse(&format!(r#"{{"type":"mcpToolCall","id":"render","server":"preview","tool":"render","arguments":{{"format":"png"}},"status":"completed","result":{{"content":[{{"type":"text","text":"Rendered the report."}},{{"type":"image","data":"{encoded}","mimeType":"image/png"}}]}}}}"#)).unwrap();
    let chat = std::cell::RefCell::new(AgentChat {
        codex: Some(Session::default()),
        ..Default::default()
    });
    let store = chat.borrow_mut().checkpoint_store().unwrap();
    let mut pending = BTreeMap::new();
    let emit = |event| chat.borrow_mut().update(event);
    item_event(&item, true, &mut pending, &emit, Some(&store));
    item_event(&item, false, &mut pending, &emit, Some(&store));
    if let Json::Object(fields) = &mut item {
        fields.insert("id".into(), s("failed-render"));
        fields.insert("status".into(), s("failed"));
        fields.insert("result".into(), Json::Null);
        fields.insert(
            "error".into(),
            Json::object([("message", s("Service timed out."))]),
        );
    }
    item_event(&item, false, &mut pending, &emit, Some(&store));
    let chat = chat.borrow();
    let message = &chat.messages[0];
    assert!(
        matches!(&message.role, Role::Tool(tool) if tool.tool_heading() == "preview · render" && tool.status == ToolStatus::Done)
    );
    assert!(message.text.contains("Rendered the report.") && !message.text.contains(&encoded));
    assert_eq!(
        std::fs::read(message.media_attachments()[0].path(&store.media_directory())).unwrap(),
        png
    );
    assert_eq!(chat.messages[1].text, "Service timed out.");
    assert!(chat.wire.is_empty());
}

#[cfg(unix)]
#[path = "real_forks.rs"]
mod real_forks;

#[cfg(unix)]
#[test]
fn a_server_ignoring_the_requested_historical_tip_never_gets_the_edited_prompt() {
    let root = tempfile::tempdir().unwrap();
    let mut cmd = Command::new("/bin/sh");
    cmd.args([
        "-c",
        r#"
        set -eu
        read -r init; echo '{"id":1,"result":{}}'
        read -r ready; read -r fork; read -r models
        case "$fork" in *lastTurnId*keep*) ;; *) exit 2;; esac
        echo '{"id":2,"result":{"thread":{"id":"child"}}}'
        read -r verify
        case "$verify" in *thread/turns/list*) ;; *) exit 3;; esac
        echo '{"id":10,"result":{"data":[{"id":"unwanted-later-turn"}]}}'
        if read -r more; then echo "$more" > unexpected; fi
    "#,
    ])
    .current_dir(root.path());
    let turn = Turn {
        session: Session {
            thread: Some("source".into()),
            fork: true,
            through: Some("keep".into()),
            ..Default::default()
        },
        root: root.path().to_owned(),
        prompt: "private edited question".into(),
        images: vec![],
        scope: permissions::Scope::default(),
        action: None,
        tracking: None,
        goal_commands: None,
        native_review: None,
    };
    let (_, rx) = mpsc::channel();
    let events = Mutex::new(Vec::new());
    let error = turn
        .drive(
            &mut cmd,
            &Cancel::default(),
            rx,
            &|e| events.lock().unwrap().push(e),
            &|_| Decision::Deny,
            None,
        )
        .unwrap_err();
    assert_eq!(error, t!("agent-fork-runtime-boundary"));
    assert!(
        !events
            .into_inner()
            .unwrap()
            .iter()
            .any(|e| matches!(e, AgentEvent::Thread(_)))
    );
    assert!(!root.path().join("unexpected").exists());
}

#[test]
fn review_commands_select_the_official_targets_and_preserve_custom_instructions() {
    for (input, expected) in [
        ("/review", r#"{"type":"uncommittedChanges"}"#),
        (
            "/review branch origin/main",
            r#"{"type":"baseBranch","branch":"origin/main"}"#,
        ),
        (
            "/review commit abc1234",
            r#"{"type":"commit","sha":"abc1234","title":null}"#,
        ),
        (
            "/review custom 检查历史\n以及测试",
            r#"{"type":"custom","instructions":"检查历史\n以及测试"}"#,
        ),
    ] {
        let Some(Action::Review(target)) = action(input).unwrap() else {
            panic!("Expected review");
        };
        assert_eq!(Some(target.wire()), Json::parse(expected));
    }
    assert!(action("/review branch").is_err());
    assert!(action("/review commit two words").is_err());
    assert!(action("/reviewer").unwrap().is_none());
}

#[test]
fn remote_permission_requests_do_not_apply_to_an_unrelated_thread() {
    let items = BTreeMap::new();
    let p = Json::object([("threadId", s("other"))]);
    let result = server_request(
        "item/commandExecution/requestApproval",
        &p,
        false,
        &items,
        &|_| panic!("foreign request"),
    )
    .unwrap();
    assert_eq!(get(&result, "decision"), "decline");
}

#[test]
fn ssh_stdio_uses_the_workspace_host_and_port_without_a_remote_pty() {
    let at = winc_backend::Location {
        target: winc_backend::Target::new("user@fixture.invalid:2222").unwrap(),
        path: b"/src/my project".to_vec(),
    };
    let args = crate::app::terminal::agent_ssh_args(&at);
    assert!(args.iter().any(|a| a == "-T"));
    assert!(args.iter().any(|a| a == "BatchMode=yes"));
    assert!(args.windows(2).any(|p| p == ["-p", "2222"]));
    assert!(args.ends_with(&["user@fixture.invalid".into(), "--".into()]));
}

#[cfg(unix)]
#[test]
fn an_inline_review_uses_its_own_completion_id_and_reports_the_findings_once() {
    let root = tempfile::tempdir().unwrap();
    let mut command = Command::new("/bin/sh");
    command.args(["-c", r#"
        set -eu
        read -r init
        echo '{"id":1,"result":{}}'
        read -r ready
        read -r start
        case "$start" in *read-only*) ;; *) exit 2;; esac
        read -r models
        echo '{"id":2,"result":{"thread":{"id":"local"}}}'
        read -r review
        case "$review" in *review/start*baseBranch*) ;; *) exit 3;; esac
        echo '{"id":3,"result":{"reviewThreadId":"local","turn":{"id":"review"}}}'
        echo '{"method":"turn/started","params":{"threadId":"local","turn":{"id":"nested"}}}'
        echo '{"method":"error","params":{"threadId":"local","turnId":"nested","willRetry":true,"error":{"message":"unrelated"}}}'
        echo '{"method":"error","params":{"threadId":"local","turnId":"review","willRetry":true,"error":{"message":"Upstream unavailable","additionalDetails":"Retrying after HTTP 503"}}}'
        echo '{"method":"item/completed","params":{"threadId":"local","turnId":"review","item":{"type":"exitedReviewMode","id":"exit","review":"Findings"}}}'
        echo '{"method":"item/completed","params":{"threadId":"local","turnId":"review","item":{"type":"agentMessage","id":"message","text":"Findings"}}}'
        echo '{"method":"turn/completed","params":{"threadId":"local","turn":{"id":"review","status":"completed"}}}'
    "#]);
    let turn = Turn {
        session: Default::default(),
        root: root.path().to_owned(),
        prompt: String::new(),
        images: vec![],
        scope: permissions::Scope::default(),
        action: action("/review branch main").unwrap(),
        tracking: None,
        goal_commands: None,
        native_review: None,
    };
    let (_, rx) = mpsc::channel();
    let events = Mutex::new(Vec::new());
    turn.drive(
        &mut command,
        &Cancel::default(),
        rx,
        &|e| events.lock().unwrap().push(e),
        &|_| Decision::Deny,
        None,
    )
    .unwrap();
    let events = events.into_inner().unwrap();
    assert_eq!(
        events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::RuntimeRetry(reason) => Some(reason.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        ["Upstream unavailable\nRetrying after HTTP 503"]
    );
    assert_eq!(
        events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::Answer(message) => Some(message.content.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        ["Findings"]
    );
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::Result {
            status: ToolStatus::Done,
            ..
        }
    )));
}

#[cfg(unix)]
#[test]
fn stop_interrupts_the_runtime_turn_before_closing_stdio() {
    let dir = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut app = App::for_test(Default::default(), Default::default());
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(&root);
    app.agent_local_command("/rename Interrupted external write");
    let source = app.agent.chat.session_id().to_owned();
    let (id, cancel) = app.agent.chat.begin();
    let store = app.agent.chat.checkpoint_store().unwrap();
    let mut command = Command::new("/bin/sh");
    command.current_dir(dir.path()).args(["-c",r#"
        set -eu
        read -r init
        echo '{"id":1,"result":{}}'
        read -r ready
        read -r start
        read -r models
        echo '{"id":2,"result":{"thread":{"id":"chat"}}}'
        read -r turn
        echo '{"id":3,"result":{"turn":{"id":"current"}}}'
        echo '{"method":"item/agentMessage/delta","params":{"threadId":"chat","turnId":"current","delta":"x"}}'
        read -r stop
        case "$stop" in *turn/interrupt*current*) touch interrupted;; *) exit 2;; esac
        echo '{"method":"turn/completed","params":{"threadId":"chat","turn":{"id":"current","status":"interrupted"}}}'
    "#]);
    let turn = Turn {
        session: Default::default(),
        root,
        prompt: "hi".into(),
        images: vec![],
        scope: permissions::Scope::default(),
        action: None,
        tracking: None,
        goal_commands: None,
        native_review: None,
    };
    let (_, rx) = mpsc::channel();
    let window = std::cell::RefCell::new(&mut app);
    turn.drive(
        &mut command,
        &cancel,
        rx,
        &|e| {
            let mut app = window.borrow_mut();
            let stop = matches!(e, AgentEvent::Delta(_));
            app.agent_update(id, e);
            if stop {
                app.stop_agent();
                app.clear_agent();
            }
        },
        &|_| Decision::Deny,
        Some(&store),
    )
    .unwrap();
    assert!(dir.path().join("interrupted").is_file());
    app.agent_update(id, AgentEvent::Done);
    assert_ne!(app.agent.chat.session_id(), source);
    app.open_agent_chat(&source).unwrap();
    assert_eq!(app.agent.chat.changes.len(), 1);
    assert_eq!(app.agent.chat.changes[0].path, "interrupted");
    app.undo_agent_turn(&["all"]).unwrap();
    assert!(!dir.path().join("interrupted").exists());
}

#[test]
fn requested_permissions_and_mcp_forms_require_a_matching_user_decision() {
    let items = BTreeMap::new();
    let request = Json::parse(
        r#"{"permissions":{"network":{"enabled":true}},"reason":"Test network grant"}"#,
    )
    .unwrap();
    let allowed = server_request(
        "item/permissions/requestApproval",
        &request,
        true,
        &items,
        &|p| {
            assert!(p.detail.contains("Test network grant"));
            Decision::Allow
        },
    )
    .unwrap();
    assert_eq!(allowed.get("permissions"), request.get("permissions"));
    assert_eq!(get(&allowed, "scope"), "turn");
    let denied = server_request(
        "item/permissions/requestApproval",
        &request,
        false,
        &items,
        &|_| panic!(),
    )
    .unwrap();
    assert!(
        denied
            .get("permissions")
            .unwrap()
            .as_object()
            .unwrap()
            .is_empty()
    );
    let form = Json::parse(r#"{"mode":"form","serverName":"fixture","message":"Choose a color","requestedSchema":{"type":"object","properties":{"color":{"type":"string","enum":["green","blue"]}},"required":["color"]}}"#).unwrap();
    let replied = server_request("mcpServer/elicitation/request", &form, true, &items, &|r| {
        assert_eq!(r.tool, "mcp_form");
        Decision::Text(r#"{"color":"green"}"#.into())
    })
    .unwrap();
    assert_eq!(get(&replied, "action"), "accept");
    assert_eq!(get(replied.get("content").unwrap(), "color"), "green");
    let invalid = server_request(
        "mcpServer/elicitation/request",
        &form,
        true,
        &items,
        &|_| Decision::Text("invalid".into()),
    )
    .unwrap();
    assert_eq!(get(&invalid, "action"), "decline");
}

#[cfg(unix)]
#[test]
fn explicit_project_permissions_decline_native_escalation_without_prompting() {
    let project = tempfile::tempdir().unwrap();
    let mut cmd = Command::new("/bin/sh");
    cmd.args([
        "-c",
        r#"
        set -eu
        read -r init; echo '{"id":1,"result":{}}'
        read -r ready; read -r thread; read -r models
        case "$thread" in *'"approvalPolicy":"never"'*'"network_access":false'*'"sandbox":"workspace-write"'*) ;; *) exit 2;; esac
        printf '%s\n' "$WINC_FIXTURE_THREAD"
        read -r request
        case "$request" in *'"approvalPolicy":"never"'*'"networkAccess":false'*'"type":"workspaceWrite"'*) ;; *) exit 3;; esac
        echo '{"id":3,"result":{"turn":{"id":"one"}}}'
        echo '{"id":71,"method":"item/permissions/requestApproval","params":{"threadId":"local","turnId":"one","permissions":{"network":{"enabled":true}}}}'
        read -r app_reply
        case "$app_reply" in *'"id":71'*'"permissions":{}'*) ;; *) exit 4;; esac
        echo '{"id":72,"method":"item/fileChange/requestApproval","params":{"threadId":"local","turnId":"one","grantRoot":"/outside"}}'
        read -r app_reply
        case "$app_reply" in *'"id":72'*'"decision":"decline"'*) ;; *) exit 5;; esac
        echo '{"method":"turn/completed","params":{"threadId":"local","turn":{"id":"one","status":"completed"}}}'
        "#,
    ]).env("WINC_FIXTURE_THREAD", Json::object([
        ("id", Json::Number(2.0)),
        ("result", Json::object([
            ("thread", Json::object([("id", s("local"))])),
            ("approvalPolicy", s("never")),
            ("sandbox", sandbox_policy(permissions::Scope::new(AgentPermission::WorkspaceWrite, false))),
            ("runtimeWorkspaceRoots", Json::Array(vec![s(&winc_backend::native_lossy(project.path()))])),
        ])),
    ]).compact());
    let events = std::cell::RefCell::new(Vec::new());
    let turn = Turn {
        session: Session::default(),
        root: project.path().to_owned(),
        prompt: "Inspect".into(),
        images: Vec::new(),
        scope: permissions::Scope::new(AgentPermission::WorkspaceWrite, false),
        action: None,
        tracking: None,
        goal_commands: None,
        native_review: None,
    };
    turn.drive(
        &mut cmd,
        &Cancel::default(),
        mpsc::channel().1,
        &|event| events.borrow_mut().push(event),
        &|_| panic!("an escalation must not open an approval prompt"),
        None,
    )
    .unwrap();
    let reasons = events
        .into_inner()
        .into_iter()
        .filter_map(|e| match e {
            AgentEvent::Result {
                status: ToolStatus::Blocked,
                output,
                ..
            } => Some(output),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(reasons, [t!("agent-permissions-no-escalation"); 2]);
}

#[cfg(unix)]
#[test]
fn stdio_client_drives_a_fork_streams_answers_and_round_trips_approval() {
    let dir = tempfile::tempdir().unwrap();
    let script = r#"
        set -eu
        read -r init
        case "$init" in *initialize*) ;; *) exit 2;; esac
        echo '{"id":1,"result":{}}'
        read -r ready
        read -r fork
        case "$fork" in *thread/fork*parent*) ;; *) exit 3;; esac
        read -r models
        echo '{"id":2,"result":{"thread":{"id":"child"}}}'
        echo '{"id":4,"result":{"data":[{"model":"test-model"}]}}'
        read -r turn
        echo '{"id":3,"result":{"turn":{"id":"turn1"}}}'
        echo '{"method":"item/started","params":{"threadId":"child","turnId":"turn1","item":{"id":"c","type":"commandExecution","command":"echo test"}}}'
        echo '{"id":92,"method":"item/commandExecution/requestApproval","params":{"threadId":"child","turnId":"turn1","itemId":"c","command":"echo test"}}'
        read -r approval
        case "$approval" in *decline*) ;; *) exit 4;; esac
        echo '{"method":"item/completed","params":{"threadId":"child","turnId":"turn1","item":{"id":"c","type":"commandExecution","status":"declined"}}}'
        echo '{"method":"item/agentMessage/delta","params":{"threadId":"other","turnId":"t","delta":"foreign"}}'
        echo '{"method":"item/agentMessage/delta","params":{"threadId":"child","turnId":"turn1","delta":"你好"}}'
        echo '{"method":"item/completed","params":{"threadId":"child","turnId":"turn1","item":{"id":"a","type":"agentMessage","text":"你好"}}}'
        echo '{"method":"thread/tokenUsage/updated","params":{"threadId":"child","turnId":"turn1","tokenUsage":{"last":{"totalTokens":120},"modelContextWindow":64000}}}'
        echo '{"method":"turn/completed","params":{"threadId":"child","turn":{"id":"turn1","status":"completed"}}}'
    "#;
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    let turn = Turn {
        session: Session {
            thread: Some("parent".into()),
            fork: true,
            ..Default::default()
        },
        root: dir.path().to_owned(),
        prompt: "hi".into(),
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
        &mut command,
        &Cancel::default(),
        rx,
        &|e| events.lock().unwrap().push(e),
        &|req| {
            assert!(req.detail.contains("echo test"));
            Decision::Deny
        },
        None,
    )
    .unwrap();
    let events = events.into_inner().unwrap();
    assert!(
        events
            .iter()
            .any(|e| matches!(e,AgentEvent::Thread(s) if s=="child"))
    );
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::Result {
            status: ToolStatus::Denied,
            ..
        }
    )));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, AgentEvent::Usage(120, Some(64_000))))
    );
    let deltas = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Delta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert_eq!(deltas, "你好");
}
