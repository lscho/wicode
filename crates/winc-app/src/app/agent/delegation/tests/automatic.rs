//! Deterministic model fixtures for collaboration, including the UI turn path.
use super::*;

#[test]
fn automatic_team_overlaps_roles_respects_dependencies_reviews_and_folds() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, until) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let mut pending: Option<(TcpStream, String)> = None;
        let findings = |name: &str| match name {
            "planner" => {
                answer("planner evidence\n- 确认接口字段和数据类型\n- 检查前后端对约束的处理")
            }
            _ => answer("scout evidence"),
        };
        let mut counts = BTreeMap::new();
        test_server::serve_requests(listener, until, |conn, body| {
            let request = Json::parse(&body).unwrap();
            let model = request.get("model").unwrap().as_str().unwrap();
            let messages = request.get("messages").unwrap().as_array().unwrap();
            let count = counts.entry(model.to_owned()).or_insert(0);
            *count += 1;
            if model != "main" {
                assert!(child_task(messages).is_some());
                let tools = request.get("tools").unwrap().compact();
                assert!(!tools.contains(SPAWN) && !tools.contains("edit_file"));
            }
            match model {
                "scout" | "planner" => {
                    // Neither request receives a reply until both models have connected.
                    if let Some((mut previous, prior)) = pending.take() {
                        assert_ne!(model, prior);
                        send(&mut previous, &findings(&prior), 11, true);
                        send(conn, &findings(model), 12, true);
                    } else {
                        pending = Some((conn.try_clone().unwrap(), model.to_owned()));
                    }
                }
                "coder" => {
                    assert!(body.contains("scout evidence") && body.contains("planner evidence"));
                    send(
                        conn,
                        &answer("Independent implementation detail."),
                        10,
                        true,
                    );
                }
                "reviewer" => {
                    assert!(body.contains("contract.txt"));
                    if *count == 1 {
                        send(
                            conn,
                            &calls(&[("read", "read_file", r#"{"path":"contract.txt"}"#)]),
                            12,
                            true,
                        );
                    } else {
                        assert!(body.contains("shared contract 42"));
                        send(conn, &answer("Verified contract evidence."), 5, true);
                    }
                }
                "main" => {
                    let response = match *count {
                        1 => {
                            assert!(body.contains("Independent implementation detail."));
                            assert!(!messages.iter().any(|m| role(m) == "tool"));
                            calls(&[(
                                "write",
                                "write_file",
                                r#"{"path":"contract.txt","content":"shared contract 42"}"#,
                            )])
                        }
                        2 => answer("Provisional outcome."),
                        3 => {
                            assert!(body.contains("Verified contract evidence."));
                            answer("已核对共享接口。")
                        }
                        _ => panic!("unexpected extra request"),
                    };
                    send(conn, &response, 8, true);
                }
                _ => panic!("wrong child model {model}"),
            }
        });
        counts
    });
    let mut app = open(&root, state.path(), address);
    let mut config = configured(address);
    config.ai_model = Some("main".into());
    let endpoint = Endpoint::from_config(&config).unwrap();
    let roles = [
        ("explore", "scout"),
        ("plan", "planner"),
        ("implement", "coder"),
        ("review", "reviewer"),
    ]
    .into_iter()
    .map(|(role, model)| {
        let mut child = endpoint.clone();
        child.model = model.into();
        (role.to_owned(), child)
    })
    .collect();
    let task = "实现完整商城，包含前端、后端和数据库";
    let mut tools = app.agent_tools(None);
    let options = winc_config::AgentOptions {
        parallel: Some(2),
        ..Default::default()
    };
    let schedule = Schedule::prepare(options, task, false, false, &mut tools);
    let context = Context::default().with_roles(roles).with_schedule(schedule);
    let history = vec![
        ChatMessage::new("system", system_prompt(locale(), Some(&root), None, &tools)),
        ChatMessage::new("user", task),
    ];
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: task.into(),
    });
    let (turn, cancel) = app.agent.chat.begin();
    let (tx, rx) = mpsc::channel();
    agent_job(
        job::Job {
            endpoint,
            root: Some(root.clone()),
            buffers: Buffers::new(),
            store: None,
            shell: Shell::default(),
            history,
            tools,
            mcp: mcp::Plan::default(),
            scope: permissions::Scope::default(),
            receipts: Vec::new(),
            hooks: hooks::Plan::default(),
            goal: None,
            delegation: context,
            cancel,
            steering: mpsc::channel().1,
        },
        move |event| tx.send(event).unwrap(),
        |approval| {
            assert_eq!(approval.call_id, "write");
            Decision::Allow
        },
    );
    drop(stop);
    let counts = server.join().unwrap();
    assert_eq!(counts["coder"], 3);
    assert_eq!(counts["main"], 3);
    assert_eq!(counts["reviewer"], 2);
    for event in rx.try_iter() {
        if let AgentEvent::Failed(ref message) = event {
            panic!("{message}");
        }
        app.agent_update(turn, event);
    }
    assert!(
        app.agent
            .chat
            .messages
            .iter()
            .any(|m| m.text == "已核对共享接口。")
    );
    assert!(
        !app.agent
            .chat
            .messages
            .iter()
            .any(|m| m.text == "Provisional outcome.")
    );
    let first = app
        .agent
        .chat
        .messages
        .iter()
        .position(|m| m.child_status().is_some())
        .unwrap();
    paint(&mut app);
    let group = app.agent.chat.layout.groups.at(first).unwrap();
    assert_eq!(group.child_progress, Some((5, 5)));
    assert!(!group.open);
    let plan = app
        .agent
        .chat
        .messages
        .iter()
        .position(|m| matches!(&m.role,Role::Tool(t) if t.call.name=="task_plan" && !t.expanded))
        .unwrap();
    let checklist = &app.agent.chat.messages[plan].text;
    assert!(checklist.contains("确认接口字段和数据类型"));
    assert_eq!(checklist.matches("[x]").count(), 8, "{checklist:?}");
    assert!(!checklist.contains("[ ]"));
    assert!(
        app.agent
            .chat
            .wire
            .iter()
            .filter(|m| is_report(m))
            .all(|m| !transcript::user_intent(m))
    );
    shoot_if_asked(&mut app, "agent-automatic-team");
    activity::toggle_group(&mut app, first);
    assert!(app.agent.chat.layout.groups.at(first).unwrap().open);
    shoot_if_asked(&mut app, "agent-automatic-team-open");
    activity::toggle_group(&mut app, first);
    paint(&mut app);
    let rect = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(r, a)| (*a == HistoryAction::Toggle(plan)).then_some(*r))
        .unwrap();
    click(&mut app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    paint(&mut app);
    assert!(matches!(&app.agent.chat.messages[plan].role,Role::Tool(t) if t.expanded));
    shoot_if_asked(&mut app, "agent-automatic-team-plan");
}

