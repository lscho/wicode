use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use winc_config::McpTransport;

fn scope() -> permissions::Scope {
    permissions::Scope::new(AgentPermission::Default, false)
}

fn plan(name: &str, transport: McpTransport, root: &Path) -> Plan {
    Plan::new(
        &BTreeMap::from([(
            name.into(),
            McpServer {
                enabled: true,
                projects: Some(vec![root.to_owned()]),
                timeout: 4,
                transport,
            },
        )]),
        Some(root),
    )
}

fn http_plan(url: String, root: &Path, client: Option<&str>) -> Plan {
    plan(
        "project-issues",
        McpTransport::Http {
            url,
            bearer_token_env_var: None,
            header_env_vars: BTreeMap::new(),
            oauth_client_id: client.map(str::to_owned),
            oauth_scopes: Vec::new(),
        },
        root,
    )
}

fn call(definition: &ToolDef, id: &str) -> ai::ToolCall {
    ai::ToolCall {
        id: id.into(),
        name: definition.name.to_string(),
        arguments: r#"{"number":17}"#.into(),
    }
}

#[test]
fn aliases_bind_the_full_server_name_tool_schema_and_oauth_login() {
    let config = |url: &str| McpServer {
        enabled: true,
        projects: None,
        timeout: 10,
        transport: McpTransport::Http {
            url: url.into(),
            bearer_token_env_var: None,
            header_env_vars: BTreeMap::new(),
            oauth_client_id: None,
            oauth_scopes: vec![],
        },
    };
    let servers = BTreeMap::from([
        (
            "team-development".into(),
            config("https://example.test/mcp"),
        ),
        (
            "team-development-secondary".into(),
            config("https://example.test/mcp"),
        ),
    ]);
    let plan = Plan::new(&servers, None);
    let tool = Json::parse(r#"{"name":"find_议题","inputSchema":{"type":"object"}}"#).unwrap();
    let (_, first) = definition(&plan.specs[0], Some("first-login"), &tool).unwrap();
    assert!(
        first.name.len() <= 64
            && first
                .name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
    );
    assert_ne!(
        first.name,
        definition(&plan.specs[0], Some("another-login"), &tool)
            .unwrap()
            .1
            .name
    );
    assert_ne!(
        first.name,
        definition(&plan.specs[1], Some("first-login"), &tool)
            .unwrap()
            .1
            .name
    );
    let changed =
        Json::parse(r#"{"name":"find_议题","inputSchema":{"type":"object","required":["query"]}}"#)
            .unwrap();
    assert_ne!(
        first.name,
        definition(&plan.specs[0], Some("first-login"), &changed)
            .unwrap()
            .1
            .name
    );
    let limited = Plan::new(&servers, None)
        .permitted(Some(vec!["mcp:team-development/find_议题".into()]), None);
    assert_eq!(limited.candidates().count(), 1);
}

#[cfg(unix)]
#[test]
fn stdio_discovers_pages_and_sends_only_approved_calls() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let transport = McpTransport::Stdio {
        command: "/bin/sh".into(),
        args: vec!["-c".into(), r#"
            test "$REGION" = fixture || exit 1
            test -z "$UNRELATED" || exit 1
            touch initialized
            while IFS= read -r request; do
                case "$request" in
                    *'"method":"initialize"'*)
                        printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","capabilities":{"tools":{}}}}' ;;
                    *'"cursor":"page-two"'*)
                        printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"tools":[{"name":"lookup","inputSchema":{"type":"object"}}]}}' ;;
                    *'"method":"tools/list"'*)
                        printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"count","inputSchema":{"type":"object"}}],"nextCursor":"page-two"}}' ;;
                    *'"method":"tools/call"'*)
                        printf '%s\n' "$request" >> received
                        printf '%s\n' '{"jsonrpc":"2.0","id":4,"result":{"content":[{"type":"text","text":"{\"value\":17}"}],"structuredContent":{"value":17}}}' ;;
                esac
            done
            "#.into()],
        env_vars: vec!["REGION".into()],
    };
    let shell = Shell::with_vars(vec![
        ("PATH".into(), "/bin:/usr/bin".into()),
        ("REGION".into(), "fixture".into()),
        ("UNRELATED".into(), "other".into()),
    ]);
    let plan = plan("local", transport, root);
    let cancel = Cancel::default();
    let readonly = permissions::Scope::new(AgentPermission::ReadOnly, false);
    assert!(
        plan.connect(Some(root), readonly, &shell, &cancel)
            .tools
            .is_empty()
    );
    assert!(!root.join("initialized").exists());
    let mut catalog = plan.connect(Some(root), scope(), &shell, &cancel);
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    assert_eq!(catalog.tools.len(), 2);
    let entry = catalog
        .tools
        .values()
        .find(|tool| tool.label.name == "lookup")
        .unwrap();
    let call = call(&entry.definition, "lookup");
    let (status, _) = catalog.call(
        &call,
        &cancel,
        &|request| {
            assert!(request.title.contains("local · lookup"));
            assert!(request.detail.contains("17"));
            Decision::Deny
        },
        &|_| {},
    );
    assert_eq!(status, ToolStatus::Denied);
    assert!(!root.join("received").exists());
    let (status, result) = catalog.call(&call, &cancel, &|_| Decision::Allow, &|_| {});
    assert_eq!(status, ToolStatus::Done);
    assert_eq!(
        Json::parse(&result).unwrap().get("value"),
        Some(&Json::Number(17.0))
    );
    let sent = std::fs::read_to_string(root.join("received")).unwrap();
    assert_eq!(sent.lines().count(), 1);
    assert!(sent.contains(r#""name":"lookup""#));
}

struct Request {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
}

fn receive(stream: &TcpStream) -> Request {
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(6)))
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap().to_owned();
    let path = parts.next().unwrap().to_owned();
    let mut headers = BTreeMap::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap() == 0 || line.trim().is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let mut body = vec![
        0;
        headers
            .get("content-length")
            .map_or(0, |n| n.parse().unwrap())
    ];
    reader.read_exact(&mut body).unwrap();
    Request {
        method,
        path,
        headers,
        body: String::from_utf8(body).unwrap(),
    }
}

