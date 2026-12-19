use super::*;
use crate::app::agent::test_server::serve_requests;
use std::fs;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use tempfile::tempdir;
use winc_config::Config;

const FIRST: &str = "Read note.txt and explain the migration.";
const FOLLOWUP: &str = "保留原许可证，再给出验证命令。";
const SUMMARY: &str = "记住迁移决定和原许可证。";

fn turns(body: &Json) -> &[Json] {
    body.get("messages").unwrap().as_array().unwrap()
}

fn content(message: &Json) -> &str {
    message.get("content").and_then(Json::as_str).unwrap()
}

fn serve(connection: &mut TcpStream, body: &Json, fail_summary: bool) {
    let last = turns(body).last().unwrap();
    let (status, kind, payload) = if body.get("stream") == Some(&Json::Bool(true)) {
        let delta = if content(last).starts_with(FIRST) {
            r#"{"tool_calls":[{"index":0,"id":"read-id","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"note.txt\"}"}}]}"#.into()
        } else {
            let text = if last.get("role").and_then(Json::as_str) == Some("tool") {
                format!(
                    "archive-start{}archive-middle{}archive-end",
                    "甲".repeat(3600),
                    "乙".repeat(3600)
                )
            } else {
                "Finished the follow-up.".to_owned()
            };
            Json::object([("content", Json::String(text))]).compact()
        };
        (
            "200 OK",
            "text/event-stream",
            format!("data: {{\"choices\":[{{\"delta\":{delta}}}]}}\n\ndata: [DONE]\n\n"),
        )
    } else if fail_summary {
        (
            "503 Unavailable",
            "application/json",
            r#"{"error":{"message":"summary unavailable"}}"#.into(),
        )
    } else {
        (
            "200 OK",
            "application/json",
            format!(r#"{{"choices":[{{"message":{{"content":"{SUMMARY}"}}}}]}}"#),
        )
    };
    write!(connection, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}", payload.len()).unwrap();
}

fn provider(fail_summary: bool, exercise: impl FnOnce(&Config)) -> Vec<Json> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = Config {
        ai_base_url: Some(format!("http://{}/v1", listener.local_addr().unwrap())),
        ai_model: Some("fixture".into()),
        ai_timeout: Some(5),
        ai_context_windows: BTreeMap::from([("fixture".into(), 4096)]),
        ..Config::default()
    };
    std::thread::scope(|scope| {
        let (alive, stop) = mpsc::channel::<()>();
        let server = scope.spawn(move || {
            let mut requests = Vec::new();
            serve_requests(listener, stop, |connection, text| {
                let body = Json::parse(&text).unwrap();
                serve(connection, &body, fail_summary);
                requests.push(body);
            });
            requests
        });
        exercise(&config);
        drop(alive);
        server.join().unwrap()
    })
}

fn open(config: &Config, project: &Path, state: &Path) -> App {
    let mut app = App::for_test(Default::default(), config.clone());
    app.store.state_path = Some(state.join("state.json"));
    app.open_folder_now(project);
    app
}

fn send(app: &mut App, text: &str) {
    app.agent.chat.input.set_text(text);
    app.submit_agent();
    assert!(!app.agent.chat.running());
}

