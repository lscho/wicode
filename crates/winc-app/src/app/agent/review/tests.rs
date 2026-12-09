use super::*;
use crate::app::snapshot::{blank_app, click, paint};
use crate::layout::agent::HistoryAction;
use std::fs;
use std::process::Command;

pub(super) fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Winc",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn targets_use_the_correct_git_versions_and_keep_the_project_boundary() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().canonicalize().unwrap();
    let project = repo.join("sub");
    let name = "文件 10%.rs";
    let file = project.join(name);
    fs::create_dir(&project).unwrap();
    git(&repo, &["init", "-q"]);
    fs::write(&file, "line one\nroot revision\n").unwrap();
    fs::write(repo.join("outside"), "private elsewhere").unwrap();
    fs::write(repo.join(".gitignore"), "ignored\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "root"]);
    git(&repo, &["branch", "review-base"]);
    let root_commit = git(&repo, &["rev-parse", "HEAD"]);
    fs::write(&file, "line one\ncommitted change\n").unwrap();
    git(&repo, &["commit", "-qam", "change"]);
    fs::write(&file, "line one\nstaged change\n").unwrap();
    git(&repo, &["add", "."]);
    fs::write(&file, "line one\nworking change\n").unwrap();
    fs::write(
        project.join("new.rs"),
        format!("{}end_of_new_file\n", "untracked code\n".repeat(170)),
    )
    .unwrap();
    fs::write(project.join("ignored"), "ignored content").unwrap();
    fs::write(project.join("picture"), [0, 255, 1, 0]).unwrap();
    fs::write(repo.join("outside"), "other private content").unwrap();
    let staged = git(&repo, &["diff", "--cached"]);
    let shell = Shell::default();
    let tool = Git::find(&shell).unwrap();
    let read = |target| evidence::capture(&project, &target, &tool, &Cancel::default()).unwrap();
    let current = read(Target::Uncommitted);
    assert!(current.partial);
    assert_eq!(current.omitted_paths, ["picture"]);
    assert!(
        current
            .excerpts
            .iter()
            .any(|e| e.path == "new.rs" && e.last == 171 && e.text.contains("end_of_new_file"))
    );
    let preview = current.preview();
    for expected in ["working change", "staged change", "untracked code", name] {
        assert!(preview.contains(expected), "{preview}");
    }
    for other in ["private", "ignored content", "root revision"] {
        assert!(!preview.contains(other), "{preview}");
    }
    let base = read(Target::Branch("review-base".into()));
    let commit = read(Target::Commit("HEAD".into()));
    assert_eq!(base.preview(), commit.preview());
    assert!(!base.partial);
    assert!(
        base.preview().contains("committed change") && !base.preview().contains("working change")
    );
    let initial = read(Target::Commit(root_commit.trim().into()));
    assert!(initial.preview().contains("root revision"));
    assert!(!initial.preview().contains("private"));
    assert_eq!(git(&repo, &["diff", "--cached"]), staged);
    assert_eq!(
        fs::read_to_string(file).unwrap(),
        "line one\nworking change\n"
    );
}