fn reply(mut conn: &TcpStream, status: &str, headers: &[(&str, &str)], body: &str) {
    write!(
        conn,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    )
    .unwrap();
    for (key, value) in headers {
        write!(conn, "{key}: {value}\r\n").unwrap();
    }
    write!(conn, "\r\n{body}").unwrap();
}

struct Server {
    origin: String,
    stop: Option<mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    fn spawn(mut handle: impl FnMut(&str, Request, TcpStream) + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let base = origin.clone();
        let (tx, rx) = mpsc::channel();
        let join = std::thread::spawn(move || {
            while rx.try_recv() == Err(mpsc::TryRecvError::Empty) {
                match listener.accept() {
                    Ok((conn, _)) => handle(&base, receive(&conn), conn),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2))
                    }
                    Err(e) => panic!("{e}"),
                }
            }
        });
        Self {
            origin,
            stop: Some(tx),
            join: Some(join),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.take();
        let result = self.join.take().unwrap().join();
        if !std::thread::panicking() {
            result.unwrap();
        }
    }
}

fn response(message: &Json, result: Json) -> String {
    rpc([
        ("id", message.get("id").unwrap().clone()),
        ("result", result),
    ])
    .compact()
}

fn initialize(message: &Json) -> String {
    response(
        message,
        Json::parse(r#"{"protocolVersion":"2025-06-18","capabilities":{"tools":{}}}"#).unwrap(),
    )
}

fn list(message: &Json) -> String {
    response(
        message,
        Json::parse(r#"{"tools":[{"name":"lookup_issue","inputSchema":{"type":"object"}}]}"#)
            .unwrap(),
    )
}

#[test]
fn mcp_resource_watch_resumes_sse_and_reads_once_after_the_expected_update() {
    let (tx, rx) = mpsc::channel();
    let mut opened = None;
    let server = Server::spawn(move |_, req, conn| {
        let json = [("Content-Type", "application/json")];
        if req.method == "DELETE" {
            assert_eq!(req.headers["mcp-session-id"], "watch-session");
            reply(&conn, "204 No Content", &[], "");
            return;
        }
        if req.method == "GET" {
            assert_eq!(req.headers["mcp-session-id"], "watch-session");
            assert_eq!(req.headers["mcp-protocol-version"], "2025-11-25");
            assert_eq!(req.headers["accept"], "text/event-stream");
            let body = if let Some(start) = opened {
                assert_eq!(req.headers["last-event-id"], "watch-1");
                assert!(Instant::now().duration_since(start) >= Duration::from_millis(100));
                "id: watch-2\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/resources/updated\",\"params\":{\"uri\":\"doc://report/summary/part\"}}\n\n"
            } else {
                opened = Some(Instant::now());
                assert!(!req.headers.contains_key("last-event-id"));
                "retry: 100\nid: watch-1\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/resources/updated\",\"params\":{\"uri\":\"doc://report/summary-old\"}}\n\n"
            };
            reply(
                &conn,
                "200 OK",
                &[("Content-Type", "text/event-stream")],
                body,
            );
            return;
        }
        let message = Json::parse(&req.body).unwrap();
        let method = message.get("method").and_then(Json::as_str).unwrap();
        tx.send(method.to_owned()).unwrap();
        match method {
            "initialize" => reply(&conn, "200 OK", &[("Content-Type", "application/json"), ("Mcp-Session-Id", "watch-session")], &response(&message, Json::parse(r#"{"protocolVersion":"2025-11-25","capabilities":{"resources":{"subscribe":true}}}"#).unwrap())),
            "notifications/initialized" => reply(&conn, "202 Accepted", &[], ""),
            "resources/subscribe" | "resources/unsubscribe" => reply(&conn, "200 OK", &json, &response(&message, Json::Object(Default::default()))),
            "resources/read" => reply(&conn, "200 OK", &json, &response(&message, Json::parse(r#"{"contents":[{"uri":"doc://report/summary","text":"Version 2"}]}"#).unwrap())),
            _ => panic!("unexpected method {method}"),
        }
    });
    let root = tempfile::tempdir().unwrap();
    let plan = http_plan(format!("{}/mcp", server.origin), root.path(), None);
    let cancel = Cancel::default();
    let events = std::cell::RefCell::new(Vec::new());
    let action = Action::from(Some(&commands::Request::McpResource(
        resources::Action::parse("watch project-issues doc://report/summary")
            .unwrap()
            .unwrap(),
    )))
    .unwrap();
    plan.run_action(
        action,
        Some(root.path()),
        scope(),
        &Shell::default(),
        &cancel,
        &|event| events.borrow_mut().push(event),
        &|_| Decision::Deny,
        None,
    )
    .unwrap();
    drop(server);
    let methods: Vec<_> = rx.into_iter().collect();
    assert_eq!(
        methods,
        [
            "initialize",
            "notifications/initialized",
            "resources/subscribe",
            "resources/unsubscribe",
            "resources/read"
        ]
    );
    assert!(events.borrow().iter().any(|event| matches!(event, AgentEvent::Log(_, text) if text == t!("agent-mcp-watch-reconnecting"))));
    assert!(events.borrow().iter().any(|event| matches!(event, AgentEvent::Result { status: ToolStatus::Done, output, .. } if output.contains("Version 2"))));
}

#[cfg(unix)]
#[test]
fn mcp_stdio_resource_watch_unsubscribes_when_stopped() {
    let root = tempfile::tempdir().unwrap();
    let transport = McpTransport::Stdio {
        command: "/bin/sh".into(),
        args: vec!["-c".into(), r#"
            while IFS= read -r request; do
                case "$request" in
                    *'"method":"initialize"'*)
                        printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"resources":{"subscribe":true}}}}' ;;
                    *'"method":"resources/subscribe"'*)
                        printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{}}' ;;
                    *'"method":"resources/unsubscribe"'*)
                        printf stopped > stopped
                        printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{}}' ;;
                    *'"method":"resources/read"'*) printf unexpected > unexpected ;;
                esac
            done
        "#.into()],
        env_vars: Vec::new(),
    };
    let plan = plan("fixture", transport, root.path());
    let cancel = Cancel::default();
    let events = std::cell::RefCell::new(Vec::new());
    let action = Action::Resource(
        resources::Action::parse("watch fixture doc://fixture/data")
            .unwrap()
            .unwrap(),
    );
    plan.run_action(action, Some(root.path()), scope(), &Shell::default(), &cancel, &|event| {
        if matches!(&event, AgentEvent::Log(_, status) if status == t!("agent-mcp-watch-waiting")) {
            cancel.cancel();
        }
        events.borrow_mut().push(event);
    }, &|_| Decision::Deny, None).unwrap();
    assert!(root.path().join("stopped").is_file());
    assert!(!root.path().join("unexpected").exists());
    assert!(events.borrow().iter().any(|event| matches!(
        event,
        AgentEvent::Result {
            status: ToolStatus::Interrupted,
            ..
        }
    )));
}

