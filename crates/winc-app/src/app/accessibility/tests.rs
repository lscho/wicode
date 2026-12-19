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
fn a_reader_configures_the_project_channel_and_search_tool_without_exposing_the_key() {
    use crate::layout::{Setting, SettingsPage};
    use winc_config::{AiProtocol, AiProvider};
    let fixture = tempfile::tempdir().unwrap();
    let mut app = open(fixture.path());
    app.store.config_path = Some(fixture.path().join("config.json"));
    let mut provider = AiProvider::new(
        "Project fixture".into(),
        AiProtocol::ChatCompletions,
        "https://example.test/v1".into(),
    );
    let private_value = "key value used only in this fixture";
    provider.api_key = Some(private_value.into());
    provider.models = vec!["text-model".into()];
    provider.model = Some("text-model".into());
    app.config.ai_providers = vec![provider];
    app.open_settings();
    app.settings.motion = None;
    app.window
        .accessibility
        .state
        .store(INITIAL, Ordering::Relaxed);

    let page = update(&mut app);
    let ai = page
        .nodes
        .iter()
        .find_map(|(id, node)| {
            (node.role() == Role::Tab && node.label() == Some(SettingsPage::Ai.title()))
                .then_some(*id)
        })
        .unwrap();
    request(&mut app, ai, Action::Click, None);
    let selected = update(&mut app);
    assert!(!visible(&selected, Setting::AiApiKey.label()));
    assert!(!visible(&selected, private_value));
    let channel = selected
        .nodes
        .iter()
        .find_map(|(id, node)| {
            (node.label() == Some(Setting::AiProjectProvider.label())).then_some(*id)
        })
        .unwrap();
    request(&mut app, channel, Action::Click, None);
    let menu = update(&mut app);
    let provider = menu
        .nodes
        .iter()
        .find_map(|(id, node)| {
            (node.role() == Role::MenuItem && node.label() == Some("Project fixture"))
                .then_some(*id)
        })
        .unwrap();
    request(&mut app, provider, Action::Click, None);
    assert_eq!(app.agent_model(), Some("text-model"));
    let overview = update(&mut app);
    let provider_row = overview
        .nodes
        .iter()
        .find_map(|(id, node)| {
            (node.role() == Role::Button && node.label() == Some("Project fixture")).then_some(*id)
        })
        .unwrap();
    request(&mut app, provider_row, Action::Click, None);
    let settings = update(&mut app);
    assert!(visible(&settings, Setting::AiApiKey.label()));
    assert!(!visible(&settings, private_value));
    let search = settings
        .nodes
        .iter()
        .find_map(|(id, node)| (node.role() == Role::SearchInput).then_some(*id))
        .unwrap();
    request(
        &mut app,
        search,
        Action::SetValue,
        Some(ActionData::Value(Setting::AiWebSearch.label().into())),
    );
    let settings = update(&mut app);
    let web = settings
        .nodes
        .iter()
        .find_map(|(id, node)| {
            (node.role() == Role::TextInput && node.label() == Some(Setting::AiWebSearch.label()))
                .then_some(*id)
        })
        .unwrap();
    request(
        &mut app,
        web,
        Action::SetValue,
        Some(ActionData::Value("docs/search".into())),
    );
    assert_eq!(app.config.ai_web_search.as_deref(), Some("docs/search"));
    assert!(visible(&update(&mut app), "docs/search"));

    app.close_settings();
    request(
        &mut app,
        web,
        Action::SetValue,
        Some(ActionData::Value("other/search".into())),
    );
    assert_eq!(app.config.ai_web_search.as_deref(), Some("docs/search"));
}

#[test]
fn the_reader_can_choose_an_approval_mode_from_the_composer() {
    use crate::app::agent::AgentPermission;
    let fixture = tempfile::tempdir().unwrap();
    let mut app = open(fixture.path());
    app.window
        .accessibility
        .state
        .store(INITIAL, Ordering::Relaxed);
    let tree = update(&mut app);
    let picker = tree
        .nodes
        .iter()
        .find_map(|(id, node)| {
            (node.role() == Role::Button && node.value() == Some(AgentPermission::Default.label()))
                .then_some(*id)
        })
        .unwrap();
    request(&mut app, picker, Action::Expand, None);
    let menu = update(&mut app);
    let options = menu
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::MenuItem)
        .count();
    assert_eq!(options, AgentPermission::MODES.len());
    let choice = menu
        .nodes
        .iter()
        .find_map(|(id, node)| {
            (node.role() == Role::MenuItem
                && node.label() == Some(AgentPermission::AutoReview.label()))
            .then_some(*id)
        })
        .unwrap();
    request(&mut app, choice, Action::Click, None);
    assert_eq!(app.agent_permission().unwrap(), AgentPermission::AutoReview);
    request(&mut app, choice, Action::Click, None);
    assert!(app.agent.menu.is_none());
}