#[test]
fn reviews_reject_invalid_findings_and_preserve_partial_coverage() {
    let evidence = Evidence::decode(r#"{"partial":true,"excerpts":[{"path":"a.rs","version":"working","start":4,"first":5,"last":5,"side":"+","text":"before\nchanged\nafter"}]}"#).unwrap();
    let valid = r#"{"findings":[{"title":"Incorrect count","priority":"P1","body":"Fails on empty input.","excerpt":1,"line":5}]}"#;
    let parse = |answer: &str| {
        Report::parse(
            answer,
            "turn".into(),
            Target::Uncommitted,
            "local".into(),
            &evidence,
            None,
        )
    };
    for bad in [
        valid.replace("\"line\":5", "\"line\":4"),
        valid.replace("\"excerpt\":1", "\"excerpt\":0"),
        valid.replace("P1", "P5"),
        "{}".into(),
        "looks good".into(),
    ] {
        assert!(parse(&bad).is_err(), "{bad}");
    }
    let report = parse(valid).unwrap();
    assert_eq!(
        report.encode().get("findings").unwrap().as_array().unwrap()[0]
            .get("path")
            .unwrap()
            .as_str(),
        Some("a.rs")
    );
    let summary = report.text(true);
    assert!(
        summary.contains("winc-review:turn/1/5") && summary.contains(t!("agent-review-partial"))
    );
    let report = parse(r#"{"findings":[]}"#).unwrap();
    assert!(report.findings.is_empty() && report.text(true).contains(t!("agent-review-partial")));
}

#[test]
fn repeat_reviews_distinguish_new_existing_confirmed_and_unverified_findings() {
    let before = Evidence::decode(r#"{"partial":false,"excerpts":[{"path":"a.rs","version":"working","start":1,"first":1,"last":3,"side":"+","text":"bad_one\nbad_two\nbad_three"}]}"#).unwrap();
    let after = Evidence::decode(r#"{"partial":true,"excerpts":[{"path":"a.rs","version":"working","start":5,"first":5,"last":7,"side":"+","text":"safe_one\nbad_two\nbad_four"},{"path":"a.rs","version":"index","start":1,"first":1,"last":1,"side":"+","text":"safe_three"}]}"#).unwrap();
    let baseline = Report::parse(
        r#"{"findings":[
            {"priority":"P1","title":"One","body":"Bad one.","excerpt":1,"line":1},
            {"priority":"P2","title":"Two","body":"Bad two.","excerpt":1,"line":2},
            {"priority":"P2","title":"Three","body":"Bad three.","excerpt":1,"line":3}
        ]}"#,
        "base".into(),
        Target::Uncommitted,
        "local".into(),
        &before,
        None,
    )
    .unwrap();
    let result = Report::parse(
        r#"{"findings":[
            {"priority":"P2","title":"Two moved","body":"Bad two.","excerpt":1,"line":6,"previous":2},
            {"priority":"P3","title":"Four","body":"Bad four.","excerpt":1,"line":7}
        ],"resolved":[
            {"previous":1,"excerpt":1,"line":5,"reason":"Uses safe_one."},
            {"previous":2,"excerpt":1,"line":6,"reason":"Unchanged line."},
            {"previous":3,"excerpt":2,"line":1,"reason":"Different layer."}
        ]}"#,
        "repeat".into(), Target::Uncommitted, "local".into(), &after, Some(&baseline),
    ).unwrap();
    let encoded = result.encode();
    let comparison = encoded.get("comparison").unwrap().as_array().unwrap();
    let status: Vec<_> = comparison
        .iter()
        .map(|c| c.get("status").unwrap().as_str().unwrap())
        .collect();
    assert_eq!(status, ["confirmed", "remains", "unverified"]);
    let findings = encoded.get("findings").unwrap().as_array().unwrap();
    assert_eq!(findings[0].get("previous").unwrap().as_number(), Some(2.0));
    assert_eq!(findings[1].get("previous"), Some(&Json::Null));
    assert!(result.text(true).contains("winc-review:repeat/1/5"));
    assert_eq!(Report::decode(&encoded).unwrap(), result);
}

