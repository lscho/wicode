use super::*;
use crate::app::agent::{Activity, Approval, Message, Role as MessageRole, ToolStatus};
use crate::app::snapshot::{blank_app, paint};
use winc_editor::ai::ToolCall;
use winit::keyboard::Key;

fn open(dir: &std::path::Path) -> App {
    let mut app = blank_app(false);
    let project = dir.join("project");
    std::fs::create_dir(&project).unwrap();
    app.store.state_path = Some(dir.join("state.json"));
    app.open_folder_now(&project);
    app.new_agent_editor_chat();
    app
}

fn update(app: &mut App) -> TreeUpdate {
    paint(app);
    let blocked = app.accessibility_blocked();
    app.window.accessibility.publish(blocked);
    app.window.accessibility.last.clone().unwrap()
}

fn request(app: &mut App, id: NodeId, action: Action, data: Option<ActionData>) {
    app.handle_event(UserEvent::AccessibilityAction(ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: id,
        data,
    }));
}

fn visible(tree: &TreeUpdate, text: &str) -> bool {
    tree.nodes.iter().any(|(_, node)| {
        [node.label(), node.value(), node.description()]
            .into_iter()
            .flatten()
            .any(|label| label.contains(text))
    })
}

fn tool(name: &str, status: ToolStatus, text: &str) -> Message {
    Message {
        role: MessageRole::Tool(Activity {
            call: ToolCall {
                id: name.into(),
                name: name.into(),
                arguments: "{}".into(),
            },
            status,
            expanded: false,
            history: Default::default(),
        }),
        text: text.into(),
    }
}

#[test]
fn a_reader_expands_the_same_tool_and_code_controls_as_the_keyboard() {
    let fixture = tempfile::tempdir().unwrap();
    let mut app = open(fixture.path());
    app.agent.chat.messages =
        vec![
        tool("read_file", ToolStatus::Done, "first tool output"),
        tool("list_files", ToolStatus::Done, "second tool output"),
        tool("run_command", ToolStatus::Failed, "error: missing symbol\nexit 1"),
        Message {
            role: MessageRole::Assistant,
            text: "### 诊断\n\n[项目配置](src/config.rs#L2)\n\n> ```rust\n> let answer = 7;\n> ```"
                .into(),
        },
    ];
    paint(&mut app);
    assert!(app.window.accessibility.frame.is_none());
    app.window
        .accessibility
        .state
        .store(INITIAL, Ordering::Relaxed);
    let tree = update(&mut app);
    assert!(visible(&tree, "missing symbol"));
    assert!(visible(&tree, "let answer = 7"));
    assert!(
        tree.nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Link && node.label() == Some("项目配置"))
    );
    assert!(!visible(&tree, "first tool output"));
    let target = |action: &HistoryAction, app: &App| {
        app.window
            .accessibility
            .actions
            .iter()
            .find_map(|(&id, target)| match target {
                Target::Chat(_, ChatAction::History { action: other, .. }) if other == action => {
                    Some(id)
                }
                _ => None,
            })
            .unwrap()
    };
    let group = target(&HistoryAction::ToggleGroup(0), &app);
    let state = |tree: &TreeUpdate, id| {
        tree.nodes
            .iter()
            .find(|(key, _)| *key == id)
            .unwrap()
            .1
            .is_expanded()
    };
    assert_eq!(state(&tree, group), Some(false));
    request(&mut app, group, Action::Focus, None);
    assert_eq!(update(&mut app).focus, group);
    app.on_key_agent_history(&Key::Named(NamedKey::Enter));
    let tree = update(&mut app);
    assert_eq!(tree.focus, group);
    assert_eq!(state(&tree, group), Some(true));
    request(&mut app, group, Action::Collapse, None);
    request(&mut app, group, Action::Collapse, None);
    request(&mut app, group, Action::Expand, None);
    assert_eq!(state(&update(&mut app), group), Some(true));
    let read = target(&HistoryAction::Toggle(0), &app);
    request(&mut app, read, Action::Click, None);
    assert!(visible(&update(&mut app), "first tool output"));

    let code = app
        .window
        .accessibility
        .actions
        .iter()
        .find_map(|(&id, target)| {
            matches!(
                target,
                Target::Chat(
                    _,
                    ChatAction::History {
                        action: HistoryAction::ToggleCode(3, _),
                        ..
                    }
                )
            )
            .then_some(id)
        })
        .unwrap();
    request(&mut app, code, Action::Collapse, None);
    request(&mut app, code, Action::Collapse, None);
    let tree = update(&mut app);
    assert_eq!(tree.focus, code);
    assert_eq!(state(&tree, code), Some(false));
    assert!(!visible(&tree, "let answer = 7"));
}

