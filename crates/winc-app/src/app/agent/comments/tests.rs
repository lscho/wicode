use super::*;
use crate::app::input::context_menu::{MenuCommand, MenuEntry};
use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
use crate::layout::agent::HistoryAction;
use std::io::Write;
use std::net::TcpListener;
use std::sync::mpsc;
use winc_core::Lines;
use winc_editor::diff_view::RIGHT;
use winit::event::MouseButton;

const FILE: &str = "配置 10%.rs";
const BEFORE: &str = "fn timeout() -> u64 {\n    10\n}\n";
const AFTER: &str = "fn timeout() -> u64 {\n    30\n}\n";

fn open(root: &Path, state: &Path, config: &winc_config::Config) -> App {
    let mut app = blank_app(true);
    app.config = config.clone();
    app.store.state_path = Some(state.join("state.json"));
    app.open_folder_now(root);
    app.show_agent_tab();
    app.terminal.width = 330.0;
    app
}

fn diff(app: &mut App, unified: bool) {
    app.config.diff_inline = Some(unified);
    app.show_agent_change(&Change {
        path: FILE.into(),
        before: Some(BEFORE.into()),
        after: AFTER.into(),
        disk: None,
        turn: None,
    });
    paint(app);
}

fn comment_at(app: &mut App, side: usize, line: usize, note: &str) {
    let doc = app.editor.active().unwrap();
    let view = doc.diff.as_deref().unwrap();
    let parts = app.diff_parts(view);
    let row = view.row_of(side, line);
    let scroll = doc.scroll_line.max(0.0);
    let lh = app.fonts.line_height;
    let relative = if view.is_unified() {
        (0..view.row_count())
            .find(|i| view.unified_row(*i) == Some((side, row)))
            .unwrap() as f64
            - scroll
    } else {
        row as f64 - view.side_scroll(side, scroll, f64::from(parts.body.h / lh))
    };
    let x = parts.panes[side].gutter.x + parts.panes[side].gutter.w / 2.0;
    let y = parts.body.y + (relative as f32 + 0.5) * lh;
    app.on_mouse_move(x, y);
    app.on_mouse_down(MouseButton::Right);
    app.on_mouse_up(MouseButton::Right);
    let menu = app.overlays.context_menu.as_ref().unwrap();
    assert!(
        menu.entries
            .iter()
            .any(|item| matches!(item, MenuEntry::Item(MenuCommand::DiffComment, true)))
    );
    let anchor = menu.diff_line.as_ref().unwrap();
    assert_eq!(
        (&*anchor.path, anchor.before, anchor.line),
        (FILE, side == LEFT, line + 1)
    );
    app.run_menu_command(MenuCommand::DiffComment);
    app.bars.goto_input.as_mut().unwrap().set_text(note);
    app.submit_prompt();
}

