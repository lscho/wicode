use super::*;

#[test]
fn codex_locations_require_unambiguous_saved_evidence() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    let file = project.join("示例 — file 10%.rs");
    let outside = project.join("../outside.rs");
    let code = |version: &str| evidence::Excerpt {
        path: "示例 — file 10%.rs".into(),
        version: version.into(),
        added: true,
        start: 4,
        first: 5,
        last: 6,
        text: "fn total() {\n    value * 0;\n    finish();\n}".into(),
    };
    let response = format!(
        "Summary.\n\nFull review comments:\n\n- [P1] Keep the value — avoid resetting it — {}:4-5\n  Use `value`.\n  \n  Example:\n  ```rust\n  value\n  ```\n\n- Outside project — {}:1-1\n  Keep this explanation.",
        file.display(),
        outside.display()
    );
    let context = Context {
        evidence: Some(Evidence {
            excerpts: vec![code("working")],
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = context.report("a".into(), &Target::Uncommitted, &project, &response);
    assert_eq!(report.findings.len(), 2);
    assert_eq!(report.findings[0].priority, "P1");
    assert_eq!(report.findings[0].line, 4);
    assert_eq!(report.findings[0].end_line, Some(5));
    assert_eq!(report.findings[0].excerpt, Some(1));
    assert_eq!(report.findings[1].excerpt, None);
    assert_eq!(report.findings[1].priority, "");
    assert!(report.text(true).contains("```rust\nvalue\n```"));
    assert!(report.text(true).contains("winc-review:a/1/4"));
    assert_eq!(report, Report::decode(&report.encode()).unwrap());

    let context = Context {
        baseline: Some(Arc::new(report)),
        evidence: Some(Evidence {
            excerpts: vec![code("working"), code("index")],
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = context.report("b".into(), &Target::Uncommitted, &project, &response);
    assert!(
        report
            .findings
            .iter()
            .all(|finding| finding.excerpt.is_none())
    );
    assert!(!report.text(true).contains("winc-review:b/"));
    let report = context.report(
        "c".into(),
        &Target::Uncommitted,
        &project,
        "The current patch looks good.",
    );
    assert!(report.findings.is_empty());
    assert!(
        report
            .comparison
            .iter()
            .all(|c| c.state == Outcome::Unverified)
    );
    assert!(report.text(true).contains("The current patch looks good."));
}

#[cfg(unix)]
#[test]
fn native_review_history_reopens_and_rechecks_a_single_finding() {
    use crate::app::agent::review::tests::git;
    use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
    use crate::layout::agent::HistoryAction;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let repo = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let root = repo.path().canonicalize().unwrap();
    let source = root.join("金额 @试算.rs");
    fs::write(&source, "fn total(value: i32) -> i32 {\n    value\n}\n").unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "initial"]);
    fs::write(&source, "fn total(value: i32) -> i32 {\n    value * 0\n}\n").unwrap();
    let runtime = data.path().join("codex");
    let events = data.path().join("events.jsonl");
    let log = data.path().join("requests.jsonl");
    fs::write(
        &runtime,
        r#"#!/bin/sh
cd "${0%/*}" || exit 1
while IFS= read -r request; do
    printf '%s\n' "$request" >> requests.jsonl
    case "$request" in
        *'"method":"initialize"'*) printf '%s\n' '{"id":1,"result":{}}' ;;
        *'"method":"thread/start"'*|*'"method":"thread/resume"'*)
            case "$request" in *'"sandbox":"read-only"'*) ;; *) exit 2;; esac
            printf '%s\n' '{"id":2,"result":{"thread":{"id":"native-thread"}}}' ;;
        *'"method":"review/start"'*)
            while IFS= read -r event; do printf '%s\n' "$event"; done < events.jsonl ;;
    esac
