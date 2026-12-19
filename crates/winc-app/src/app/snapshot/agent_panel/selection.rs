use super::*;
use crate::app::Focus;
use crate::keymap::Action;
use crate::layout::agent::{GAP, PAD, column};
use winc_typeset::Item;
use winit::event::MouseButton;

fn at(app: &App, row: usize, block: usize, needle: &str, after: bool) -> (f32, f32) {
    let chat = &app.agent.chat;
    let list = app.hits.agent.list;
    let section = &chat.layout.rows[&row].sections[block];
    let found = section.text.find(needle).unwrap();
    let offset =
        section.text[..found].chars().count() + if after { needle.chars().count() } else { 0 };
    let origin =
        list.y + GAP + chat.layout.offsets[row] + section.y - (chat.scroll_max - chat.scroll);
    for item in &section.items {
        if let Item::Text {
            x,
            baseline,
            font,
            span: Some(span),
            ..
        } = item
            && (span.start..=span.start + span.advances.len()).contains(&offset)
        {
            let left = column(list).0
                + chat.layout.rows[&row].inset
                + PAD
                + x
                + span.advances[..offset - span.start].iter().sum::<f32>();
            return (left, origin + baseline - font.size * 0.35);
        }
    }
    panic!("Missing text hit for {needle}");
}

#[test]
fn dragging_from_a_right_aligned_prompt_to_a_left_aligned_reply_preserves_the_selection() {
    let mut app = blank_app(true);
    app.toggle_agent();
    app.terminal.width = 330.0;
    app.relayout();
    app.agent.chat.messages = vec![
        Message {
            role: Role::User,
            text: "帮我看看入口".into(),
        },
        Message {
            role: Role::Assistant,
            text: "入口在 `main.rs` 文件中。".into(),
        },
    ];
    for reverse in [false, true] {
        paint(&mut app);
        let start = at(&app, 0, 0, "看看", false);
        let end = at(&app, 1, 0, "main.rs", true);
        assert!(start.0 > end.0);
        let (from, to) = if reverse { (end, start) } else { (start, end) };
        app.on_mouse_move(from.0, from.1);
        app.on_mouse_down(MouseButton::Left);
        app.on_mouse_move(to.0, to.1);
        app.on_mouse_up(MouseButton::Left);
        assert!(app.run_action(Action::Copy));
        assert_eq!(
            app.clipboard_text().as_deref(),
            Some("看看入口\n入口在 main.rs")
        );
    }
}