#[test]
fn turn_patch_comments_use_the_saved_file_and_line_across_hunks() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = workspace.path().canonicalize().unwrap();
    std::fs::write(root.join(FILE), "unrelated working copy\n").unwrap();
    let before =
        "const FIRST: u64 = 10;\r\n// a\r\n// b\r\n// c\r\n// d\r\nconst LAST: u64 = 60;\r\n";
    let after = before.replace("= 10", "= 30").replace("= 60", "= 90");
    let mut app = open(&root, state.path(), &Default::default());
    let chat = &mut app.agent.chat;
    chat.record_prompt(false);
    chat.messages.push(Message {
        role: Role::User,
        text: "更新超时设置。".into(),
    });
    chat.changes = vec![
        Change {
            path: FILE.into(),
            before: Some(before.into()),
            after: after.clone(),
            disk: None,
            turn: Some(1),
        },
        Change {
            path: "另一个文件.md".into(),
            before: None,
            after: "Added documentation.\n".into(),
            disk: None,
            turn: Some(1),
        },
    ];
    paint(&mut app);
    let hit = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(rect, action)| matches!(action, HistoryAction::TurnChanges(1)).then_some(*rect))
        .unwrap();
    click(&mut app, (hit.x + hit.w / 2.0, hit.y + hit.h / 2.0));
    paint(&mut app);
    let markup = app
        .editor
        .active()
        .unwrap()
        .text()
        .rope()
        .unwrap()
        .to_string();
    assert!(markup.contains("@@ -1,1 +1,1 @@") && markup.contains("@@ -6,1 +6,1 @@"));
    for (text, expected, before, note) in [
        ("-const FIRST: u64 = 10;", 1, true, "核对修改前的默认值。"),
        ("+const LAST: u64 = 90;", 6, false, "验证末尾的超时。"),
    ] {
        let line = markup.lines().position(|s| s == text).unwrap();
        let doc = app.editor.active().unwrap();
        let document = doc.id;
        let row = doc.row_at(doc.text().line_col_to_pos(line, 0));
        let x = app.layout.text.x + 24.0;
        let y =
            app.layout.text.y + (row as f32 - doc.scroll_line as f32 + 0.5) * app.fonts.line_height;
        app.on_mouse_move(x, y);
        app.on_mouse_down(MouseButton::Right);
        app.on_mouse_up(MouseButton::Right);
        let menu = app.overlays.context_menu.as_ref().unwrap();
        let anchor = menu.diff_line.as_ref().unwrap();
        assert_eq!(
            (&*anchor.path, anchor.line, anchor.before),
            (FILE, expected, before)
        );
        assert!(anchor.excerpt.contains(&text[1..]));
        app.run_menu_command(MenuCommand::DiffComment);
        app.bars.goto_input.as_mut().unwrap().set_text(note);
        app.submit_prompt();
        assert!(app.turn_review_has_comment(document, line));
    }
    let doc = app.editor.active().unwrap();
    let header = markup.lines().position(|s| s.starts_with("@@")).unwrap();
    let row = doc.row_at(doc.text().line_col_to_pos(header, 0));
    let header_y =
        app.layout.text.y + (row as f32 - doc.scroll_line as f32 + 0.5) * app.fonts.line_height;
    assert!(app.turn_review_comment_at(doc.id, header_y).is_none());
    shoot_if_asked(&mut app, "agent-turn-diff-comments");
    let session = app.agent.chat.session_id().to_owned();
    drop(app);

    let mut app = open(&root, state.path(), &Default::default());
    app.open_agent_chat(&session).unwrap();
    assert_eq!(app.agent.chat.diff_comment_count(), 2);
    let change = app.agent.chat.changes[0].clone();
    app.show_agent_change(&change);
    let marks = app.diff_comment_lines(app.editor.active().unwrap().diff.as_deref().unwrap());
    assert_eq!(
        marks,
        [[0].into_iter().collect(), [5].into_iter().collect()]
    );
    let feedback = app.agent.chat.diff_feedback();
    assert!(feedback.contains("配置 10%.rs:1") && feedback.contains("配置 10%.rs:6"));
    assert!(
        feedback.contains("const FIRST: u64 = 10;") && feedback.contains("const LAST: u64 = 90;")
    );
    assert!(!feedback.contains("unrelated working copy"));
}