#[test]
fn panel_review_retries_the_saved_diff_and_opens_current_or_historical_lines() {
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::mpsc;
    let temp = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    git(&root, &["init", "-q"]);
    let path = root.join("配置 10%.rs");
    let original = "fn run() {\n    broken();\n}\n";
    fs::write(&path, original).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let (config, errors) = winc_config::Config::parse(&format!(
        r#"{{"ai":{{"model":"review-fixture","baseUrl":"http://{}/v1","timeout":10}}}}"#,
        listener.local_addr().unwrap()
    ));
    assert!(errors.is_empty());
    let (stop, until) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let mut sent = Vec::new();
        super::super::test_server::serve_requests(listener, until, |conn, body| {
            let request = Json::parse(&body).unwrap();
            assert!(
                request
                    .get("tools")
                    .is_none_or(|tools| tools.as_array().is_some_and(<[_]>::is_empty))
            );
            let content = request
                .get("messages")
                .unwrap()
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .get("content")
                .unwrap()
                .as_str()
                .unwrap();
            let finding = if sent.len() == 2 {
                let request = Json::parse(content).unwrap();
                assert!(
                    request
                        .get("evidence")
                        .unwrap()
                        .compact()
                        .contains("fixed()")
                );
                assert!(
                    request
                        .get("previousFindings")
                        .unwrap()
                        .compact()
                        .contains("broken()")
                );
                r#"{"findings":[],"resolved":[{"previous":1,"excerpt":1,"line":2,"reason":"已改为固定的有效调用。"}]}"#.to_owned()
            } else {
                assert!(content.contains("broken()") && !content.contains("fixed()"));
                let line = if sent.is_empty() { 99 } else { 2 };
                format!(
                    r#"{{"findings":[{{"priority":"P1","title":"调用了未定义的函数","body":"项目没有定义 `broken`，这个调用会导致编译失败。","excerpt":1,"line":{line}}}]}}"#
                )
            };
            let data = format!(
                "data: {{\"choices\":[{{\"delta\":{{\"content\":{}}}}}]}}\n\ndata: [DONE]\n\n",
                string(&finding).compact()
            );
            write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}", data.len()).unwrap();
            sent.push(content.to_owned());
        });
        sent
    });
    let open = || {
        let mut app = blank_app(true);
        app.config = config.clone();
        app.store.state_path = Some(state.path().join("state.json"));
        app.open_folder_now(&root);
        app.show_agent_tab();
        app.terminal.width = 330.0;
        app
    };
    let mut app = open();
    app.agent.chat.input.set_text("未发送的输入");
    let at = app
        .agent_actions()
        .iter()
        .position(|(cmd, _)| *cmd == "/review")
        .unwrap();
    app.choose_agent_action(at);
    assert_eq!(app.agent.chat.input.text(), "未发送的输入");
    assert!(app.agent.chat.retry_row().is_some());
    let session = app.agent.chat.session_id().to_owned();
    drop(app);
    fs::write(&path, "fn run() { fixed(); }\n").unwrap();
    let mut app = open();
    app.open_agent_chat(&session).unwrap();
    app.agent_local_command("/retry");
    assert!(app.agent.chat.retry_row().is_none());
    let rows = &app.agent.chat.messages;
    assert_eq!(
        rows.iter()
            .filter(|r| matches!(&r.role, Role::Tool(t) if t.call.name == "review_changes"))
            .count(),
        1
    );
    assert!(rows.last().unwrap().text.contains("调用了未定义的函数"));
    let tap = |app: &mut App, predicate: &dyn Fn(&HistoryAction) -> bool| {
        paint(app);
        let rect = app
            .hits
            .agent
            .history
            .iter()
            .find(|(r, action)| r.w > 0. && r.h > 0. && predicate(action))
            .expect("clickable finding in the transcript")
            .0;
        click(app, (rect.x + 2., rect.y + rect.h / 2.));
    };
    let location = |action: &HistoryAction| matches!(action, HistoryAction::Link(s) if s.starts_with("winc-review:"));
    tap(&mut app, &location);
    let doc = app.editor.active().unwrap();
    assert!(doc.readonly_reason().is_some());
    assert!(doc.text().rope().unwrap().to_string().contains("broken()"));
    assert_eq!(doc.selection.head, "fn run() {\n".chars().count());
    crate::app::snapshot::shoot_if_asked(&mut app, "agent-review-saved-source");
    fs::write(&path, original).unwrap();
    tap(&mut app, &location);
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.path.as_deref(), Some(path.as_path()));
    assert_eq!(doc.selection.head, "fn run() {\n".chars().count());
    let control = |suffix: &'static str| move |action: &HistoryAction| matches!(action, HistoryAction::ReviewControl(url) if url.ends_with(suffix));
    tap(&mut app, &control("/toggle/1"));
    tap(&mut app, &control("/note/1"));
    app.bars
        .goto_input
        .as_mut()
        .unwrap()
        .set_text("补上调用前的参数校验");
    app.submit_prompt();
    drop(app);
    let mut app = open();
    app.open_agent_chat(&session).unwrap();
    let Role::Review(saved) = &app.agent.chat.messages.last().unwrap().role else {
        panic!("review metadata")
    };
    assert!(saved.text(true).contains(t!("agent-review-addressed")));
    assert!(saved.text(true).contains("补上调用前的参数校验"));

    fs::write(&path, "fn run() {\n    fixed();\n}\nfn fixed() {}\n").unwrap();
    app.agent.chat.input.set_text("正文草稿");
    tap(&mut app, &control("/rerun"));
    let latest = app.agent.chat.messages.last().unwrap();
    assert!(matches!(latest.role, Role::Review(_)));
    assert!(latest.text.contains(t!("agent-review-confirmed")));
    assert_eq!(app.agent.chat.input.text(), "正文草稿");
    crate::app::snapshot::shoot_if_asked(&mut app, "agent-review-followup-dark");
    let fork = app.agent.chat.fork();
    assert!(fork.messages.iter().any(
        |m| matches!(&m.role, Role::Review(r) if r.text(true).contains("补上调用前的参数校验"))
    ));
    stop.send(()).unwrap();
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0], requests[1]);
    assert_ne!(requests[1], requests[2]);
}
