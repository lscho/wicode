use super::*;
use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
use crate::layout::agent::HistoryAction;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;

fn open(root: &Path, state: &Path, address: std::net::SocketAddr) -> App {
    let mut app = blank_app(true);
    app.config = winc_config::Config {
        ai_base_url: Some(format!("http://{address}/v1")),
        ai_model: Some("goal-fixture".into()),
        ai_timeout: Some(10),
        ..Default::default()
    };
    app.store.state_path = Some(state.join("state.json"));
    app.open_folder_now(root);
    app.show_agent_tab();
    app.terminal.width = 330.0;
    app
}

fn submit(app: &mut App, command: &str) {
    app.agent.chat.input.set_text(command);
    app.submit_agent();
}

fn content(text: &str) -> Json {
    Json::object([("content", Json::String(text.into()))])
}

fn call(id: &str, name: &str, arguments: &str) -> Json {
    Json::object([(
        "tool_calls",
        Json::Array(vec![Json::object([
            ("index", Json::Number(0.0)),
            ("id", Json::String(id.into())),
            (
                "function",
                Json::object([
                    ("name", Json::String(name.into())),
                    ("arguments", Json::String(arguments.into())),
                ]),
            ),
        ])]),
    )])
}

fn send(conn: &mut TcpStream, delta: Json, tokens: Option<usize>, finished: bool) {
    let mut data = format!(
        "data: {{\"choices\":[{{\"delta\":{}}}]}}\n\n",
        delta.compact()
    );
    if let Some(tokens) = tokens {
        data.push_str(&format!(
            "data: {{\"choices\":[],\"usage\":{{\"total_tokens\":{tokens}}}}}\n\n"
        ));
    }
    if finished {
        data.push_str("data: [DONE]\n\n");
    }
    write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}", data.len()).unwrap();
}

#[test]
fn builtin_goal_continues_across_model_turns_and_reopens_at_its_budget() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    std::fs::write(root.join("status.md"), "fixture evidence").unwrap();
    let model = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = model.local_addr().unwrap();
    let (stop, until) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let mut bodies = Vec::new();
        crate::app::agent::test_server::serve_requests(model, until, |conn, body| {
            let (delta, tokens) = match bodies.len() {
                0 => (content("第一步已核对。"), 12),
                1 => (call("at-limit", "read_file", r#"{"path":"status.md"}"#), 11),
                2 => (call("read", "read_file", r#"{"path":"status.md"}"#), 7),
                3 => (
                    call(
                        "done",
                        builtin::TOOL,
                        r#"{"status":"complete","evidence":"状态文档已核对。"}"#,
                    ),
                    8,
                ),
                _ => panic!("unexpected goal request: {body}"),
            };
            bodies.push(body);
            send(conn, delta, Some(tokens), true);
        });
        bodies
    });
    let mut app = open(&root, state.path(), address);
    assert!(app.agent_local_command("/permissions read-only"));
    let objective = "核对状态文档，并按结果验证两个检查点";
    submit(&mut app, &format!("/goal --budget 20 {objective}"));
    let goal = app.agent.chat.goal_progress().unwrap();
    assert_eq!(
        (&*goal.status, goal.tokens, goal.budget),
        ("budgetLimited", 23, Some(20))
    );
    assert!(
        !app.agent
            .chat
            .messages
            .iter()
            .any(|m| matches!(&m.role, Role::Tool(_)))
    );
    let session = app.agent.chat.session_id().to_owned();
    drop(app);

    let mut app = open(&root, state.path(), address);
    app.open_agent_chat(&session).unwrap();
    assert_eq!(app.agent.chat.goal_progress().unwrap().tokens, 23);
    submit(&mut app, "/goal resume");
    assert_eq!(
        app.agent.chat.goal_progress().unwrap().status,
        "budgetLimited"
    );
    submit(&mut app, "/goal budget 50");
    assert_eq!(app.agent.chat.goal_progress().unwrap().status, "paused");
    submit(&mut app, "/goal resume");
    let goal = app.agent.chat.goal_progress().unwrap();
    assert_eq!(
        (&*goal.status, goal.tokens, goal.budget),
        ("complete", 38, Some(50))
    );
    assert_eq!(app.agent.chat.session_id(), session);
    assert!(
        !app.agent_actions()
            .iter()
            .any(|(cmd, _)| *cmd == "/goal resume")
    );
    paint(&mut app);
    shoot_if_asked(&mut app, "agent-builtin-goal");
    let hit = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(rect, action)| matches!(action, HistoryAction::GoalDetails).then_some(*rect))
        .unwrap();
    click(&mut app, (hit.x + hit.w / 2.0, hit.y + hit.h / 2.0));
    let detail = app
        .editor
        .active()
        .unwrap()
        .text()
        .rope()
        .unwrap()
        .to_string();
    assert!(detail.contains("38 / 50") && detail.contains("状态文档已核对。"));

    submit(&mut app, "/goal clear");
    drop(app);
    let mut app = open(&root, state.path(), address);
    app.open_agent_chat(&session).unwrap();
    assert!(app.agent.chat.goal_progress().is_none());

    stop.send(()).unwrap();
    let bodies = server.join().unwrap();
    assert_eq!(bodies.len(), 4);
    assert!(
        bodies[1].contains("第一步已核对。") && bodies[1].contains("Continue the authorized goal")
    );
    assert!(bodies[2].contains(objective));
    assert!(bodies[3].contains("fixture evidence"));
    assert!(
        bodies
            .iter()
            .all(|b| !b.contains("\"name\":\"run_command\"")
                && b.contains("\"name\":\"report_goal\""))
    );
}