#[test]
fn old_approval_controls_cannot_answer_a_replacement_request() {
    let fixture = tempfile::tempdir().unwrap();
    let mut app = open(fixture.path());
    app.window
        .accessibility
        .state
        .store(INITIAL, Ordering::Relaxed);
    let approval = |ticket: u64| Approval {
        ticket,
        call_id: ticket.to_string(),
        tool: "write_file".into(),
        title: "Write a file".into(),
        detail: format!("note-{ticket}.txt"),
        choices: Vec::new(),
        diff: Vec::new(),
        edit: None,
        elicitation: None,
    };
    let deny = |app: &App| {
        app.window
            .accessibility
            .actions
            .iter()
            .find_map(|(&id, target)| {
                matches!(
                    target,
                    Target::Chat(
                        _,
                        ChatAction::History {
                            action: HistoryAction::Approval(false),
                            ..
                        }
                    )
                )
                .then_some(id)
            })
            .unwrap()
    };
    app.agent.chat.approval = Some(approval(1_000_001));
    assert!(visible(&update(&mut app), "note-1000001.txt"));
    let previous = deny(&app);
    app.agent.chat.approval = Some(approval(1_000_002));
    request(&mut app, previous, Action::Click, None);
    assert_eq!(app.agent.chat.approval.as_ref().unwrap().ticket, 1_000_002);
    assert!(visible(&update(&mut app), "note-1000002.txt"));
    let current = deny(&app);
    assert_ne!(current, previous);
    request(&mut app, previous, Action::Click, None);
    assert!(app.agent.chat.approval.is_some());
    request(&mut app, current, Action::Click, None);
    assert!(app.agent.chat.approval.is_none());
}

