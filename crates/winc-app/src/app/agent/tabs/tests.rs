use super::*;
use crate::app::PopupRow;
use crate::app::input::context_menu::MenuCommand;
use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
use crate::keymap::Action;
use crate::layout::agent::HistoryAction;
use cpui_render::Rect;
use winit::event::{MouseScrollDelta, TouchPhase};

fn middle(rect: Rect) -> (f32, f32) {
    (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
}

fn pick_new_tab_option(app: &mut App, command: MenuCommand) {
    paint(app);
    let plus = middle(app.tabs.new_tab);
    click(app, plus);
    paint(app);
    let title = app.menu_label(command).title;
    let menu = &app.popup().unwrap().levels[0];
    let index = menu
        .rows
        .iter()
        .position(|row| matches!(row, PopupRow::Item { label, .. } if label.title == title))
        .unwrap();
    let option = middle(menu.row_rects[index]);
    click(app, option);
}

#[test]
fn new_and_saved_conversations_use_top_tabs_and_keep_independent_drafts() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let file = root.join("notes.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let mut app = blank_app(true);
    app.config.terminal_enabled = Some(false);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(&root);
    app.open_path(&file);
    assert!(app.run_action(Action::ToggleAgent));
    assert!(app.agent_editor_shown() && !app.agent_dock_shown());
    let first = app.agent.chat.session_id().to_owned();
    let first_document = app.editor.active().unwrap().id;
    app.agent.chat.messages.extend([
        Message {
            role: Role::User,
            text: "整理本次构建的结果".into(),
        },
        Message {
            role: Role::Assistant,
            text: "### 构建结果\n\n保留了可复现的本地命令。\n\n```sh\ncargo test --workspace\n```"
                .into(),
        },
    ]);
    app.agent.chat.input.set_text("第一份草稿");
    pick_new_tab_option(&mut app, MenuCommand::NewAgentChat);
    let second = app.agent.chat.session_id().to_owned();
    assert_ne!(first, second);
    app.agent.chat.input.set_text("第二份草稿");
    paint(&mut app);
    let tab = app
        .hits
        .tabs
        .iter()
        .find(|hit| app.editor.documents[hit.index].id == first_document)
        .unwrap()
        .tab;
    click(&mut app, (tab.x + 15.0, tab.y + tab.h / 2.0));
    assert_eq!(app.agent.chat.session_id(), first);
    assert_eq!(app.agent.chat.input.text(), "第一份草稿");
    paint(&mut app);
    assert!(app.hits.agent.list.w > 450.0);
    assert_eq!(
        app.editor
            .tabs()
            .iter()
            .filter(|doc| doc.agent_chat.is_some())
            .count(),
        2
    );
    shoot_if_asked(&mut app, "agent-editor-conversation-tabs");
    let mode = app
        .hits
        .agent
        .pickers
        .iter()
        .find(|(_, kind)| *kind == AgentMenuKind::ApprovalModes)
        .unwrap()
        .0;
    click(&mut app, (mode.x + mode.w / 2.0, mode.y + mode.h / 2.0));
    paint(&mut app);
    assert_eq!(app.hits.agent.menu.len(), AgentPermission::MODES.len());
    shoot_if_asked(&mut app, "agent-editor-approval-modes");
    let row = app.hits.agent.menu[1].0;
    click(&mut app, (row.x + 10.0, row.y + 12.0));
    assert_eq!(app.agent_permission().unwrap(), AgentPermission::AutoReview);
    assert!(app.run_action(Action::Find));
    assert_eq!(app.bars.prompt_kind, crate::app::PromptKind::AgentHistory);
    let bar = app.prompt_bar();
    assert!(bar.w > 0.0 && app.layout.editor.contains(bar.x, bar.y));
    app.bars.goto_input.as_mut().unwrap().set_text("构建结果");
    app.submit_prompt();
    assert_eq!(app.agent.chat.input.text(), "第一份草稿");
    assert!(app.agent.chat.layout.search.is_some());

    app.open_agent_chat(&second).unwrap();
    assert_eq!(app.agent.chat.input.text(), "第二份草稿");
    let second_title = "复查构建日志";
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: second_title.into(),
    });
    assert_eq!(app.editor.tabs().len(), 3);
    app.save_agent_chat();
    app.remember_session();
    let saved = app.state.clone();
    drop(app);

    let mut reopened = blank_app(true);
    reopened.store.state_path = Some(state.path().join("state.json"));
    reopened.state = saved;
    reopened.open_folder_now(&root);
    paint(&mut reopened);
    assert_eq!(
        reopened
            .editor
            .tabs()
            .iter()
            .filter(|doc| doc.agent_chat.is_some())
            .count(),
        2
    );
    assert_eq!(reopened.agent.chat.session_id(), second);
    assert_eq!(reopened.agent.chat.input.text(), "第二份草稿");
    assert_eq!(
        reopened.agent_permission().unwrap(),
        AgentPermission::AutoReview
    );
    reopened.toggle_agent_editor();
    assert_eq!(
        reopened
            .editor
            .tabs()
            .iter()
            .filter(|doc| doc.agent_chat.is_some())
            .count(),
        1
    );
    pick_new_tab_option(&mut reopened, MenuCommand::OpenAgentChats);
    paint(&mut reopened);
    let index = reopened
        .agent_chat_choices()
        .iter()
        .position(|title| title == second_title)
        .unwrap();
    let row = reopened
        .hits
        .agent
        .menu
        .iter()
        .find(|(_, key)| *key == (AgentMenuKind::Sessions, index))
        .unwrap()
        .0;
    click(&mut reopened, (row.x + 10.0, row.y + row.h / 2.0));
    assert_eq!(reopened.agent.chat.session_id(), second);
    assert!(reopened.agent_editor_shown() && !reopened.agent_dock_shown());
    assert_eq!(reopened.editor.tabs().len(), 3);
    assert_eq!(reopened.agent.chat.input.text(), "第二份草稿");
}

