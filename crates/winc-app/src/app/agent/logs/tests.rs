use super::*;

#[cfg(unix)]
mod timings;

fn sample_output() -> String {
    let progress = "checking cached package winc-agent\n".repeat(2600);
    format!(
        "Running workspace checks\n{progress}archive-only-marker · 初次出现\n{progress}archive-only-marker · 第二次出现\n{progress}error: workspace validation failed\n"
    )
}

#[test]
fn command_log_objects_are_deduplicated_and_verified_before_use() {
    let tmp = tempfile::tempdir().unwrap();
    let store = checkpoint::Store(tmp.path().join("objects"));
    let text = sample_output();
    let object = Object::save(&store, &text).unwrap();
    assert_eq!(Object::save(&store, &text).unwrap(), object);
    assert_eq!(fs::read_dir(directory(&store)).unwrap().count(), 1);
    let path = directory(&store).join(&object.hash);
    let cancel = Cancel::default();
    assert_eq!(object.read(&store, &cancel).unwrap(), text);
    cancel.cancel();
    assert_eq!(
        object.read(&store, &cancel).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    let mut bad = object.clone();
    bad.bytes = 50;
    assert!(bad.read(&store, &Cancel::default()).is_err());
    fs::write(&path, b"corrupt gzip").unwrap();
    assert!(object.read(&store, &Cancel::default()).is_err());
    Object::save(&store, &text).unwrap();
    assert_eq!(object.read(&store, &Cancel::default()).unwrap(), text);
    fs::remove_file(&path).unwrap();
    assert_eq!(
        object.read(&store, &Cancel::default()).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    #[cfg(unix)]
    {
        let outside = tmp.path().join("elsewhere");
        fs::write(&outside, "outside the archive").unwrap();
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        assert!(object.read(&store, &Cancel::default()).is_err());
        Object::save(&store, &text).unwrap();
        assert_eq!(fs::read_to_string(outside).unwrap(), "outside the archive");
    }
}

#[test]
fn command_capture_keeps_interrupted_output_and_marks_capped_logs() {
    let tmp = tempfile::tempdir().unwrap();
    let store = checkpoint::Store(tmp.path().join("objects"));
    let events = Mutex::new(Vec::new());
    let emit = capture(Some(store.clone()), |event| {
        events.lock().unwrap().push(event)
    });
    let start = |id: &str| {
        AgentEvent::Started(ai::ToolCall {
            id: id.into(),
            name: "run_command".into(),
            arguments: "{}".into(),
        })
    };
    emit(start("cancelled"));
    let text = sample_output();
    emit(AgentEvent::Log("cancelled".into(), text.clone()));
    emit(start("large"));
    let block = "校验日志输出\n".repeat(2048);
    for _ in 0..=(LIMIT / block.len()) {
        emit(AgentEvent::Log("large".into(), block.clone()));
    }
    emit(AgentEvent::Log(
        "large".into(),
        "error: final diagnostic".into(),
    ));
    emit(AgentEvent::CommandResult(CommandResult {
        id: "large".into(),
        status: ToolStatus::Failed,
        wire: ChatMessage::tool_result("large", ""),
        output: "exit 17".into(),
    }));
    emit(AgentEvent::Done);
    let events = events.lock().unwrap();
    let stored = |command: &str| {
        events
            .iter()
            .find_map(|event| match event {
                AgentEvent::CommandOutput {
                    id,
                    preview,
                    record: Some(log),
                } if id == command => {
                    assert!(preview.len() <= INLINE);
                    Some((
                        log.limited,
                        log.object
                            .as_ref()
                            .unwrap()
                            .read(&store, &Cancel::default())
                            .unwrap(),
                    ))
                }
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(stored("cancelled"), (false, text));
    let (limited, text) = stored("large");
    assert!(limited && text.len() <= LIMIT);
    assert!(text.contains(t!("agent-log-limit-marker")));
    assert!(text.ends_with("error: final diagnostic\nexit 17"));
    assert!(matches!(events.last(), Some(AgentEvent::Done)));
}

mod history_view {
    use super::*;
    use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
    use crate::layout::agent::HistoryAction;

    fn press(app: &mut App, action: HistoryAction) {
        paint(app);
        let hit = app
            .hits
            .agent
            .history
            .iter()
            .find_map(|(rect, hit)| {
                (*hit == action && rect.w >= 4.0 && rect.h >= 4.0).then_some(*rect)
            })
            .unwrap_or_else(|| panic!("missing {action:?}"));
        click(app, (hit.x + hit.w / 2.0, hit.y + hit.h / 2.0));
    }

    #[test]
    fn command_output_is_searchable_copyable_and_reopenable() {
        let workspace = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let text = sample_output();
        let expected = format!("{}\nexit 17", text.trim_end());
        assert!(expected.len() > FILE_LIMIT);
        let open = |dark| {
            let mut app = blank_app(dark);
            app.store.state_path = Some(state.path().join("state.json"));
            app.open_folder_now(workspace.path());
            app.show_agent_tab();
            app.terminal.width = 330.0;
            app.relayout();
            app
        };
        let mut app = open(true);
        app.agent.chat.messages.push(Message {
            role: Role::User,
            text: "Run workspace checks".into(),
        });
        let (turn, _) = app.agent.chat.begin();
        let events = Mutex::new(Vec::new());
        let emit = capture(Some(app.agent.chat.checkpoint_store().unwrap()), |event| {
            events.lock().unwrap().push(event);
        });
        let id = "command";
        emit(AgentEvent::Started(ai::ToolCall {
            id: id.into(),
            name: "run_command".into(),
            arguments: r#"{"command":"cargo test"}"#.into(),
        }));
        let mut bytes = text.as_str();
        while !bytes.is_empty() {
            let len = prefix_end(bytes, 15_000);
            let (chunk, rest) = bytes.split_at(len);
            emit(AgentEvent::Log(id.into(), chunk.into()));
            bytes = rest;
        }
        emit(AgentEvent::CommandResult(CommandResult {
            id: id.into(),
            status: ToolStatus::Failed,
            wire: ChatMessage::tool_result(id, ""),
            output: "exit 17".into(),
        }));
        emit(AgentEvent::Done);
        for event in std::mem::take(&mut *events.lock().unwrap()) {
            app.agent_update(turn, event);
        }
        let (row, message) = app
            .agent
            .chat
            .messages
            .iter()
            .enumerate()
            .find(|(_, m)| m.command_log().is_some())
            .expect("long command archive");
        let object = message
            .command_log()
            .unwrap()
            .object
            .as_ref()
            .unwrap()
            .clone();
        assert_eq!(object.bytes, expected.len());
        assert!(message.text.len() <= INLINE && !message.text.contains("archive-only-marker"));
        assert!(matches!(&message.role, Role::Tool(t) if t.status == ToolStatus::Failed));
        assert_eq!(
            history::error_line(&message.text),
            "error: workspace validation failed"
        );
        assert_eq!(exit_code(&message.text), Some("17"));
        let session = app.agent.chat.session_id().to_owned();
        drop(app);

        for (dark, screenshot) in [
            (true, "agent-command-archive-dark"),
            (false, "agent-command-archive-light"),
        ] {
            let mut app = open(dark);
            app.open_agent_chat(&session).unwrap();
            assert!(app.agent_local_command("/sessions archive-only-marker"));
            app.choose_agent_chat(
                app.selected_chat_row()
                    .expect("the open chat matched its archive"),
            );
            assert_eq!(app.agent.chat.session_id(), session);
            let search = app.agent.chat.layout.search.as_ref().unwrap();
            assert_eq!((search.position, search.total()), (1, 2));
            press(&mut app, HistoryAction::NextMatch);
            let search = app.agent.chat.layout.search.as_ref().unwrap();
            assert_eq!((search.position, search.total()), (2, 2));
            let snippet = search.log_snippet(&app.agent.chat.messages).unwrap();
            assert_eq!(&snippet.text[snippet.hit.clone()], "archive-only-marker");
            assert!(snippet.text.contains("第二次出现") && !snippet.text.contains("初次出现"));
            paint(&mut app);
            let rendered = app.agent.chat.layout.rows[&row].sections.last().unwrap();
            assert!(rendered.items.iter().any(|item| matches!(item,
                winc_typeset::Item::Fill { color, .. } if *color == app.palette.search_current)));
            shoot_if_asked(&mut app, screenshot);
            press(&mut app, HistoryAction::CopyLog(row));
            assert_eq!(app.clipboard_text().unwrap(), expected);
            press(&mut app, HistoryAction::OpenLog(row));
            let doc = app.editor.active().unwrap();
            assert!(doc.readonly_reason().is_some());
            assert_eq!(doc.text().rope().unwrap().to_string(), expected);
            app.new_agent_chat(true);
            assert_ne!(app.agent.chat.session_id(), session);
            assert_eq!(
                app.agent.chat.messages[row]
                    .command_log()
                    .unwrap()
                    .object
                    .as_ref(),
                Some(&object)
            );
            let store = app.agent.chat.object_store().unwrap();
            assert_eq!(object.read(&store, &Cancel::default()).unwrap(), expected);
            // The second screenshot also exercises a cold reopen of the original.
            if !dark {
                fs::remove_file(directory(&store).join(&object.hash)).unwrap();
                app.read_agent_log(row, true);
                assert_eq!(
                    app.notices.history().front().unwrap().text,
                    t!("agent-log-read-failed")
                );
                assert!(
                    app.agent.chat.messages[row]
                        .text
                        .contains("workspace validation failed")
                );
            }
        }
    }
}