#[test]
fn reader_can_switch_chat_tabs_and_page_through_a_virtual_history() {
    let fixture = tempfile::tempdir().unwrap();
    let mut app = open(fixture.path());
    app.window
        .accessibility
        .state
        .store(INITIAL, Ordering::Relaxed);
    let first = app.editor.active().unwrap().id;
    let first_chat = app.agent.chat.session_id().to_owned();
    app.agent_local_command("/rename 历史回放");
    app.agent.chat.messages = (0..10_000)
        .map(|i| Message {
            role: MessageRole::Assistant,
            text: format!("Saved message {i}").into(),
        })
        .collect();
    app.agent.chat.input.set_text("Original draft");
    let tree = update(&mut app);
    let new = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(t!("agent-ax-new-tab")))
        .unwrap()
        .0;
    request(&mut app, new, Action::Click, None);
    let menu = update(&mut app);
    let new_chat = menu
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == Role::MenuItem && node.label() == Some(t!("agent-new-chat"))
        })
        .unwrap()
        .0;
    request(&mut app, new_chat, Action::Click, None);
    let tree = update(&mut app);
    assert_eq!(
        tree.nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Tab)
            .count(),
        2
    );
    let tab = app
        .window
        .accessibility
        .actions
        .iter()
        .find_map(|(&id, target)| {
            matches!(target, Target::Tab(_, doc) if *doc == first).then_some(id)
        })
        .unwrap();
    request(&mut app, tab, Action::Click, None);
    assert_eq!(app.agent.chat.session_id(), first_chat);
    let tree = update(&mut app);
    assert!(tree.nodes.len() < 120);
    assert!(visible(&tree, "Saved message 9999"));
    assert!(visible(&tree, "Original draft"));
    let bar = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::ScrollBar)
        .unwrap()
        .0;
    request(&mut app, bar, Action::Decrement, None);
    assert!(app.agent.chat.scroll > 0.0);
    assert!(!visible(&update(&mut app), "Saved message 9999"));
    let input = app
        .window
        .accessibility
        .actions
        .iter()
        .find_map(|(&id, target)| {
            matches!(target, Target::Chat(_, ChatAction::Draft)).then_some(id)
        })
        .unwrap();
    request(
        &mut app,
        input,
        Action::SetValue,
        Some(ActionData::Value("新草稿".into())),
    );
    assert_eq!(app.focus, Focus::AgentInput);
    assert!(visible(&update(&mut app), "新草稿"));

    for index in 0..9 {
        let file = fixture
            .path()
            .join("project")
            .join(format!("supplementary-notes-for-the-workspace-{index}.md"));
        std::fs::write(&file, "").unwrap();
        app.open_path(&file);
    }
    let overflow = update(&mut app)
        .nodes
        .into_iter()
        .find(|(_, node)| node.label() == Some(t!("agent-ax-tab-list")))
        .unwrap()
        .0;
    request(&mut app, overflow, Action::Click, None);
    let item = update(&mut app)
        .nodes
        .into_iter()
        .find(|(_, node)| {
            node.role() == Role::MenuItem
                && node.label().is_some_and(|label| label.contains("历史回放"))
        })
        .unwrap()
        .0;
    request(&mut app, item, Action::Click, None);
    assert_eq!(app.agent.chat.session_id(), first_chat);
    assert_eq!(app.agent.chat.input.text(), "新草稿");
}

#[test]
fn reader_routes_controls_to_their_pane_and_ignores_a_closed_chat() {
    let fixture = tempfile::tempdir().unwrap();
    let mut app = open(fixture.path());
    let left = app.editor.panes.focused;
    assert!(app.run_action(crate::keymap::Action::SplitRight));
    let right = app.editor.panes.focused;
    assert_ne!(left, right);
    app.new_agent_editor_chat();
    let right_doc = app.editor.active().unwrap().id;
    let right_chat = app.agent.chat.session_id().to_owned();
    app.agent.chat.messages.push(Message {
        role: MessageRole::Assistant,
        text: "```rust\nright_pane();\n```".into(),
    });
    app.focus_pane(left);
    assert_ne!(app.agent.chat.session_id(), right_chat);
    app.agent.chat.messages.push(Message {
        role: MessageRole::Assistant,
        text: "```rust\nleft_pane();\n```".into(),
    });
    app.window
        .accessibility
        .state
        .store(INITIAL, Ordering::Relaxed);
    let tree = update(&mut app);
    assert!(visible(&tree, "right_pane();"));
    assert!(visible(&tree, "left_pane();"));
    let right_code = app
        .window
        .accessibility
        .actions
        .iter()
        .find_map(|(&id, target)| {
            matches!(
                target,
                Target::Chat(chat, ChatAction::History { action: HistoryAction::ToggleCode(..), .. })
                    if chat.pane == right && chat.session.as_ref() == right_chat
            )
            .then_some(id)
        })
        .unwrap();
    request(&mut app, right_code, Action::Click, None);
    assert_eq!(app.editor.panes.focused, right);
    assert_eq!(app.agent.chat.session_id(), right_chat);
    let tree = update(&mut app);
    assert_eq!(tree.focus, right_code);
    assert!(!visible(&tree, "right_pane();"));
    assert!(visible(&tree, "left_pane();"));

    app.close_tabs(vec![right_doc]);
    request(&mut app, right_code, Action::Click, None);
    assert_ne!(app.agent.chat.session_id(), right_chat);
    let tree = update(&mut app);
    assert!(visible(&tree, "left_pane();"));
    assert!(!tree.nodes.iter().any(|(id, _)| *id == right_code));
}