#[test]
fn automatic_and_manual_summaries_keep_visible_history_and_survive_fork_and_reopen() {
    let requests = provider(false, |config| {
        let project = tempdir().unwrap();
        let state = tempdir().unwrap();
        fs::write(project.path().join("note.txt"), "retained decision").unwrap();
        let mut app = open(config, project.path(), state.path());
        send(&mut app, FIRST);
        send(&mut app, FOLLOWUP);
        let compacted = &app.agent.chat.wire;
        assert_eq!(compacted.len(), 3, "{:?}", app.agent.chat.messages);
        assert_eq!(compacted[0].content, format!("{MARKER}{SUMMARY}"));
        assert!(compacted[1].content.starts_with(FOLLOWUP));
        assert!(app.agent.chat.messages.iter().any(|m| {
            app.agent
                .chat
                .read_body(m)
                .is_ok_and(|text| text.ends_with("archive-end"))
        }));
        assert!(app.agent.chat.messages.iter().any(|m| matches!(&m.role, Role::Tool(t) if t.call.name == "compact_context" && t.status == ToolStatus::Done && !t.expanded)));
        let original = app.agent.chat.session_id().to_owned();
        let original_wire = compacted.clone();
        send(&mut app, "/fork");
        let fork = app.agent.chat.session_id().to_owned();
        assert_ne!(fork, original);
        send(&mut app, "/compact");
        assert_eq!(
            app.agent.chat.wire,
            [ChatMessage::new("user", format!("{MARKER}{SUMMARY}"))]
        );
        drop(app);
        let mut app = open(config, project.path(), state.path());
        app.open_agent_chat(&original).unwrap();
        assert!(app.agent.chat.wire.is_empty());
        let loaded = app.agent.chat.deferred_wire().unwrap().read(None).unwrap();
        app.agent.chat.install_model_history(loaded);
        assert_eq!(app.agent.chat.wire, original_wire);
        app.open_agent_chat(&fork).unwrap();
        assert!(app.agent.chat.wire.is_empty() && app.agent.chat.deferred_wire().is_some());
        assert!(app.agent.chat.messages.iter().any(|m| {
            app.agent
                .chat
                .read_body(m)
                .is_ok_and(|text| text.ends_with("archive-end"))
        }));
        send(&mut app, "继续验证。");
        assert_eq!(
            app.agent.chat.wire.last().unwrap().content,
            "Finished the follow-up."
        );
    });
    assert!(
        requests
            .iter()
            .all(|r| r.get("model").and_then(Json::as_str) == Some("fixture"))
    );
    let summaries: Vec<_> = requests
        .iter()
        .filter(|r| r.get("stream").is_none())
        .collect();
    assert!(
        summaries.len() >= 4,
        "expected a multi-window summary plus manual compaction"
    );
    for r in &summaries {
        assert!(r.get("tools").is_none());
        assert_eq!(content(&turns(r)[0]), INSTRUCTIONS);
        assert!(
            estimate_tokens(content(&turns(r)[1])) + estimate_tokens(INSTRUCTIONS) + 1024 < 4096
        );
    }
    let pieces: Vec<_> = summaries.iter().map(|r| content(&turns(r)[1])).collect();
    let archived = pieces[..pieces.len() - 1].join("");
    for term in [
        "retained decision",
        "read-id",
        "read_file",
        "archive-start",
        "archive-middle",
        "archive-end",
    ] {
        assert!(archived.contains(term), "{term}");
    }
    assert!(pieces[1].starts_with(&format!("{MARKER}{SUMMARY}")));
    assert!(pieces.last().unwrap().contains(FOLLOWUP));
    let continued = requests
        .iter()
        .find(|r| content(turns(r).last().unwrap()).starts_with(FOLLOWUP))
        .unwrap();
    assert_eq!(content(&turns(continued)[1]), format!("{MARKER}{SUMMARY}"));
    assert!(content(turns(continued).last().unwrap()).contains(FOLLOWUP));
    assert!(!continued.compact().contains("archive-middle"));
    assert_eq!(
        content(&turns(requests.last().unwrap())[1]),
        format!("{MARKER}{SUMMARY}")
    );
}

#[test]
fn summary_service_failure_uses_a_bounded_request_and_preserves_original_history() {
    let requests = provider(true, |config| {
        let project = tempdir().unwrap();
        let state = tempdir().unwrap();
        fs::write(project.path().join("note.txt"), "decision").unwrap();
        let mut app = open(config, project.path(), state.path());
        send(&mut app, FIRST);
        let original = app.agent.chat.wire.clone();
        send(&mut app, "/compact");
        assert_eq!(app.agent.chat.wire, original);
        send(&mut app, FOLLOWUP);
        assert!(app.agent.chat.wire.starts_with(&original));
        assert_eq!(
            app.agent.chat.wire.last().unwrap().content,
            "Finished the follow-up."
        );
        assert!(app.agent.chat.messages.iter().any(|m| matches!(&m.role, Role::Tool(t) if t.call.name == "compact_context" && t.status == ToolStatus::Failed)));
    });
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.get("stream").is_none())
            .count(),
        2
    );
    let fallback = requests.last().unwrap();
    assert!(content(turns(fallback).last().unwrap()).contains(FOLLOWUP));
    assert!(!fallback.compact().contains("archive-middle"));
}