#[test]
fn diff_comments_survive_reopen_and_only_send_the_reviewed_lines_on_followup() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = workspace.path().canonicalize().unwrap();
    std::fs::write(root.join(FILE), AFTER).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = winc_config::Config {
        ai_base_url: Some(format!("http://{}/v1", listener.local_addr().unwrap())),
        ai_model: Some("diff-comment-fixture".into()),
        ai_timeout: Some(10),
        ..Default::default()
    };
    let (stop, until) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let mut inputs = Vec::new();
        super::super::test_server::serve_requests(listener, until, |conn, body| {
            inputs.push(Json::parse(&body).unwrap());
            let data = "data: {\"choices\":[{\"delta\":{\"content\":\"已核对审阅时的两处超时设置。\"}}]}\n\ndata: [DONE]\n\n";
            write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}", data.len()).unwrap();
        });
        inputs
    });
    let mut app = open(&root, state.path(), &config);
    app.agent.chat.input.set_text("核对当前超时。");
    diff(&mut app, false);
    comment_at(&mut app, LEFT, 1, "保留旧值作为迁移依据。");
    diff(&mut app, true);
    comment_at(&mut app, RIGHT, 1, "给 30 秒补一项回归。");
    assert_eq!(app.agent.chat.input.text(), "核对当前超时。");
    assert_eq!(app.agent.chat.diff_comment_count(), 2);
    let marks = app.diff_comment_lines(app.editor.active().unwrap().diff.as_deref().unwrap());
    assert_eq!(
        marks,
        [[1].into_iter().collect(), [1].into_iter().collect()]
    );
    shoot_if_asked(&mut app, "agent-diff-comments-draft");
    let session = app.agent.chat.session_id().to_owned();
    drop(app);

    std::fs::write(root.join(FILE), "fn timeout() -> u64 { 90 }\n").unwrap();
    let mut app = open(&root, state.path(), &config);
    app.open_agent_chat(&session).unwrap();
    assert_eq!(app.agent.chat.diff_comment_count(), 2);
    assert!(app.agent_local_command("/comments 2"));
    let field = app.bars.goto_input.as_mut().unwrap();
    assert_eq!(field.text(), "给 30 秒补一项回归。");
    field.set_text("把新版的 30 秒写入回归用例。");
    app.submit_prompt();
    app.agent.chat.input.set_text("核对当前超时。");
    app.submit_agent();
    drop(stop);
    let sent = server.join().unwrap();
    let [request] = sent.as_slice() else {
        panic!("expected one model turn")
    };
    let input = request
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
    assert!(input.contains("核对当前超时。") && input.contains("把新版的 30 秒写入回归用例。"));
    assert!(
        input.contains(&format!("{FILE}:2"))
            && input.contains("    10\n")
            && input.contains("    30\n")
    );
    assert!(!input.contains("    90\n") && !input.contains("给 30 秒补一项回归。"));
    assert_eq!(app.agent.chat.diff_comment_count(), 0);
    assert_eq!(app.agent_title(), "核对当前超时。");

    paint(&mut app);
    let details = |app: &App| {
        app.hits
            .agent
            .history
            .iter()
            .find_map(|(rect, action)| match action {
                HistoryAction::ToggleDetails(0, _, false) => Some(*rect),
                _ => None,
            })
    };
    let rect = details(&app).expect("sent feedback is folded in the prompt");
    click(&mut app, (rect.x + 8.0, rect.y + rect.h / 2.0));
    paint(&mut app);
    let row = &app.agent.chat.layout.rows[&0];
    assert_eq!(
        row.sections
            .iter()
            .flat_map(|section| &section.codes)
            .count(),
        2
    );
    shoot_if_asked(&mut app, "agent-diff-comments-history");
    let rendered = app.agent.chat.messages[0].text.clone();
    drop(app);
    let mut app = open(&root, state.path(), &config);
    app.open_agent_chat(&session).unwrap();
    assert_eq!(app.agent.chat.diff_comment_count(), 0);
    assert!(app.agent_local_command("/fork 1"));
    assert_eq!(app.agent.chat.input.text(), rendered);
}

#[cfg(unix)]
#[test]
fn diff_comments_are_forwarded_in_the_native_codex_turn() {
    use std::os::unix::fs::PermissionsExt;
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let root = workspace.path().canonicalize().unwrap();
    let runtime = bin.path().join("codex");
    std::fs::write(&runtime, r#"#!/bin/sh
while IFS= read -r request; do
    case "$request" in
        *'"method":"initialize"'*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{}}' ;;
        *'"method":"thread/start"'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"thread":{"id":"fixture-thread"}}}' ;;
        *'"method":"model/list"'*) printf '%s\n' '{"jsonrpc":"2.0","id":4,"result":{"data":[]}}' ;;
        *'"method":"turn/start"'*)
            printf '%s\n' "$request" > captured.json
            printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"turn":{"id":"fixture-turn"}}}'
            printf '%s\n' '{"jsonrpc":"2.0","method":"item/completed","params":{"threadId":"fixture-thread","turnId":"fixture-turn","item":{"id":"reply","type":"agentMessage","text":"Reviewed."}}}'
            printf '%s\n' '{"jsonrpc":"2.0","method":"turn/completed","params":{"threadId":"fixture-thread","turn":{"id":"fixture-turn","status":"completed"}}}'
            ;;
    esac
done
"#).unwrap();
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut app = open(&root, state.path(), &Default::default());
    app.format.formatter = winc_editor::format::Formatter::with_vars(vec![(
        "PATH".into(),
        bin.path().as_os_str().into(),
    )]);
    app.new_codex_chat();
    diff(&mut app, true);
    comment_at(&mut app, RIGHT, 1, "Keep the timeout configurable.");
    app.agent.chat.input.set_text("Apply the feedback.");
    app.submit_agent();
    let payload = std::fs::read_to_string(root.join("captured.json")).unwrap();
    let msg = Json::parse(&payload).unwrap();
    let prompt = msg
        .get("params")
        .unwrap()
        .get("input")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .get("text")
        .unwrap()
        .as_str()
        .unwrap();
    assert!(
        prompt.starts_with("Apply the feedback.")
            && prompt.contains("Keep the timeout configurable.")
            && prompt.contains("    30\n")
    );
    assert!(
        app.agent
            .chat
            .messages
            .iter()
            .any(|row| row.text == "Reviewed.")
    );
    assert_eq!(app.agent.chat.diff_comment_count(), 0);
}