#[test]
fn single_slot_failure_keeps_unstarted_steps_open_and_parent_can_continue() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, until) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let mut round = 0;
        test_server::serve_requests(listener, until, |conn, body| {
            let request = Json::parse(&body).unwrap();
            let messages = request.get("messages").unwrap().as_array().unwrap();
            match round {
                0 => {
                    assert!(child_task(messages).unwrap().contains("Map relevant"));
                    send(conn, &answer("Partial message."), 0, false);
                }
                1 => {
                    assert!(
                        child_task(messages)
                            .unwrap()
                            .contains("Design a concrete plan")
                    );
                    send(conn, &answer("- Compare response types"), 12, true);
                }
                2 => {
                    assert!(child_task(messages).is_none());
                    assert!(body.contains("Compare response types") && body.contains("failed"));
                    send(conn, &answer("我先检查。"), 10, true);
                }
                3 => {
                    assert!(body.contains(job::completion::RESUME));
                    send(conn, &answer("需要选择哪一个接口？"), 8, true);
                }
                _ => panic!("failed prerequisite spawned an additional worker"),
            }
            round += 1;
        });
        round
    });
    let mut app = open(&root, state.path(), address);
    app.config.ai_agent.parallel = Some(1);
    app.agent.chat.input.set_text("帮我重构前后端和数据库");
    app.submit_agent();
    drop(stop);
    assert_eq!(server.join().unwrap(), 4);
    let rows = &app.agent.chat.messages;
    let plan = &rows
        .iter()
        .find(|m| matches!(&m.role,Role::Tool(t) if t.call.name=="task_plan"))
        .unwrap()
        .text;
    assert_eq!(plan.matches("[x]").count(), 1, "{plan:?}");
    assert_eq!(plan.matches("[ ]").count(), 6, "{plan:?}");
    assert_eq!(
        rows.iter()
            .filter_map(Message::child_status)
            .collect::<Vec<_>>(),
        [Status::Failed, Status::Completed]
    );
    assert!(rows.iter().any(|m| m.text == "需要选择哪一个接口？"));
    assert!(
        rows.iter()
            .find(|m| m.child_status() == Some(Status::Failed))
            .unwrap()
            .step_kind()
            .is_none()
    );
}