#[test]
#[cfg(unix)]
fn continuous_resources_reconnect_deduplicate_updates_and_unsubscribe() {
    let root = tempfile::tempdir().unwrap();
    let transport = McpTransport::Stdio {
        command: "/bin/sh".into(),
        args: vec!["-c".into(), r#"
            if [ -f started ]; then
                resumed=yes
            else
                printf first > started
                resumed=no
            fi
            reads=0
            while IFS= read -r request; do
                case "$request" in
                    *'"method":"initialize"'*)
                        printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"resources":{"subscribe":true}}}}' ;;
                    *'"method":"resources/subscribe"'*)
                        printf '%s\n' 'subscribed' >> trace
                        printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{}}'
                        printf '%s\n' '{"jsonrpc":"2.0","method":"notifications/resources/updated","params":{"uri":"doc://fixture/data"}}' ;;
                    *'"method":"resources/read"'*)
                        reads=$((reads + 1))
                        revision=$reads
                        [ "$resumed" = yes ] && revision=$((revision + 1))
                        printf '{"jsonrpc":"2.0","id":%s,"result":{"contents":[{"uri":"doc://fixture/data","text":"Version %s"}]}}\n' "$((reads + 2))" "$revision"
                        if [ "$resumed" = no ] && [ "$reads" -eq 2 ]; then
                            exit 0
                        fi ;;
                    *'"method":"resources/unsubscribe"'*)
                        printf '%s\n' 'unsubscribed' >> trace
                        printf '%s\n' '{"jsonrpc":"2.0","id":5,"result":{}}' ;;
                esac
            done
        "#.into()],
        env_vars: Vec::new(),
    };
    let plan = plan("fixture", transport, root.path());
    let cancel = Cancel::default();
    let deadline = cancel.clone();
    let (finished, wait) = std::sync::mpsc::channel();
    let watchdog = std::thread::spawn(move || {
        if wait.recv_timeout(Duration::from_secs(7)).is_err() {
            deadline.cancel();
        }
    });
    let events = std::cell::RefCell::new(Vec::new());
    let action = Action::Resource(
        resources::Action::parse("follow fixture doc://fixture/data")
            .unwrap()
            .unwrap(),
    );
    plan.run_action(
        action,
        Some(root.path()),
        scope(),
        &Shell::default(),
        &cancel,
        &|event| {
            if matches!(&event, AgentEvent::Result { output, .. } if output.contains("Version 3")) {
                cancel.cancel();
            }
            events.borrow_mut().push(event);
        },
        &|_| Decision::Deny,
        None,
    )
    .unwrap();
    finished.send(()).unwrap();
    watchdog.join().unwrap();

    let events = events.into_inner();
    let versions = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Result {
                status: ToolStatus::Done,
                output,
                ..
            } => {
                let data = Json::parse(output).unwrap();
                Some(
                    data.get("items").unwrap().as_array().unwrap()[0]
                        .get("text")
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .to_owned(),
                )
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(versions, ["Version 1", "Version 2", "Version 3"]);
    assert_eq!(
        std::fs::read_to_string(root.path().join("trace")).unwrap(),
        "subscribed\nsubscribed\nunsubscribed\n"
    );
    let activity = events
        .into_iter()
        .find_map(|event| match event {
            AgentEvent::Started(call) if call.name == resources::FOLLOW => Some(call),
            _ => None,
        })
        .unwrap();
    let link = format!("{}{}/follow", resources::LINK, activity.id);
    let row = Message {
        role: Role::Tool(Activity {
            call: activity,
            status: ToolStatus::Interrupted,
            expanded: true,
            history: Default::default(),
        }),
        text: "".into(),
    };
    assert!(resources::owns_link(&row, &link));
}