done
"#,
    )
    .unwrap();
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).unwrap();
    let reply = |id: &str, review: &str| {
        let result = format!(
            r#"{{"id":3,"result":{{"reviewThreadId":"native-thread","turn":{{"id":"{id}"}}}}}}"#
        );
        let item = format!(
            r#"{{"method":"item/completed","params":{{"threadId":"native-thread","turnId":"{id}","item":{{"type":"exitedReviewMode","id":"exit-{id}","review":{}}}}}}}"#,
            string(review).compact()
        );
        let complete = format!(
            r#"{{"method":"turn/completed","params":{{"threadId":"native-thread","turn":{{"id":"{id}","status":"completed"}}}}}}"#
        );
        fs::write(&events, format!("{result}\n{item}\n{complete}\n")).unwrap();
    };
    let finding = format!(
        "审查发现一处计算问题。\n\nReview comment:\n\n- [P1] 保留传入金额 — {}:2-2\n  正值乘以 `0` 后会被清零。",
        source.display()
    );
    reply("review1", &finding);
    let open = || {
        let mut app = blank_app(true);
        let paths = std::iter::once(data.path().to_path_buf())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()).collect::<Vec<_>>());
        app.format.formatter = winc_editor::format::Formatter::with_vars(vec![(
            "PATH".into(),
            std::env::join_paths(paths).unwrap(),
        )]);
        app.store.state_path = Some(data.path().join("state.json"));
        app.open_folder_now(&root);
        app.show_agent_tab();
        app.terminal.width = 330.0;
        app
    };
    let tap = |app: &mut App, predicate: &dyn Fn(&HistoryAction) -> bool| {
        paint(app);
        let rect = app
            .hits
            .agent
            .history
            .iter()
            .find_map(|(rect, action)| {
                (rect.w > 0. && rect.h > 0. && predicate(action)).then_some(*rect)
            })
            .expect("visible review action");
        click(app, (rect.x + 2.0, rect.y + rect.h / 2.0));
    };
    let control = |id: &'static str, action: &'static str| move |hit: &HistoryAction| matches!(hit, HistoryAction::ReviewControl(url) if url.as_ref() == format!("winc-review-action:review_{id}/{action}"));
    let location = |id: &'static str| move |hit: &HistoryAction| matches!(hit, HistoryAction::Link(url) if url.starts_with(&format!("winc-review:review_{id}/")));

    let mut app = open();
    app.new_codex_chat();
    app.agent.chat.input.set_text("/review");
    app.submit_agent();
    let report = app.review_row("review_review1").unwrap().1;
    assert!(report.is_native());
    assert_eq!(report.findings[0].version, "working");
    assert_eq!(report.findings[0].source_line, "value * 0");
    tap(&mut app, &control("review1", "toggle/1"));
    tap(&mut app, &control("review1", "note/1"));
    app.bars
        .goto_input
        .as_mut()
        .unwrap()
        .set_text("核对正值和零值");
    app.submit_prompt();
    let session = app.agent.chat.session_id().to_owned();
    drop(app);

    fs::write(
        &source,
        "fn total(value: i32) -> i32 {\n    value * 0 + 0\n}\n",
    )
    .unwrap();
    let mut app = open();
    app.open_agent_chat(&session).unwrap();
    let report = app.review_row("review_review1").unwrap().1;
    assert!(report.findings[0].addressed);
    assert_eq!(report.findings[0].note, "核对正值和零值");
    tap(&mut app, &location("review1"));
    let saved = app.editor.active().unwrap();
    assert!(saved.readonly_reason().is_some());
    assert!(
        saved
            .text()
            .rope()
            .unwrap()
            .to_string()
            .contains("value * 0\n")
    );
    shoot_if_asked(&mut app, "agent-native-review-finding");

    reply("review2", &finding);
    app.agent.chat.input.set_text("保留输入框里的草稿");
    tap(&mut app, &control("review1", "rerun"));
    let report = app.review_row("review_review2").unwrap().1;
    assert_eq!(report.comparison[0].state, Outcome::Remains);
    assert_eq!(report.findings[0].source_line, "value * 0 + 0");
    tap(&mut app, &location("review2"));
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.path.as_deref(), Some(source.as_path()));
    assert_eq!(
        doc.selection.head,
        "fn total(value: i32) -> i32 {\n".chars().count()
    );
    shoot_if_asked(&mut app, "agent-native-review-repeat");

    reply("review3", "已复核，计算仍会把金额清零。");
    tap(&mut app, &control("review2", "recheck/1"));
    assert_eq!(app.agent.chat.input.text(), "保留输入框里的草稿");
    let focused_report = app.review_row("review_review3").unwrap().1;
    assert_eq!(focused_report.evidence_target, Some(Target::Uncommitted));
    assert_eq!(
        *focused_report,
        Report::decode(&focused_report.encode()).unwrap()
    );
    let requests = fs::read_to_string(log).unwrap();
    let targets: Vec<_> = requests
        .lines()
        .filter_map(Json::parse)
        .filter_map(|msg| {
            (msg.get("method")?.as_str()? == "review/start")
                .then(|| msg.get("params")?.get("target").cloned())
                .flatten()
        })
        .collect();
    assert_eq!(targets[0], targets[1]);
    let focused = targets[2]
        .get("instructions")
        .and_then(Json::as_str)
        .unwrap();
    assert!(focused.contains("金额 @试算.rs:2") && focused.contains("value * 0 + 0"));
    assert!(!focused.contains("核对正值和零值"));
    assert_eq!(targets.len(), 3);
}