#[test]
fn split_chats_keep_their_history_interactive_while_a_different_pane_has_focus() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let file = root.join("main.rs");
    std::fs::write(&file, "fn main() {\n    println!(\"Winc\");\n}\n").unwrap();
    let mut app = blank_app(true);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(&root);
    app.open_path(&file);
    assert!(app.run_action(Action::SplitRight));
    let [left, right] = app.panes.rects[..] else {
        panic!("expected two panes");
    };
    pick_new_tab_option(&mut app, MenuCommand::NewAgentChat);
    let right_chat = app.agent.chat.session_id().to_owned();
    app.agent.chat.messages.extend([
        Message {
            role: Role::User,
            text: "运行构建检查".into(),
        },
        Message {
            role: Role::Assistant,
            text: "### 构建日志\n\n```sh\ncargo check --workspace\n```".into(),
        },
    ]);
    app.agent.chat.input.set_text("继续检查构建结果");

    click(&mut app, middle(left.editor));
    paint(&mut app);
    assert_eq!(app.editor.panes.focused, left.id);
    assert!(app.editor.active().unwrap().path.as_deref() == Some(file.as_path()));
    let background_input = app.with_pane(right.id, |app| app.hits.agent.field);
    assert!(
        background_input.w > 0.0
            && right
                .editor
                .contains(background_input.x, background_input.y)
    );
    shoot_if_asked(&mut app, "agent-editor-split-code");
    assert!(app.run_action(Action::ToggleAgent));
    assert_eq!(app.editor.panes.focused, right.id);
    assert_eq!(app.agent.chat.session_id(), right_chat);
    click(&mut app, middle(left.editor));
    assert_eq!(
        app.editor.active().unwrap().path.as_deref(),
        Some(file.as_path())
    );

    pick_new_tab_option(&mut app, MenuCommand::NewAgentChat);
    let left_chat = app.agent.chat.session_id().to_owned();
    app.agent.chat.messages.extend([
        Message {
            role: Role::User,
            text: "复查错误处理".into(),
        },
        Message {
            role: Role::Assistant,
            text: "### 定位结果\n\n```rust\nfn validate() -> bool { true }\n```".into(),
        },
    ]);
    app.agent.chat.input.set_text("请补充边界用例");
    let (active_turn, _) = app.agent.chat.begin();
    let toggle_code = |app: &App| {
        app.hits
            .agent
            .history
            .iter()
            .find_map(|(rect, action)| {
                matches!(action, HistoryAction::ToggleCode(..)).then_some(*rect)
            })
            .unwrap()
    };
    paint(&mut app);
    let right_toggle = app.with_pane(right.id, |app| toggle_code(app));
    click(&mut app, middle(right_toggle));
    assert_eq!(app.editor.panes.focused, right.id);
    assert_eq!(app.agent.chat.session_id(), right_chat);
    assert_eq!(app.agent.chat.input.text(), "继续检查构建结果");
    assert_eq!(
        app.agent.chat.folded_code.get(&1).map(BTreeSet::len),
        Some(1)
    );
    assert_eq!(
        app.agent_tab_title(&right_chat).as_deref(),
        Some("运行构建检查")
    );
    assert_eq!(
        app.agent_tab_title(&left_chat).as_deref(),
        Some("执行中 · 复查错误处理")
    );
    shoot_if_asked(&mut app, "agent-editor-split-conversations");
    let current_marker = app
        .agent
        .chat
        .sessions
        .directory
        .as_ref()
        .unwrap()
        .join("current");
    let output = "保留可见的诊断。\n\n".repeat(40);
    app.agent_update(active_turn, AgentEvent::Delta(output.clone()));
    app.agent_update(
        active_turn,
        AgentEvent::FinalAnswer(ChatMessage::new("assistant", output)),
    );
    app.agent_update(active_turn, AgentEvent::Done);
    paint(&mut app);
    assert_eq!(
        std::fs::read_to_string(&current_marker).unwrap(),
        right_chat
    );
    let left_list = app.with_pane(left.id, |app| app.hits.agent.list);
    let (x, y) = middle(left_list);
    app.on_mouse_move(x, y);
    app.on_wheel_event(MouseScrollDelta::LineDelta(0.0, 4.0), TouchPhase::Moved);
    assert_eq!(app.editor.panes.focused, right.id);
    let left_scroll = app
        .link
        .shared
        .agent_chats
        .borrow()
        .iter()
        .find(|chat| chat.session_id() == left_chat)
        .unwrap()
        .scroll;
    assert!(left_scroll > 0.0);
    assert_eq!(app.agent.chat.scroll, 0.0);

    app.save_agent_chat();
    app.remember_session();
    let saved = app.state.clone();
    drop(app);
    let mut reopened = blank_app(true);
    reopened.store.state_path = Some(state.path().join("state.json"));
    reopened.state = saved;
    reopened.open_folder_now(&root);
    paint(&mut reopened);
    assert_eq!(reopened.agent.chat.session_id(), right_chat);
    assert_eq!(
        reopened.agent.chat.folded_code.get(&1).map(BTreeSet::len),
        Some(1)
    );
    let left = reopened.panes.rects[0];
    let left_input = reopened.with_pane(left.id, |app| app.hits.agent.field);
    assert!(left_input.w > 0.0 && left.editor.contains(left_input.x, left_input.y));
    assert_eq!(std::fs::read_to_string(current_marker).unwrap(), right_chat);
    click(&mut reopened, middle(left_input));
    assert_eq!(reopened.agent.chat.session_id(), left_chat);
    assert_eq!(reopened.agent.chat.input.text(), "请补充边界用例");
    assert!(reopened.agent.chat.folded_code.is_empty());
    assert!(
        reopened
            .agent
            .chat
            .messages
            .iter()
            .any(|message| message.text.contains("保留可见的诊断"))
    );
}