#[test]
fn builtin_goal_resumes_failed_request_with_saved_tool_results_and_estimated_usage() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    std::fs::write(root.join("status.md"), "saved result").unwrap();
    let model = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = model.local_addr().unwrap();
    let (stop, until) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let mut count = 0;
        crate::app::agent::test_server::serve_requests(model, until, |conn, body| {
            match count {
                0 => send(
                    conn,
                    call("read-once", "read_file", r#"{"path":"status.md"}"#),
                    Some(19),
                    true,
                ),
                1 => send(conn, content("stream broke"), None, false),
                2 => {
                    assert!(body.contains("saved result") && body.contains("read-once"));
                    send(
                        conn,
                        call(
                            "blocked",
                            builtin::TOOL,
                            r#"{"status":"blocked","evidence":"Need the deployment manifest."}"#,
                        ),
                        None,
                        true,
                    );
                }
                _ => panic!("unexpected goal request"),
            }
            count += 1;
        });
        count
    });
    let mut app = open(&root, state.path(), address);
    submit(&mut app, "/goal Verify the release");
    let goal = app.agent.chat.goal_progress().unwrap();
    assert_eq!((&*goal.status, goal.tokens), ("blocked", 19));
    assert!(app.agent.chat.retry_row().is_some());
    let session = app.agent.chat.session_id().to_owned();
    drop(app);
    std::fs::remove_file(root.join("status.md")).unwrap();

    let mut app = open(&root, state.path(), address);
    app.open_agent_chat(&session).unwrap();
    submit(&mut app, "/goal resume");
    let goal = app.agent.chat.goal_progress().unwrap();
    assert_eq!(goal.status, "blocked");
    assert!(goal.estimated && goal.tokens > 19);
    assert!(goal.details().contains("Need the deployment manifest."));
    assert!(app.agent.chat.retry_row().is_none());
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
fn builtin_goal_pause_cancels_active_work_and_reload_keeps_the_record() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let mut app = open(&root, state.path(), "127.0.0.1:1".parse().unwrap());
    let (id, cancel) = app.agent.chat.begin();
    let objective = Request::Set {
        objective: "Verify the release".into(),
        budget: Some(200),
    };
    let goal = Progress::start_builtin(&objective, None).unwrap();
    app.agent.chat.goal = Some(goal.clone());
    let (control, controls) = mpsc::channel();
    app.agent.chat.goal_commands = Some(control);
    let mut goal = builtin::Run::new(goal, controls);
    submit(&mut app, "/goal pause");
    assert!(cancel.is_cancelled());
    let (send, events) = mpsc::channel();
    assert!(!goal.sync(&cancel, &|event| send.send(event).unwrap()));
    drop(send);
    for event in events {
        app.agent_update(id, event);
    }
    app.agent_update(id, AgentEvent::Done);
    let session = app.agent.chat.session_id().to_owned();
    drop(app);
    let mut app = open(&root, state.path(), "127.0.0.1:1".parse().unwrap());
    app.open_agent_chat(&session).unwrap();
    let goal = app.agent.chat.goal_progress().unwrap();
    assert_eq!((&*goal.status, goal.budget), ("paused", Some(200)));
}
