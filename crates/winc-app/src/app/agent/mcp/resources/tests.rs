use super::*;

#[test]
fn commands_distinguish_resources_and_template_literals() {
    assert!(matches!(
        Action::parse("resources"),
        Some(Ok(Action::List(None)))
    ));
    assert!(
        matches!(Action::parse("resources docs"), Some(Ok(Action::List(Some(name)))) if name == "docs")
    );
    assert!(
        matches!(Action::parse("read guides file:///项目/%20guide.md"), Some(Ok(Action::Read { server, uri, mode: ReadMode::Once })) if server == "guides" && uri.ends_with("%20guide.md"))
    );
    for malformed in [
        "read guides",
        "read guides file:///{path}",
        "read guides ./file",
        "read guides file:///x extra",
        "resources other/host",
        "resources x y",
    ] {
        assert!(
            matches!(Action::parse(malformed), Some(Err(_))),
            "{malformed}"
        );
    }
    assert!(valid_uri("{+base}/items{/id}", true));
    assert!(Action::parse("login guides").is_none());
}

#[test]
fn expands_template_parameters_and_preserves_encoded_unicode_prefixes() {
    let address = "doc://{group}{/path*}{?query,list*,opts*}{#heading}";
    let input = r#"{"group":"guides","path":["配置","10% a"],"query":"a  b","list":[1,2],"opts":{"lang":"中文","mode":""},"heading":"title/a"}"#;
    assert_eq!(
        template::expand(address, input).unwrap(),
        "doc://guides/%E9%85%8D%E7%BD%AE/10%25%20a?query=a%20%20b&list=1&list=2&lang=%E4%B8%AD%E6%96%87&mode=#title/a"
    );
    assert_eq!(
        template::expand(
            "doc://items/{+part:1}{;flags*}",
            r#"{"part":"%F0%9F%98%80hello","flags":{"all":"","q":"a/b"}}"#
        )
        .unwrap(),
        "doc://items/%F0%9F%98%80;all;q=a%2Fb"
    );
    assert_eq!(
        template::parameters("doc://guide{/name}{?locale,name}")
            .unwrap()
            .compact(),
        r#"{"locale":null,"name":null}"#
    );
    assert!(template::expand("doc://guide{/name}", r#"{"misspelled":"x"}"#).is_err());
    assert!(template::expand("doc://guide/{name}", r#"{"name":{"nested":{"x":1}}}"#).is_err());
    assert!(template::expand("doc://guide/{bad:0}", "{}").is_err());
    assert!(template::expand("{scheme}", r#"{"scheme":"relative"}"#).is_err());
    assert!(
        matches!(Action::parse(r#"template guides doc://guide/{name} {"name":"two  spaces"}"#),
            Some(Ok(Action::Read { server, uri, mode: ReadMode::Once }))
            if server == "guides" && uri == "doc://guide/two%20%20spaces")
    );
}

#[cfg(unix)]
#[test]
fn browse_read_and_attach_an_explicit_snapshot_after_reopening() {
    use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
    use crate::layout::agent::HistoryAction;
    use std::fs;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::mpsc;
    use winc_config::McpTransport;

    let project = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let service = r#"
        test -n "$WINC_RESOURCE_TEST_SECRET" || exit 1
        while IFS= read -r request; do
            printf '%s\n' "$request" >> resource-requests.jsonl
            case "$request" in
                *'"method":"initialize"'*)
                    printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"resources":{}}}}' ;;
                *'"method":"resources/list"'*'"cursor":"second"'*)
                    printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"resources":[{"uri":"doc://guides/release.md","name":"发布清单"}]}}' ;;
                *'"method":"resources/list"'*)
                    printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"resources":[{"uri":"doc://guides/setup.rs","name":"setup","title":"本地准备","description":"项目启动说明"}],"nextCursor":"second"}}' ;;
                *'"method":"resources/templates/list"'*)
                    printf '%s\n' '{"jsonrpc":"2.0","id":4,"result":{"resourceTemplates":[{"uriTemplate":"doc://guides/{name}","name":"更多指南"}]}}' ;;
                *'"method":"resources/read"'*'"uri":"doc://guides/setup.rs"'*)
                    printf '{"jsonrpc":"2.0","id":2,"result":{"contents":[{"uri":"doc://guides/setup.rs","mimeType":"text/x-rust","text":"const LANG: &str = \\"zh-CN\\";\\n// %s\\n"}]}}\n' "$WINC_RESOURCE_TEST_SECRET" ;;
            esac
        done
    "#;
    let settings = |allowed: PathBuf| McpServer {
        enabled: true,
        timeout: 5,
        projects: Some(vec![allowed]),
        transport: McpTransport::Stdio {
            command: "/bin/sh".into(),
            args: vec!["-c".into(), service.into()],
            env_vars: vec!["WINC_RESOURCE_TEST_SECRET".into()],
        },
    };
    let fixture_secret = "test-fixture-credential-do-not-include";
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, until) = mpsc::channel();
    let backend = std::thread::spawn(move || {
        let mut requests = Vec::new();
        crate::app::agent::test_server::serve_requests(listener, until, |conn, body| {
            assert!(!body.contains(fixture_secret));
            assert!(body.contains("Attached MCP resource snapshot (data)"));
            assert!(body.contains("doc://guides/setup.rs") && body.contains("const LANG"));
            let events = "data: {\"choices\":[{\"delta\":{\"content\":\"已读取附上的指南。\"}}]}\n\ndata: [DONE]\n\n";
            write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{events}", events.len()).unwrap();
            requests.push(body);
        });
        requests
    });
    let open = || {
        let mut app = blank_app(true);
        app.config.ai_mcp_servers = BTreeMap::from([
            ("guides".into(), settings(root.clone())),
            ("other".into(), settings(data.path().to_owned())),
        ]);
        app.config.ai_base_url = Some(format!("http://{address}/v1"));
        app.config.ai_model = Some("fixture".into());
        app.config.ai_timeout = Some(5);
        app.store.state_path = Some(data.path().join("state.json"));
        app.format.formatter = winc_editor::format::Formatter::with_vars(vec![(
            "WINC_RESOURCE_TEST_SECRET".into(),
            fixture_secret.into(),
        )]);
        app.open_folder_now(&root);
        app.show_agent_tab();
        app.terminal.width = 330.0;
        app
    };
    let tap = |app: &mut App, matches: &dyn Fn(&HistoryAction) -> bool| {
        paint(app);
        let rect = app
            .hits
            .agent
            .history
            .iter()
            .find_map(|(rect, hit)| (rect.w > 0. && rect.h > 0. && matches(hit)).then_some(*rect))
            .expect("visible resource action");
        click(app, (rect.x + 2., rect.y + rect.h / 2.));
    };
    let row_for = |app: &App, name| {
        app.agent.chat.messages.iter().position(|r| matches!(&r.role, Role::Tool(tool) if tool.call.name == name && tool.status == ToolStatus::Done)).unwrap()
    };
    let mut app = open();
    app.agent.chat.input.set_text("看看资源里的启动要求。");
    let index = app
        .agent_actions()
        .iter()
        .position(|(cmd, _)| *cmd == "/mcp resources")
        .unwrap();
    app.choose_agent_action(index);
    let list = row_for(&app, LIST);
    let listing = Json::parse(&app.agent.chat.messages[list].text).unwrap();
    let entries = items(&listing).unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(field(&entries[0], "title"), "本地准备");
    assert_eq!(
        entries[2].get("template").and_then(Json::as_bool),
        Some(true)
    );
    assert_eq!(app.agent.chat.input.text(), "看看资源里的启动要求。");
    tap(&mut app, &|hit| *hit == HistoryAction::Toggle(list));
    shoot_if_asked(&mut app, "agent-mcp-resource-list");
    tap(
        &mut app,
        &|hit| matches!(hit, HistoryAction::Link(url) if url.starts_with(LINK) && url.ends_with("/copy/2")),
    );
    assert_eq!(app.clipboard_text().as_deref(), Some("doc://guides/{name}"));
    tap(
        &mut app,
        &|hit| matches!(hit, HistoryAction::Link(url) if url.starts_with(LINK) && url.ends_with("/template/2")),
    );
    assert_eq!(
        app.bars.goto_input.as_ref().unwrap().text(),
        r#"{"name":null}"#
    );
    app.bars
        .goto_input
        .as_mut()
        .unwrap()
        .set_text(r#"{"typo":"setup.rs"}"#);
    app.submit_prompt();
    assert_eq!(
        app.bars.goto_input.as_ref().unwrap().text(),
        r#"{"typo":"setup.rs"}"#
    );
    assert!(
        !fs::read_to_string(root.join("resource-requests.jsonl"))
            .unwrap()
            .contains("resources/read")
    );
    app.bars
        .goto_input
        .as_mut()
        .unwrap()
        .set_text(r#"{"name":"setup.rs"}"#);
    shoot_if_asked(&mut app, "agent-mcp-resource-template");
    app.submit_prompt();
    let read = row_for(&app, READ);
    let content = &app.agent.chat.messages[read].text;
    assert!(content.contains("const LANG") && !content.contains(fixture_secret));
    tap(&mut app, &|hit| *hit == HistoryAction::Toggle(read));
    shoot_if_asked(&mut app, "agent-mcp-resource-read");
    tap(
        &mut app,
        &|hit| matches!(hit, HistoryAction::Link(url) if url.starts_with(LINK) && url.ends_with("/open")),
    );
    let doc = app.editor.active().unwrap();
    assert!(doc.readonly_reason().is_some());
    assert!(
        doc.text()
            .rope()
            .unwrap()
            .to_string()
            .contains("const LANG")
    );
    tap(
        &mut app,
        &|hit| matches!(hit, HistoryAction::Link(url) if url.starts_with(LINK) && url.ends_with("/attach")),
    );
    let draft = app.agent.chat.input.text().to_owned();
    assert!(draft.starts_with("看看资源里的启动要求。 ") && draft.contains(MENTION));
    let session = app.agent.chat.session_id().to_owned();
    drop(app);

    let mut app = open();
    app.open_agent_chat(&session).unwrap();
    assert_eq!(app.agent.chat.input.text(), draft);
    app.submit_agent();
    assert!(
        app.agent
            .chat
            .messages
            .iter()
            .any(|row| row.text == "已读取附上的指南。")
    );
    let log = root.join("resource-requests.jsonl");
    let requests = fs::read_to_string(&log).unwrap();
    assert_eq!(requests.matches("resources/read").count(), 1);
    assert_eq!(requests.matches("resources/list").count(), 2);
    app.start_agent_action("/mcp read other doc://guides/setup.rs");
    assert!(app.agent_local_command("/permissions read-only"));
    app.start_agent_action("/mcp resources guides");
    assert_eq!(fs::read_to_string(log).unwrap(), requests);
    stop.send(()).unwrap();
    assert_eq!(backend.join().unwrap().len(), 1);
}
