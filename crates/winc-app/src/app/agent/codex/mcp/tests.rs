use super::*;

#[test]
fn mcp_inventory_guides_unauthenticated_local_servers_to_sign_in() {
    let server =
        Json::parse(r#"{"name":"fixture","authStatus":"notLoggedIn","tools":{"check_style":{}}}"#)
            .unwrap();
    let row = inventory_row(&server, true);
    assert!(row.contains(t!("agent-mcp-auth-needed")));
    assert!(row.contains("`/mcp login fixture`"));
    assert!(!inventory_row(&server, false).contains("/mcp login"));
    let expired = Json::parse(
        r#"{"name":"fixture","authStatus":"oAuth","runtimeStatus":"authenticationRequired"}"#,
    )
    .unwrap();
    assert!(inventory_row(&expired, true).contains("`/mcp login fixture`"));
    assert!(
        matches!(action("/mcp login fixture"), Ok(Some(Action::McpLogin(name))) if name == "fixture")
    );
    assert!(action("/mcp login").is_err());
    assert!(action("/mcp login https://outside.example").is_err());
    assert_eq!(
        oauth_origin("http://127.0.0.1:2000/auth?state=hidden"),
        Some("http://127.0.0.1:2000")
    );
    assert!(oauth_origin("https://looks-legitimate.example@outside.example/").is_none());
    assert!(oauth_origin("file:///tmp/callback").is_none());
}

#[cfg(unix)]
#[test]
fn mcp_browser_login_matches_the_server_thread_and_attempt_without_saving_the_url() {
    use std::process::Command;
    let root = tempfile::tempdir().unwrap();
    for (choice, url, status, required) in [
        (
            Decision::Allow,
            "https://login.example/authorize?state=transient",
            ToolStatus::Done,
            false,
        ),
        (
            Decision::Allow,
            "https://login.example/authorize?state=transient",
            ToolStatus::Done,
            true,
        ),
        (
            Decision::Deny,
            "https://login.example/authorize?state=transient",
            ToolStatus::Denied,
            false,
        ),
        (
            Decision::Allow,
            "file:///local.app",
            ToolStatus::Failed,
            false,
        ),
    ] {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", r#"
        set -eu
        read -r initialize; echo '{"id":1,"result":{}}'
        read -r initialized; read -r thread; read -r models
        case "$thread" in *'"sandbox":"read-only"'*) ;; *) exit 2;; esac
        if [ "$WINC_REQUIRED" = 1 ]; then
            echo '{"id":2,"error":{"code":-32603,"message":"Required server needs authentication"}}'
            completed_thread=null
        else
            echo '{"id":2,"result":{"thread":{"id":"thread-one"}}}'
            completed_thread='"thread-one"'
        fi
        read -r login
        case "$login" in *'"method":"mcpServer/oauth/login"'*'"name":"fixture"'*) ;; *) exit 3;; esac
        case "$WINC_REQUIRED:$login" in 1:*threadId*) exit 4;; 0:*'"threadId":"thread-one"'*) ;; 0:*) exit 5;; esac
        printf '%s\n' "$WINC_LOGIN_REPLY"
        echo '{"method":"mcpServer/oauthLogin/completed","params":{"name":"fixture","threadId":"thread-one","loginId":"earlier","success":false}}'
        echo '{"method":"mcpServer/oauthLogin/completed","params":{"name":"different","threadId":"thread-one","loginId":"current","success":false}}'
        echo '{"method":"mcpServer/oauthLogin/completed","params":{"name":"fixture","threadId":"wrong-thread","loginId":"current","success":false}}'
        printf '{"method":"mcpServer/oauthLogin/completed","params":{"name":"fixture","threadId":%s,"loginId":"current","success":true}}\n' "$completed_thread"
        "#]).env("WINC_REQUIRED", if required { "1" } else { "0" }).env("WINC_LOGIN_REPLY", Json::object([
            ("id", Json::Number(LOGIN_REQUEST.into())),
            ("result", Json::object([("authorizationUrl", s(url)), ("loginId", s("current"))])),
        ]).compact());
        let turn = Turn {
            session: Session::default(),
            root: root.path().to_owned(),
            prompt: "/mcp login fixture".into(),
            images: Vec::new(),
            scope: permissions::Scope::default(),
            action: action("/mcp login fixture").unwrap(),
            tracking: None,
            goal_commands: None,
            native_review: None,
        };
        let prompted = std::cell::Cell::new(false);
        let events = std::cell::RefCell::new(Vec::new());
        turn.drive(
            &mut cmd,
            &Cancel::default(),
            mpsc::channel().1,
            &|event| events.borrow_mut().push(event),
            &|approval| {
                assert_eq!(approval.tool, "mcp_login");
                assert_eq!(approval.detail, format!("https://login.example\n{url}"));
                assert!(!prompted.replace(true));
                choice.clone()
            },
            None,
        )
        .unwrap();
        assert_eq!(prompted.get(), status != ToolStatus::Failed);
        let events = events.into_inner();
        assert!(events.iter().any(|event| matches!(event, AgentEvent::Result { status: actual, .. } if *actual == status)), "{events:?}");
        let recorded = format!("{events:?}");
        assert!(!recorded.contains("state=transient"));
        assert!(!recorded.contains("file:///local.app"));
    }
}