#[test]
fn sending_an_edited_historical_prompt_only_sends_the_selected_prefix() {
    let future = "SENTINEL-FROM-THE-FUTURE";
    let edited = "改成检查许可证。";
    let requests = provider(false, |config| {
        let project = tempdir().unwrap();
        let state = tempdir().unwrap();
        let mut app = open(config, project.path(), state.path());
        send(&mut app, "earlier context");
        send(&mut app, "original second question");
        send(&mut app, future);
        send(&mut app, "/compact");
        let original = app.agent.chat.session_id().to_owned();
        send(&mut app, "/fork 2");
        assert_eq!(app.agent.chat.input.text(), "original second question");
        send(&mut app, edited);
        app.open_agent_chat(&original).unwrap();
        assert!(app.agent.chat.messages.iter().any(|m| m.text == future));
    });
    let sent = requests.last().unwrap().compact();
    for kept in ["earlier context", edited] {
        assert!(sent.contains(kept), "{sent}");
    }
    for omitted in ["original second question", future, SUMMARY] {
        assert!(!sent.contains(omitted), "{sent}");
    }
}

#[test]
fn a_required_message_too_large_fails_before_summarization_and_attachments_stay_private() {
    let (config, _) = Config::parse(r#"{"ai":{"model":"small","contextWindows":{"small":1024}}}"#);
    let endpoint = Endpoint::from_config(&config).unwrap();
    let mut attachment = ChatMessage::new("user", "编辑图片");
    attachment
        .images
        .push("data:image/png;base64,hidden".into());
    attachment.response_items.push("encrypted replay".into());
    let mut history = vec![
        ChatMessage::new("system", "sys"),
        attachment,
        ChatMessage::new("assistant", "ok"),
        ChatMessage::new("user", "太长".repeat(1000)),
    ];
    let budget = transcript::Budget::new(Some(&endpoint), &[]);
    let input = source(&history[1..3]);
    assert!(
        input.contains("[1 image attachments]")
            && !input.contains("hidden")
            && !input.contains("encrypted")
    );
    assert!(
        request(
            &endpoint,
            &mut history,
            budget,
            &mut false,
            &Cancel::default(),
            &|_| panic!("unexpected summary")
        )
        .is_err()
    );
    assert_eq!(prefix(&history[3..], true), None);
    assert_eq!(prefix(&history[1..3], true), Some(2));
}

#[test]
fn context_indicator_follows_the_selected_model_and_its_configured_window() {
    let (config, _) = Config::parse(
        r#"{"ai":{"providers":[{"name":"test","model":"one",
        "models":["one","two"],"contextWindows":{"one":8192,"two":16384}}]}}"#,
    );
    let mut app = App::for_test(Default::default(), config);
    assert_eq!(app.agent_context().limit, 8192);
    app.set_agent_model("two".into());
    assert_eq!(app.agent_context().limit, 16384);
    app.agent_local_command("/context 32768");
    assert_eq!(app.agent_context().limit, 32768);
    app.agent_local_command("/context auto");
    assert_eq!(app.agent_context().limit, HISTORY_TOKENS);
    assert_eq!(app.agent_context().source, None);
}

#[test]
fn context_window_and_request_budget_follow_the_same_model_source() {
    let (config, problems) = Config::parse(
        r#"{"ai":{"providers":[
      {"name":"First","model":"workbuddy/deepseek-v4.1-flash"},
      {"name":"Second","model":"workbuddy/deepseek-v4.1-flash","reportedContextWindows":{"workbuddy/deepseek-v4.1-flash":32768}}
    ]}}"#,
    );
    assert!(problems.is_empty());
    let mut app = App::for_test(Default::default(), config);
    let input = [ChatMessage::new("user", "甲".repeat(60_000))];
    for (provider, expected, compact) in [(1, 1_000_000, false), (2, 32768, true)] {
        app.select_project_ai_provider(provider);
        let endpoint = Endpoint::from_service(app.agent_service().unwrap()).unwrap();
        assert_eq!(app.agent_context().limit, expected);
        assert_eq!(endpoint.context_window, Some(expected));
        assert_eq!(
            transcript::Budget::new(Some(&endpoint), &[]).needs_compaction(&input),
            compact
        );
    }
}

#[test]
fn summary_keeps_the_latest_image_set_together_without_putting_bytes_in_text() {
    let mut first = ChatMessage::new("user", "old");
    first.images.push("old-image".into());
    let mut last = ChatMessage::new("user", "new");
    last.images = vec!["new-image-a".into(), "new-image-b".into()];
    let wire = [first, last, ChatMessage::new("assistant", "answer")];
    let mut summary = ChatMessage::new("user", MARKER);
    carry_images(&mut summary, wire.iter().rev(), 1024);
    assert!(summary.images.is_empty());
    carry_images(&mut summary, wire.iter().rev(), 2048);
    assert_eq!(summary.images, wire[1].images);
    assert!(!source(&wire).contains("new-image-"));
}