#[test]
fn the_reader_can_page_through_read_only_code_and_inspect_both_sides_of_a_diff() {
    use winc_editor::diff_view::{DiffSide, DiffView};
    let fixture = tempfile::tempdir().unwrap();
    let mut app = open(fixture.path());
    app.window
        .accessibility
        .state
        .store(INITIAL, Ordering::Relaxed);
    let mut text = String::new();
    for i in 0..600 {
        use std::fmt::Write as _;
        writeln!(&mut text, "Saved patch line {i:04}").unwrap();
    }
    let output = app.editor.show_output("Saved patch", &text);
    app.editor.documents[output].set_language("patch.diff");
    app.focus = Focus::Editor;
    app.relayout();
    let tree = update(&mut app);
    let node = tree.focus;
    assert!(visible(&tree, "Saved patch line 0000"));
    assert!(!visible(&tree, "Saved patch line 0599"));
    request(&mut app, node, Action::ScrollDown, None);
    let tree = update(&mut app);
    assert_eq!(tree.focus, node);
    assert!(!visible(&tree, "Saved patch line 0000"));

    let language = winc_syntax::detect("main.rs");
    app.show_compare(
        "Reviewed changes",
        DiffView::new(
            DiffSide::new("Saved original", "let state = 1;", None, language),
            DiffSide::new("Reviewed revision", "let state = 2;", None, language),
        ),
    );
    let tree = update(&mut app);
    assert!(visible(&tree, "let state = 1;") && visible(&tree, "let state = 2;"));
    assert!(
        tree.nodes
            .iter()
            .any(|(_, node)| node.role() == Role::Tab && node.label() == Some("Reviewed changes"))
    );
    request(&mut app, node, Action::ScrollDown, None);
    assert_eq!(update(&mut app).focus, tree.focus);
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

#[test]
fn context_window_reader_announces_the_active_provider_and_limit_source() {
    use winc_config::{AiProtocol, AiProvider};
    let dir = tempfile::tempdir().unwrap();
    let mut app = open(dir.path());
    let mut provider = AiProvider::new(
        "Workspace gateway".into(),
        AiProtocol::ChatCompletions,
        "https://example.test/v1".into(),
    );
    provider.api_key = Some("private-fixture".into());
    provider.models = vec!["workbuddy/deepseek-v4.1-flash".into(), "custom".into()];
    provider.model = Some(provider.models[0].clone());
    app.config.ai_providers = vec![provider];
    app.agent.chat.usage = Some(29_100);
    app.window
        .accessibility
        .state
        .store(INITIAL, Ordering::Relaxed);
    let tree = update(&mut app);
    let (button, node) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Button && node.label() == Some(t!("agent-context")))
        .unwrap();
    assert_eq!(node.value(), Some("3%"));
    request(&mut app, *button, Action::Expand, None);
    let expanded = update(&mut app);
    for label in ["Workspace gateway", "1M", t!("agent-context-spec"), "29k"] {
        assert!(visible(&expanded, label), "{label}");
    }
    assert!(!visible(&expanded, "private-fixture"));
    assert!(!visible(&expanded, "example.test"));
    app.agent_local_command("/context 128000");
    let manual = update(&mut app);
    assert!(visible(&manual, t!("agent-context-manual")));
    assert!(visible(&manual, "23%"));
    app.set_agent_model("custom".into());
    app.toggle_agent_menu(AgentMenuKind::Context);
    let fallback = update(&mut app);
    assert!(visible(&fallback, t!("agent-context-input-budget")));
    assert!(visible(&fallback, t!("agent-context-unknown")));
    assert!(visible(&fallback, "48k"));
}