#[test]
fn dragging_between_styled_messages_copies_rendered_unicode_and_code_in_both_directions() {
    let dir = sample_folder("agent-history-drag");
    let mut app = app_with(&dir, false);
    app.toggle_agent();
    app.terminal.width = 300.0;
    app.agent.chat.input.set_text("保留输入草稿");
    app.agent.chat.messages = vec![
        Message {
            role: Role::Assistant,
            text: "### 说明\n\n这里开始 **选中中文** 与 `inline`。".into(),
        },
        Message {
            role: Role::Assistant,
            text: "```rust\nfn run() {\n    build();\n}\n```".into(),
        },
    ];
    for reverse in [false, true] {
        paint(&mut app);
        let start = at(&app, 0, 1, "选中中文", false);
        let end = at(&app, 1, 0, "build();", true);
        let (from, to) = if reverse { (end, start) } else { (start, end) };
        app.on_mouse_move(from.0, from.1);
        app.on_mouse_down(MouseButton::Left);
        app.on_mouse_move(to.0, to.1);
        app.on_mouse_up(MouseButton::Left);
        assert_eq!(app.focus, Focus::AgentHistory);
        let text = "选中中文 与 inline。\nfn run() {\n    build();";
        assert_eq!(app.clipboard.primary.as_deref(), Some(text));
        assert!(app.run_action(Action::Copy));
        assert_eq!(app.clipboard_text().as_deref(), Some(text));
        assert_eq!(app.agent.chat.input.text(), "保留输入草稿");
    }
    shoot_if_asked(&mut app, "agent-text-selection");
    app.run_action(Action::Cut);
    assert_eq!(app.agent.chat.messages.len(), 2);
    app.on_key_agent_history(&winit::keyboard::Key::Named(
        winit::keyboard::NamedKey::Escape,
    ));
    assert_eq!(app.focus, Focus::AgentInput);
    assert!(app.agent.chat.layout.selection.is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn selecting_all_copies_offscreen_rows_without_retaining_their_layout_or_hidden_tool_logs() {
    use crate::app::agent::{Activity, ToolStatus};
    let dir = sample_folder("agent-history-copy-all");
    let mut app = app_with(&dir, true);
    app.toggle_agent();
    for i in 0..180 {
        app.agent.chat.messages.push(Message {
            role: Role::Assistant,
            text: format!("**Row** {i}").into(),
        });
    }
    app.agent.chat.messages.push(Message {
        role: Role::Tool(Activity {
            call: winc_editor::ai::ToolCall {
                id: "hidden".into(),
                name: "read_file".into(),
                arguments: "{}".into(),
            },
            status: ToolStatus::Done,
            expanded: false,
            history: Default::default(),
        }),
        text: "hidden output".into(),
    });
    paint(&mut app);
    let point = at(&app, 179, 0, "Row", false);
    click(&mut app, point);
    assert!(app.run_action(Action::SelectAll));
    assert!(app.run_action(Action::Copy));
    assert!(app.agent.chat.layout.copy_pending.is_some());
    app.set_clipboard("newer copy".into(), false);
    paint(&mut app);
    assert_eq!(app.clipboard_text().as_deref(), Some("newer copy"));
    assert!(app.agent.chat.layout.copy_pending.is_none());
    app.run_action(Action::Copy);
    for _ in 0..180 {
        paint(&mut app);
        if app.agent.chat.layout.copy_pending.is_none() {
            break;
        }
    }
    let expected = (0..180)
        .map(|i| format!("Row {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(app.clipboard_text().as_deref(), Some(expected.as_str()));
    assert!(app.agent.chat.layout.cached_rows() < 100);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn shift_click_clipboard_menu_and_next_match_preserve_the_editor_selection() {
    use crate::keymap::{KeyCode, Mods, Stroke};
    use winit::keyboard::ModifiersState;
    let dir = sample_folder("agent-history-shortcuts");
    let mut app = app_with(&dir.join("short.rs"), false);
    app.select(3, 7); // main
    app.toggle_agent();
    app.agent.chat.input.set_text("draft");
    for text in ["首个结果 **中文**", "第二个结果"] {
        app.agent.chat.messages.push(Message {
            role: Role::Assistant,
            text: text.into(),
        });
    }
    paint(&mut app);
    let start = at(&app, 0, 0, "结果", false);
    let end = at(&app, 0, 0, "中文", true);
    click(&mut app, start);
    app.pointer.modifiers = ModifiersState::SHIFT;
    click(&mut app, end);
    app.pointer.modifiers = ModifiersState::empty();
    let mods = if cfg!(target_os = "macos") {
        Mods::META
    } else {
        Mods::CTRL
    };
    assert!(app.on_shortcut(Stroke {
        mods,
        key: KeyCode::Char('c')
    }));
    assert_eq!(app.clipboard_text().as_deref(), Some("结果 中文"));
    app.toggle_agent_menu(AgentMenuKind::Context);
    paint(&mut app);
    let card = app.hits.agent.popup.unwrap();
    click(&mut app, (card.x + 2.0, card.y + 2.0));
    assert!(app.agent.menu.is_none());
    assert!(app.on_shortcut(Stroke {
        mods,
        key: KeyCode::Char('c')
    }));
    assert_eq!(app.clipboard_text().as_deref(), Some("结果 中文"));
    right_click(&mut app, end);
    assert!(menu_commands(&app).contains(&(MenuCommand::Copy, true)));
    app.run_menu_command(MenuCommand::Copy);
    assert_eq!(app.clipboard_text().as_deref(), Some("结果 中文"));
    app.find_agent_message("结果");
    assert_eq!(
        app.agent
            .chat
            .layout
            .search
            .as_ref()
            .unwrap()
            .active
            .unwrap()
            .row,
        0
    );
    assert!(app.run_action(Action::FindNext));
    assert_eq!(
        app.agent
            .chat
            .layout
            .search
            .as_ref()
            .unwrap()
            .active
            .unwrap()
            .row,
        1
    );
    app.run_action(Action::Cut);
    assert_eq!(app.agent.chat.input.text(), "draft");
    app.focus = Focus::Editor;
    app.run_action(Action::Copy);
    assert_eq!(app.clipboard_text().as_deref(), Some("main"));
    let _ = std::fs::remove_dir_all(dir);
}
