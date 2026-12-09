use super::*;
use std::fs;
use tempfile::tempdir;

fn prompt(chat: &mut AgentChat, text: &str) {
    chat.record_prompt(false);
    chat.wire.push(ChatMessage::new(
        "user",
        format!("{text}\nEditor snapshot: {text}"),
    ));
    chat.messages.push(Message {
        role: Role::User,
        text: text.into(),
    });
}

fn result(chat: &mut AgentChat, text: &str) {
    chat.update(AgentEvent::Answer(ChatMessage::new("assistant", text)));
}

fn change(turn: usize, name: &str) -> Change {
    Change {
        path: name.into(),
        before: None,
        after: name.into(),
        disk: None,
        turn: Some(turn),
    }
}

fn stored(project: &Path, state: &Path) -> App {
    let mut app = App::for_test(Default::default(), Default::default());
    app.store.state_path = Some(state.join("state.json"));
    app.open_folder_now(project);
    app
}

#[test]
fn two_compactions_reopen_and_nested_branches_keep_the_exact_native_prefix() {
    let state = tempdir().unwrap();
    let project = tempdir().unwrap();
    let file = project.path().join("note");
    fs::write(&file, "current file version").unwrap();
    let open = || stored(project.path(), state.path());
    let mut app = open();
    let chat = &mut app.agent.chat;
    prompt(chat, "第一问");
    chat.wire[0]
        .images
        .push("data:image/png;base64,historical".into());
    let call = ai::ToolCall {
        id: "call1".into(),
        name: "read_file".into(),
        arguments: r#"{"path":"note"}"#.into(),
    };
    let mut answer = ChatMessage::assistant_calls("", vec![call.clone()]);
    answer
        .response_items
        .push(r#"{"id":"opaque-native-item"}"#.into());
    chat.update(AgentEvent::Answer(answer));
    chat.update(AgentEvent::Started(call));
    chat.update(AgentEvent::Result {
        id: "call1".into(),
        status: ToolStatus::Done,
        wire: ChatMessage::tool_result("call1", "original bytes"),
        output: "original bytes".into(),
    });
    result(chat, "first answer");
    chat.changes.push(change(1, "first"));
    let first = chat.wire.clone();
    prompt(chat, "修改这条");
    let second_turn = chat.messages.len();
    result(chat, "future answer");
    chat.changes.push(change(second_turn, "future edit"));
    chat.update(AgentEvent::Compacted(
        first.len(),
        ChatMessage::new("user", "Earlier conversation summary:\nfirst"),
    ));
    prompt(chat, "later prompt");
    result(chat, "later answer");
    chat.update(AgentEvent::Compacted(
        chat.wire.len(),
        ChatMessage::new("user", "Earlier conversation summary:\nlater secret"),
    ));
    chat.input.set_text("source draft");
    let original = chat.session_id().to_owned();
    app.write_agent_chat().unwrap();
    drop(app);
    let mut app = open();
    app.open_agent_chat(&original).unwrap();
    app.edit_agent_prompt_number("2").unwrap();
    let fork = app.agent.chat.session_id().to_owned();
    assert_ne!(fork, original);
    assert_eq!(app.agent.chat.wire, first);
    assert_eq!(app.agent.chat.input.text(), "修改这条");
    assert!(!app.agent.chat.running());
    assert_eq!(app.agent.chat.changes, [change(1, "first")]);
    assert_eq!(fs::read_to_string(file).unwrap(), "current file version");
    drop(app);
    let mut app = open();
    app.open_agent_chat(&fork).unwrap();
    assert_eq!(app.agent.chat.wire, first);
    app.edit_agent_prompt_number("1").unwrap();
    assert!(app.agent.chat.messages.is_empty() && app.agent.chat.wire.is_empty());
    assert_eq!(app.agent.chat.input.text(), "第一问");
    app.open_agent_chat(&original).unwrap();
    assert_eq!(app.agent.chat.input.text(), "source draft");
    assert!(app.agent.chat.wire[0].content.contains("later secret"));
}

#[test]
fn steering_captures_the_open_turn_before_later_tool_output_and_streaming_text() {
    let state = tempdir().unwrap();
    let project = tempdir().unwrap();
    let mut app = stored(project.path(), state.path());
    let chat = &mut app.agent.chat;
    chat.codex = Some(Default::default());
    prompt(chat, "first");
    chat.update(AgentEvent::Thread("parent".into()));
    result(chat, "first answer");
    chat.record_codex_boundary("turn-one".into());
    prompt(chat, "second");
    chat.begin();
    chat.update(AgentEvent::Started(ai::ToolCall {
        id: "tool".into(),
        name: "run_command".into(),
        arguments: r#"{"command":"pwd"}"#.into(),
    }));
    chat.update(AgentEvent::Log("tool".into(), "early output".into()));
    let tool_row = chat.messages.len() - 1;
    if let Role::Tool(t) = &mut chat.messages[tool_row].role {
        t.expanded = true;
    }
    chat.folded_code.insert(tool_row, BTreeSet::from([0]));
    chat.update(AgentEvent::Delta("partial".into()));
    chat.update(AgentEvent::Steered("edit my steering".into()));
    chat.folded_code.clear();
    if let Role::Tool(t) = &mut chat.messages[tool_row].role {
        t.expanded = false;
    }
    chat.update(AgentEvent::Result {
        id: "tool".into(),
        status: ToolStatus::Done,
        wire: ChatMessage::tool_result("tool", ""),
        output: "FUTURE RESULT".into(),
    });
    result(chat, "FUTURE ANSWER");
    let at = chat
        .messages
        .iter()
        .position(|m| m.text == "edit my steering")
        .unwrap();
    let branch = chat.fork_before(at).unwrap();
    assert_eq!(branch.input.text(), "edit my steering");
    assert!(branch.messages.iter().all(|m| !m.text.contains("FUTURE")));
    let session = branch.codex.unwrap();
    assert!(session.fork);
    assert_eq!(session.thread.as_deref(), Some("parent"));
    assert_eq!(session.through.as_deref(), Some("turn-one"));
    let replay = Json::Array(session.replay).compact();
    for s in ["early output", "partial", "Editor snapshot: second"] {
        assert!(replay.contains(s), "{replay}");
    }
    for s in ["FUTURE", "first answer", "edit my steering"] {
        assert!(!replay.contains(s), "{replay}");
    }
    assert!(chat.running());
    let id = chat.session_id().to_owned();
    app.write_agent_chat().unwrap();
    drop(app);
    let mut app = stored(project.path(), state.path());
    app.open_agent_chat(&id).unwrap();
    let branch = app.agent.chat.fork_before(at).unwrap();
    assert!(
        matches!(&branch.messages[tool_row].role,Role::Tool(t) if t.expanded && t.status==ToolStatus::Interrupted)
    );
    assert_eq!(branch.folded_code[&tool_row], BTreeSet::from([0]));
    assert!(
        !Json::Array(branch.codex.unwrap().replay)
            .compact()
            .contains("FUTURE")
    );
}

#[test]
fn older_chats_use_native_inputs_where_available_and_exclude_future_summaries() {
    let mut chat = AgentChat::default();
    prompt(&mut chat, "old one");
    result(&mut chat, "old answer");
    prompt(&mut chat, "old two");
    result(&mut chat, "later secret");
    chat.branches = Default::default();
    assert!(
        chat.fork_before(2).unwrap().wire[0]
            .content
            .contains("Editor snapshot")
    );
    chat.wire = vec![ChatMessage::new(
        "user",
        "Earlier conversation summary:\nlater secret",
    )];
    chat.messages.push(Message {
        role: Role::Tool(Activity {
            call: ai::ToolCall {
                id: "c".into(),
                name: "compact_context".into(),
                arguments: "{}".into(),
            },
            status: ToolStatus::Done,
            expanded: false,
            history: Default::default(),
        }),
        text: "later secret".into(),
    });
    let branch = chat.fork_before(2).unwrap();
    assert_eq!(
        branch.wire,
        [
            ChatMessage::new("user", "old one"),
            ChatMessage::new("assistant", "old answer")
        ]
    );
    assert!(chat.fork_before(0).unwrap().wire.is_empty());
}