#[test]
fn plan_refresh_keeps_one_card_and_all_model_receipts_on_reopen() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let state = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, until) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let mut round = 0;
        test_server::serve_requests(listener, until, |conn, body| {
            let request = Json::parse(&body).unwrap();
            let messages = request.get("messages").unwrap().as_array().unwrap();
            assert!(!request.get("tools").unwrap().compact().contains(SPAWN));
            let result = match round {
                0 => calls(&[("first", "update_plan", r#"{"plan":"- [ ] inspect"}"#)]),
                1 => calls(&[(
                    "second",
                    "update_plan",
                    r#"{"plan":"- [x] inspect\n- [ ] implement"}"#,
                )]),
                2 => {
                    assert_eq!(messages.iter().filter(|m| role(m) == "tool").count(), 2);
                    calls(&[("invalid", "update_plan", r#"{}"#)])
                }
                3 => {
                    assert_eq!(messages.iter().filter(|m| role(m) == "tool").count(), 3);
                    answer("Waiting for input.")
                }
                _ => panic!("unexpected extra request"),
            };
            send(conn, &result, 4, true);
            round += 1;
        });
        round
    });
    let mut app = open(&root, state.path(), address);
    app.config.ai_agent.delegation = Some(winc_config::Delegation::Off);
    app.agent.chat.input.set_text("分析整个项目并且制定计划");
    app.submit_agent();
    let session = app.agent.chat.session_id().to_owned();
    drop(stop);
    assert_eq!(server.join().unwrap(), 4);
    drop(app);
    let mut app = open(&root, state.path(), address);
    app.open_agent_chat(&session).unwrap();
    let cards = app
        .agent
        .chat
        .messages
        .iter()
        .filter_map(|m| match &m.role {
            Role::Tool(t) => Some((t.call.name.as_str(), t.status, m.text.as_ref())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(cards.len(), 2);
    assert_eq!(
        cards[0],
        (
            "task_plan",
            ToolStatus::Done,
            "- [x] inspect\n- [ ] implement"
        )
    );
    assert_eq!(cards[1].0, "update_plan");
    assert_eq!(cards[1].1, ToolStatus::Failed);
}

#[test]
fn failed_dependencies_are_not_scheduled_or_consumed() {
    let shell = Shell::default();
    let config = configured("127.0.0.1:1".parse().unwrap());
    let endpoint = Endpoint::from_config(&config).unwrap();
    let id = sessions::new_id();
    let mut failed = Snapshot::new(id.clone(), "Failed".into(), "task".into());
    failed.status = Status::Failed;
    let context = Context::Parent(Box::new(Saved {
        children: vec![Arc::new(failed)],
        interrupted_turn: BTreeSet::from([id.clone()]),
        ..Default::default()
    }));
    let events: job::Events = Arc::new(|_| panic!("no child should be started"));
    let mut group = Group::new(
        &endpoint,
        &shell,
        permissions::Scope::default(),
        &[],
        context,
        None,
        &events,
    );
    let args = Json::object([("depends_on", Json::Array(vec![Json::String(id)]))]);
    assert!(
        matches!(group.prerequisites(&args,&Cancel::default()),Err(e) if e==t!("agent-dependency-blocked"))
    );
    assert!(group.has_unread());
    assert!(
        group
            .prerequisites(
                &Json::parse(r#"{"depends_on":["other-turn"]}"#).unwrap(),
                &Cancel::default()
            )
            .is_err()
    );
    let cancelled = Cancel::default();
    cancelled.cancel();
    assert!(group.await_slot(&cancelled).is_err());
}
