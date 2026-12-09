use super::*;
use crate::app::agent::Activity;
use crate::app::snapshot::{blank_app, paint, shoot_if_asked};
use crate::layout::agent::HistoryAction;
use std::fs;
use winc_editor::ai::ToolCall;

fn workspace(root: &Path) -> App {
    let mut app = blank_app(true);
    app.store.state_path = Some(root.join("state.json"));
    app.open_folder_now(&root.join("project"));
    app.show_agent_tab();
    app
}

fn message(role: Role, text: impl Into<Text>) -> Message {
    Message {
        role,
        text: text.into(),
    }
}

fn tool(id: &str, name: &str, text: String) -> Message {
    message(
        Role::Tool(Activity {
            call: ToolCall {
                id: id.to_owned(),
                name: name.to_owned(),
                arguments: r#"{"path":"src/settings.rs"}"#.into(),
            },
            expanded: false,
            status: ToolStatus::Done,
            history: Default::default(),
        }),
        text,
    )
}

fn files(app: &App) -> Vec<PathBuf> {
    fs::read_dir(app.agent.chat.message_bodies().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

#[test]
fn reopening_only_loads_bodies_used_by_the_view_and_finds_hidden_matches() {
    let fixture = tempfile::tempdir().unwrap();
    fs::create_dir(fixture.path().join("project")).unwrap();
    let needle = "索引尾部 😀";
    let code = format!(
        "{}let label = \"{needle}\";\n",
        "// Earlier source line.\n".repeat(420)
    );
    let answer = format!(
        "<details>\n<summary>生成的 Rust 配置</summary>\n\n~~~rust\n{code}~~~\n\n</details>"
    );
    let tool_output = format!("{}结尾的工具匹配\n", "long source file line\n".repeat(300));
    let recent = format!(
        "**最新答复**\n\n~~~rust\n{}~~~",
        "let sample = true;\n".repeat(240)
    );
    {
        let mut app = workspace(fixture.path());
        let chat = &mut app.agent.chat;
        chat.messages = vec![
            message(Role::User, "生成配置"),
            message(Role::Assistant, answer),
            tool("read", "read_file", tool_output.clone()),
            tool("list", "list_files", "src/settings.rs".into()),
        ];
        chat.messages
            .extend((0..70).map(|i| message(Role::Assistant, format!("普通消息 {i}"))));
        chat.messages.push(message(Role::Assistant, recent));
        chat.folded_code.insert(1, [0].into_iter().collect());
        chat.input.set_text("留在原对话的草稿");
        app.write_agent_chat().unwrap();
        assert_eq!(files(&app).len(), 3);
    }

    let mut app = workspace(fixture.path());
    let [reply, tool, latest] =
        [1, 2, 74].map(|row| app.agent.chat.messages[row].text.object().unwrap().clone());
    assert!(app.agent.chat.layout.bodies.loaded.is_empty());
    assert!(app.agent.chat.messages[1].text.preview().len() <= PREVIEW_BYTES);
    assert!(!app.agent.chat.messages[1].text.contains(needle));
    assert_eq!(app.agent.chat.input.text(), "留在原对话的草稿");
    paint(&mut app);
    assert!(app.agent.chat.layout.bodies.loaded.contains_key(&latest));
    assert!(!app.agent.chat.layout.bodies.loaded.contains_key(&reply));
    assert!(!app.agent.chat.layout.bodies.loaded.contains_key(&tool));

    app.agent_local_command(&format!("/find {needle}"));
    paint(&mut app);
    let layout = &app.agent.chat.layout;
    let matching = layout.search.as_ref().unwrap();
    assert_eq!(matching.total(), 1);
    assert_eq!(matching.active.unwrap().row, 1);
    let result = layout.rows[&1]
        .sections
        .iter()
        .flat_map(|s| &s.codes)
        .find(|(_, code)| code.text.contains(needle))
        .expect("search must reveal the nested saved fence");
    let code = code.trim_end_matches('\n');
    assert!(
        result.1.text.as_ref() == code,
        "the complete fence must be available"
    );
    assert!(!result.1.folded);
    assert!(!layout.bodies.loaded.contains_key(&latest));
    shoot_if_asked(&mut app, "agent-archived-message-search");

    let copy = app
        .hits
        .agent
        .history
        .iter()
        .position(
            |(_, action)| matches!(action, HistoryAction::Copy(_, text) if text.as_ref() == code),
        )
        .unwrap();
    app.activate_agent_history(copy);
    assert!(app.clipboard_text().as_deref() == Some(code));

    app.agent_local_command("/find 结尾的工具匹配");
    paint(&mut app);
    let layout = &app.agent.chat.layout;
    assert!(layout.groups.at(2).unwrap().open);
    assert_eq!(layout.search.as_ref().unwrap().total(), 1);
    assert!(
        layout.rows[&2]
            .sections
            .iter()
            .flat_map(|s| &s.codes)
            .any(|(_, code)| code.text.as_ref() == tool_output)
    );
    assert_eq!(app.agent.chat.input.text(), "留在原对话的草稿");
}

#[test]
fn a_fork_shares_saved_bodies_and_a_missing_body_keeps_other_messages_readable() {
    let fixture = tempfile::tempdir().unwrap();
    fs::create_dir(fixture.path().join("project")).unwrap();
    let body = format!("{}\n最终可复制的正文", "段落内容\n".repeat(500));
    let original;
    {
        let mut app = workspace(fixture.path());
        app.agent.chat.messages = vec![
            message(Role::User, "第一个问题"),
            message(Role::Assistant, body.clone()),
            message(Role::User, "后来的问题"),
            message(Role::Assistant, "后来的答复"),
        ];
        original = app.agent.chat.session_id().to_owned();
        app.write_agent_chat().unwrap();
    }
    let mut app = workspace(fixture.path());
    assert_eq!(app.agent.chat.session_id(), original);
    app.copy_agent_message(1);
    assert_eq!(app.clipboard_text().as_deref(), Some(body.as_str()));
    app.agent_local_command("/fork 2");
    assert_ne!(app.agent.chat.session_id(), original);
    assert_eq!(app.agent.chat.input.text(), "后来的问题");
    let preserved = app
        .agent
        .chat
        .wire
        .iter()
        .find(|entry| entry.role == "assistant")
        .unwrap();
    assert_eq!(preserved.content, body);
    app.write_agent_chat().unwrap();
    assert_eq!(files(&app).len(), 1);
    let file = files(&app).pop().unwrap();
    fs::write(file, "corrupted archive").unwrap();
    drop(app);

    let mut app = workspace(fixture.path());
    app.open_agent_chat(&original).unwrap();
    app.find_agent_message("第一个问题");
    paint(&mut app);
    assert!(
        app.agent
            .chat
            .layout
            .rows
            .values()
            .flat_map(|r| &r.sections)
            .any(|section| section
                .text
                .contains(winc_i18n::t!("agent-history-body-unavailable")))
    );
    assert_eq!(app.agent.chat.messages[3].text, "后来的答复");
    app.set_clipboard("keep clipboard".into(), false);
    app.copy_agent_message(1);
    assert_eq!(app.clipboard_text().as_deref(), Some("keep clipboard"));
    app.agent_local_command("/fork 2");
    assert_eq!(app.agent.chat.session_id(), original);
}