#[test]
fn split_panes_keep_thumbnails_and_pending_approvals_separate() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let left_image = root.join("left.png");
    let right_image = root.join("right.png");
    let write_image = |path: &Path, size: usize, color: [u8; 4]| {
        let bytes = winc_editor::paste::encode_png(size, size, &color.repeat(size * size)).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    write_image(&left_image, 32, [70, 125, 215, 255]);
    write_image(&right_image, 24, [67, 170, 130, 255]);

    let mut app = blank_app(true);
    app.open_folder_now(&root);
    app.new_agent_editor_chat();
    let left_chat = app.agent.chat.session_id().to_owned();
    app.agent.chat.name_branch("左侧预览".into());
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: "### 左侧预览\n\n![蓝色图像](left.png)".into(),
    });
    let (left_turn, _) = app.agent.chat.begin();
    assert!(app.run_action(Action::SplitRight));
    app.new_agent_editor_chat();
    let right_chat = app.agent.chat.session_id().to_owned();
    app.agent.chat.name_branch("右侧预览".into());
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: "### 右侧预览\n\n![绿色图像](right.png)".into(),
    });
    let (right_turn, _) = app.agent.chat.begin();
    let [left, right] = app.panes.rects[..] else {
        panic!("expected two panes");
    };
    paint(&mut app);
    paint(&mut app);
    assert!(app.agent.images.pixels(&right_image).is_some());
    assert!(app.agent.images.pixels(&left_image).is_none());
    app.with_pane(left.id, |app| {
        assert!(app.agent.images.pixels(&left_image).is_some());
        assert!(app.agent.images.pixels(&right_image).is_none());
    });
    write_image(&left_image, 16, [70, 125, 215, 255]);
    app.apply_changes(winc_editor::Changes {
        paths: vec![left_image.clone()],
        ..Default::default()
    });
    paint(&mut app);
    paint(&mut app);
    assert_eq!(app.agent.images.size(&right_image), Some((24, 24)));
    assert_eq!(
        app.with_pane(left.id, |app| app.agent.images.size(&left_image)),
        Some((16, 16))
    );

    let request = |app: &mut App, turn, command: &str| {
        let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let call = ai::ToolCall {
            id: ticket.to_string(),
            name: "run_command".into(),
            arguments: Json::object([("command", Json::String(command.into()))]).compact(),
        };
        app.agent_update(turn, AgentEvent::Started(call.clone()));
        let (sender, result) = std::sync::mpsc::channel();
        APPROVALS.lock().unwrap().insert(ticket, sender);
        app.agent_approval(
            turn,
            ticket,
            permissions::approval_request(&call, None).unwrap(),
        );
        (ticket.to_string(), result)
    };
    let (previous_id, previous) = request(&mut app, left_turn, "printf previous");
    let (_, right_decision) = request(&mut app, right_turn, "printf right");
    paint(&mut app);
    let button = |app: &App, allow| {
        app.hits
            .agent
            .approval
            .iter()
            .find_map(|(rect, is_allow)| (*is_allow == allow).then_some(*rect))
            .unwrap()
    };
    let old_allow = app.with_pane(left.id, |app| button(app, true));
    let (_, left_decision) = request(&mut app, left_turn, "printf left");
    assert!(matches!(previous.try_recv(), Ok(Decision::Deny)));
    click(&mut app, middle(old_allow));
    assert_eq!(app.editor.panes.focused, left.id);
    assert!(left_decision.try_recv().is_err());
    assert!(right_decision.try_recv().is_err());

    app.agent_update(
        left_turn,
        AgentEvent::Result {
            status: ToolStatus::Denied,
            wire: ChatMessage::tool_result(&previous_id, "cancelled"),
            id: previous_id,
            output: "请求已替换".into(),
        },
    );
    assert_eq!(
        app.agent_tab_title(&left_chat).as_deref(),
        Some("待批准 · 左侧预览")
    );
    assert_eq!(
        app.agent_tab_title(&right_chat).as_deref(),
        Some("待批准 · 右侧预览")
    );

    paint(&mut app);
    shoot_if_asked(&mut app, "agent-editor-split-approvals");
    let allow_left = button(&app, true);
    click(&mut app, middle(allow_left));
    assert!(matches!(left_decision.try_recv(), Ok(Decision::Allow)));
    assert!(right_decision.try_recv().is_err());
    paint(&mut app);
    let deny_right = app.with_pane(right.id, |app| button(app, false));
    click(&mut app, middle(deny_right));
    assert_eq!(app.editor.panes.focused, right.id);
    assert!(matches!(right_decision.try_recv(), Ok(Decision::Deny)));
}