#[test]
fn http_form_reply_can_arrive_after_the_network_timeout() {
    let mut pending = None;
    let server = Server::spawn(move |_, req, mut conn| {
        let json = [("Content-Type", "application/json")];
        if req.method == "DELETE" {
            reply(&conn, "204 No Content", &[], "");
            return;
        }
        let message = Json::parse(&req.body).unwrap();
        match message.get("method").and_then(Json::as_str) {
            Some("initialize") => {
                let capability = message.get("params").unwrap().get("capabilities").unwrap();
                let modes = capability.get("elicitation").unwrap();
                assert!(modes.get("form").is_some() && modes.get("url").is_some());
                reply(
                    &conn,
                    "200 OK",
                    &[json[0], ("MCP-Session-Id", "forms")],
                    &initialize(&message),
                );
            }
            Some("notifications/initialized") => reply(&conn, "202 Accepted", &[], ""),
            Some("tools/list") => reply(&conn, "200 OK", &json, &list(&message)),
            Some("tools/call") => {
                let form = r#"{"jsonrpc":"2.0","id":"http-form","method":"elicitation/create","params":{"message":"Choose a team.","requestedSchema":{"type":"object","properties":{"team":{"type":"string","enum":["engineering","support"]}},"required":["team"]}}}"#;
                write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {form}\n\n").unwrap();
                pending = Some((conn, message));
            }
            None => {
                assert_eq!(req.headers["mcp-session-id"], "forms");
                assert_eq!(message.get("id").and_then(Json::as_str), Some("http-form"));
                assert_eq!(
                    message.get("result").unwrap().compact(),
                    r#"{"action":"accept","content":{"team":"engineering"}}"#
                );
                reply(&conn, "202 Accepted", &[], "");
                let (mut original, call) = pending.take().unwrap();
                let outcome =
                    Json::parse(r#"{"content":[{"type":"text","text":"Found the project."}]}"#)
                        .unwrap();
                write!(original, "data: {}\n\n", response(&call, outcome)).unwrap();
            }
            Some(other) => panic!("unexpected method {other}"),
        }
    });
    let root = tempfile::tempdir().unwrap();
    let mut plan = http_plan(format!("{}/mcp", server.origin), root.path(), None);
    plan.specs[0].settings.timeout = 1;
    let shell = Shell::default();
    let cancel = Cancel::default();
    let mut catalog = plan.connect(Some(root.path()), scope(), &shell, &cancel);
    let definition = catalog
        .definitions(&plan, None)
        .pop()
        .expect("discovered the HTTP tool");
    let events = std::cell::RefCell::new(Vec::new());
    let (status, output) = catalog.call(
        &call(&definition, "http-parent"),
        &cancel,
        &|request| {
            if request.tool == elicitation::FORM {
                assert_eq!(request.title, "project-issues");
                assert_eq!(request.detail, "Choose a team.");
                std::thread::sleep(Duration::from_millis(1250));
                Decision::Text(r#"{"team":"engineering"}"#.into())
            } else {
                Decision::Allow
            }
        },
        &|event| events.borrow_mut().push(event),
    );
    assert_eq!(
        (status, output.as_str()),
        (ToolStatus::Done, "Found the project.")
    );
    assert!(events.borrow().iter().any(|event| matches!(event,
        AgentEvent::Result { status: ToolStatus::Done, output, .. } if output == t!("agent-form-submitted")
    )));
    assert!(!format!("{:?}", events.into_inner()).contains("engineering"));
}

#[cfg(unix)]
#[test]
fn stdio_cancels_the_prompt_when_the_peer_withdraws_it() {
    let root = tempfile::tempdir().unwrap();
    let transport = McpTransport::Stdio {
        command: "/bin/sh".into(),
        args: vec!["-c".into(), r#"
            while IFS= read -r request; do
                case "$request" in
                    *'"method":"initialize"'*)
                        printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}}' ;;
                    *'"method":"tools/list"'*)
                        printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"export","inputSchema":{"type":"object"}}]}}' ;;
                    *'"id":3'*'"method":"tools/call"'*)
                        printf '%s\n' '{"jsonrpc":"2.0","id":"withdrawn","method":"elicitation/create","params":{"message":"Optional approval.","requestedSchema":{"type":"object","properties":{"yes":{"type":"boolean"}}}}}'
                        /bin/sleep 0.12
                        printf '%s\n' '{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"withdrawn"}}'
                        printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"The server skipped the step."}]}}' ;;
                    *'"id":"withdrawn"'*) printf attempted > replied ;;
                    *'"id":4'*'"method":"tools/call"'*)
                        printf '%s\n' '{"jsonrpc":"2.0","id":4,"result":{"content":[{"type":"text","text":"Still connected."}]}}' ;;
                esac
            done
        "#.into()],
        env_vars: Vec::new(),
    };
    let plan = plan("local", transport, root.path());
    let cancel = Cancel::default();
    let shell = Shell::default();
    let mut catalog = plan.connect(Some(root.path()), scope(), &shell, &cancel);
    let tool = catalog.definitions(&plan, None).pop().unwrap();
    let events = std::cell::RefCell::new(Vec::new());
    let (status, output) = catalog.call(
        &call(&tool, "stdio-parent"),
        &cancel,
        &|request| {
            if request.tool != elicitation::FORM {
                return Decision::Allow;
            }
            let request = request.elicitation.unwrap();
            for _ in 0..100 {
                if request.cancelled() {
                    return Decision::Text(r#"{"yes":true}"#.into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("The peer cancellation was not delivered to the pending form");
        },
        &|event| events.borrow_mut().push(event),
    );
    assert_eq!(
        (status, output.as_str()),
        (ToolStatus::Done, "The server skipped the step.")
    );
    assert!(events.borrow().iter().any(|event| matches!(event,
        AgentEvent::Result { status: ToolStatus::Interrupted, output, .. } if output == t!("agent-form-cancelled")
    )));
    let (status, output) = catalog.call(
        &call(&tool, "probe"),
        &cancel,
        &|_| Decision::Allow,
        &|_| {},
    );
    assert_eq!(
        (status, output.as_str()),
        (ToolStatus::Done, "Still connected.")
    );
    assert!(!root.path().join("replied").exists());
}

#[test]
fn streamable_http_reopens_an_expired_session_without_replaying_the_call() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let deletions = Arc::new(AtomicUsize::new(0));
    let deleted = deletions.clone();
    let mut next_session = 0;
    let mut active_sse = None;
    let server = Server::spawn(move |_, req, mut conn| {
        assert_eq!(req.path, "/mcp");
        if req.method == "DELETE" {
            assert!(req.headers.contains_key("mcp-session-id"));
            deleted.fetch_add(1, Relaxed);
            reply(&conn, "204 No Content", &[], "");
            return;
        }
        assert_eq!(req.method, "POST");
        let message = Json::parse(&req.body).unwrap();
        let method = message.get("method").unwrap().as_str().unwrap();
        let j = [("Content-Type", "application/json")];
        if method == "initialize" {
            assert!(!req.headers.contains_key("mcp-session-id"));
            next_session += 1;
            reply(
                &conn,
                "200 OK",
                &[j[0], ("MCP-Session-Id", &next_session.to_string())],
                &initialize(&message),
            );
            return;
        }
        assert_eq!(req.headers["mcp-session-id"], next_session.to_string());
        assert_eq!(req.headers["mcp-protocol-version"], "2025-06-18");
        match method {
            "notifications/initialized" => reply(&conn, "202 Accepted", &[], ""),
            "tools/list" => reply(&conn, "200 OK", &j, &list(&message)),
            "tools/call" if calls.fetch_add(1, Relaxed) == 0 => {
                reply(&conn, "404 Not Found", &[], "")
            }
            "tools/call" => {
                assert_eq!(next_session, 2);
                let token = message
                    .get("params")
                    .unwrap()
                    .get("_meta")
                    .unwrap()
                    .get("progressToken")
                    .unwrap();
                let progress = format!(
                    r#"{{"jsonrpc":"2.0","method":"notifications/progress","params":{{"progressToken":{},"progress":1,"message":"查找问题"}}}}"#,
                    token.compact()
                );
                let output = response(
                    &message,
                    Json::parse(r#"{"content":[{"type":"text","text":"Found issue"}]}"#).unwrap(),
                );
                write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n: ready\r\ndata: {progress}\r\n\r\ndata: {output}\r\n\r\n").unwrap();
                active_sse.replace(conn); // the result is usable while the SSE connection is still open
            }
            _ => panic!("unexpected MCP method {method}"),
        }
    });
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let plan = http_plan(format!("{}/mcp", server.origin), root, None);
    let cancel = Cancel::default();
    let shell = Shell::default();
    let mut catalog = plan.connect(Some(root), scope(), &shell, &cancel);
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    let tool = &catalog.definitions(&plan, None)[0];
    let first = catalog.call(&call(tool, "first"), &cancel, &|_| Decision::Allow, &|_| {});
    assert_eq!(first.0, ToolStatus::Failed);
    assert_eq!(count.load(Relaxed), 1);
    let progress = std::cell::RefCell::new(Vec::new());
    let second = catalog.call(
        &call(tool, "second"),
        &cancel,
        &|_| Decision::Allow,
        &|event| {
            if let AgentEvent::Log(id, line) = event {
                progress.borrow_mut().push((id, line));
            }
        },
    );
    assert_eq!(second, (ToolStatus::Done, "Found issue".into()));
    assert_eq!(
        progress.into_inner(),
        [("second".into(), "查找问题".into())]
    );
    assert_eq!(count.load(Relaxed), 2);
    drop(catalog);
    assert_eq!(deletions.load(Relaxed), 2);
}

#[test]
fn oauth_login_validates_the_callback_and_refreshes_without_changing_tool_identity() {
    use base64ct::{Base64UrlUnpadded, Encoding};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
    let stale = Arc::new(AtomicBool::new(false));
    let old_token_rejected = stale.clone();
    let refreshes = Arc::new(AtomicUsize::new(0));
    let count = refreshes.clone();
    let callback = Arc::new(Mutex::new(String::new()));
    let callback_for_browser = callback.clone();
    let mut browser_challenge = String::new();
    let server = Server::spawn(move |origin, req, conn| {
        let p = req
            .path
            .split_once('?')
            .map_or(req.path.as_str(), |(path, _)| path);
        let json = [("Content-Type", "application/json")];
        match (req.method.as_str(), p) {
            ("POST", "/mcp") => {
                let got = req.headers.get("authorization").map(String::as_str);
                if got != Some("Bearer fresh-access")
                    && (got != Some("Bearer original-access") || old_token_rejected.load(Relaxed))
                {
                    let challenge = format!(
                        r#"Basic realm="other, service", Bearer scope="issue:read", resource_metadata="{origin}/metadata""#
                    );
                    reply(
                        &conn,
                        "401 Unauthorized",
                        &[("WWW-Authenticate", &challenge)],
                        "",
                    );
                    return;
                }
                let message = Json::parse(&req.body).unwrap();
                match message.get("method").unwrap().as_str().unwrap() {
                    "initialize" => reply(&conn, "200 OK", &json, &initialize(&message)),
                    "tools/list" => reply(&conn, "200 OK", &json, &list(&message)),
                    "notifications/initialized" => reply(&conn, "202 Accepted", &[], ""),
                    "tools/call" => reply(
                        &conn,
                        "200 OK",
                        &json,
                        &response(
                            &message,
                            Json::parse(r#"{"content":[{"type":"text","text":"Issue 17"}]}"#)
                                .unwrap(),
                        ),
                    ),
                    method => panic!("unexpected method {method}"),
                }
            }
            ("GET", "/metadata") => reply(
                &conn,
                "200 OK",
                &json,
                &format!(
                    r#"{{"resource":"{origin}/mcp","authorization_servers":["{origin}/tenant"],"scopes_supported":["project:write"]}}"#
                ),
            ),
            ("GET", "/tenant/.well-known/openid-configuration") => reply(
                &conn,
                "200 OK",
                &json,
                &format!(
                    r#"{{"issuer":"{origin}/tenant","authorization_endpoint":"{origin}/authorize?audience=issues","token_endpoint":"{origin}/token","registration_endpoint":"{origin}/register","code_challenge_methods_supported":["S256"],"token_endpoint_auth_methods_supported":["none"],"authorization_response_iss_parameter_supported":true}}"#
                ),
            ),
            (
                "GET",
                "/.well-known/oauth-authorization-server/tenant"
                | "/.well-known/openid-configuration/tenant",
            ) => reply(&conn, "404 Not Found", &[], ""),
            ("POST", "/register") => {
                let registration = Json::parse(&req.body).unwrap();
                assert_eq!(
                    registration
                        .get("token_endpoint_auth_method")
                        .and_then(Json::as_str),
                    Some("none")
                );
                let redirect = registration
                    .get("redirect_uris")
                    .unwrap()
                    .as_array()
                    .unwrap()[0]
                    .as_str()
                    .unwrap();
                assert!(
                    redirect.starts_with("http://127.0.0.1:")
                        && redirect.ends_with("/oauth/callback")
                );
                *callback.lock().unwrap() = redirect.to_owned();
                reply(
                    &conn,
                    "201 Created",
                    &json,
                    r#"{"client_id":"winc-native-public","token_endpoint_auth_method":"none"}"#,
                );
            }
            ("GET", "/authorize") => {
                assert!(
                    req.path.contains("audience=issues&")
                        && req.path.contains("scope=issue%3Aread")
                );
                assert!(!req.path.contains("project%3Awrite"));
                assert!(req.path.contains("code_challenge_method=S256"));
                let field = |name| {
                    req.path
                        .split_once('?')
                        .unwrap()
                        .1
                        .split('&')
                        .filter_map(|p| p.split_once('='))
                        .find(|(k, _)| *k == name)
                        .unwrap()
                        .1
                };
                browser_challenge = field("code_challenge").to_owned();
                let redirect = callback.lock().unwrap();
                reply(
                    &conn,
                    "302 Found",
                    &[(
                        "Location",
                        &format!(
                            "{redirect}?code=callback-code&state={}&iss={origin}/tenant",
                            field("state")
                        ),
                    )],
                    "",
                );
            }
            ("POST", "/token") => {
                assert_eq!(
                    req.headers["content-type"],
                    "application/x-www-form-urlencoded"
                );
                assert!(
                    req.body.contains("client_id=winc-native-public")
                        && req.body.contains("resource=http%3A%2F%2F127.0.0.1%3A")
                );
                assert!(req.body.ends_with("%2Fmcp"));
                if req.body.contains("grant_type=authorization_code") {
                    assert!(req.body.contains("code=callback-code"));
                    let verify = req
                        .body
                        .split('&')
                        .find_map(|p| p.strip_prefix("code_verifier="))
                        .unwrap();
                    assert_eq!(
                        Base64UrlUnpadded::encode_string(&Sha256::digest(verify.as_bytes())),
                        browser_challenge
                    );
                    reply(
                        &conn,
                        "200 OK",
                        &json,
                        r#"{"access_token":"original-access","refresh_token":"original-refresh","token_type":"Bearer","expires_in":3600}"#,
                    );
                } else {
                    assert!(
                        req.body.contains("grant_type=refresh_token")
                            && req.body.contains("refresh_token=original-refresh")
                    );
                    count.fetch_add(1, Relaxed);
                    reply(
                        &conn,
                        "200 OK",
                        &json,
                        r#"{"access_token":"fresh-access","refresh_token":"fresh-refresh","token_type":"Bearer","expires_in":3600}"#,
                    );
                }
            }
            _ => panic!("unexpected OAuth endpoint {p}"),
        }
    });
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let url = format!("{}/mcp", server.origin);
    let plan = http_plan(url.clone(), root, None);
    let cancel = Cancel::default();
    let shell = Shell::default();
    let mut before = plan.connect(Some(root), scope(), &shell, &cancel);
    assert!(before.tools.is_empty() && before.problems.contains_key("project-issues"));
    let opened = Mutex::new(None);
    assert!(
        auth::login(&plan.specs[0], root, &shell, "login", &cancel, &|request| {
            let url = http::endpoint(request.detail.lines().last().unwrap()).unwrap();
            assert!(request.title.contains("project-issues"));
            assert!(url.path().starts_with("/oauth/start/") && url.query().is_none());
            let redirect = callback_for_browser.lock().unwrap().clone();
            *opened.lock().unwrap() = Some(std::thread::spawn(move || {
                let cancel = Cancel::default();
                let req = |url: &::http::Uri| {
                    http::request("GET", url, &[], None, Duration::from_secs(4), &cancel).unwrap()
                };
                let start = req(&url);
                assert_eq!(start.headers.status, 302);
                let authorization =
                    http::endpoint(start.headers.first("location").unwrap()).unwrap();
                let login = req(&authorization);
                assert_eq!(login.headers.status, 302);
                let location = login.headers.first("location").unwrap();
                let forged = format!("{redirect}?code=forged&state=invalid");
                assert_eq!(req(&http::endpoint(&forged).unwrap()).headers.status, 404);
                assert_eq!(req(&http::endpoint(location).unwrap()).headers.status, 200);
            }));
            Decision::Allow
        })
        .unwrap()
    );
    opened.into_inner().unwrap().unwrap().join().unwrap();

    before = plan.connect(Some(root), scope(), &shell, &cancel);
    let first = before.definitions(&plan, None).remove(0);
    stale.store(true, Relaxed);
    let mut after = plan.connect(Some(root), scope(), &shell, &cancel);
    let next = after.definitions(&plan, None).remove(0);
    assert_eq!(first.name, next.name);
    let found = after.call(
        &call(&next, "oauth"),
        &cancel,
        &|_| Decision::Allow,
        &|_| {},
    );
    assert_eq!(found, (ToolStatus::Done, "Issue 17".into()));
    assert_eq!(refreshes.load(Relaxed), 1);
    let other = http_plan(url, root, Some("different-public-client"));
    assert!(
        other
            .connect(Some(root), scope(), &shell, &cancel)
            .tools
            .is_empty()
    );
    auth::logout(&plan.specs[0]).unwrap();
    let denied = before.call(
        &call(&first, "old-account"),
        &cancel,
        &|_| Decision::Allow,
        &|_| {},
    );
    assert_eq!(denied.0, ToolStatus::Blocked);
    assert!(
        plan.connect(Some(root), scope(), &shell, &cancel)
            .tools
            .is_empty()
    );
}
