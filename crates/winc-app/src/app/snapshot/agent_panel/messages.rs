use super::*;
use crate::app::agent::{Activity, ToolStatus};
use crate::layout::agent::{HistoryAction, PAD, column};
use winc_editor::ai::ToolCall;
use winit::keyboard::{Key, NamedKey};

fn listing(id: &str) -> Message {
    Message {
        role: Role::Tool(Activity {
            call: ToolCall {
                id: id.into(),
                name: "list_files".into(),
                arguments: format!(r#"{{"path":"{id}"}}"#),
            },
            status: ToolStatus::Done,
            expanded: false,
            history: Default::default(),
        }),
        text: "index.html".into(),
    }
}

#[test]
fn prompts_align_right_and_responses_keep_the_full_column_in_both_chat_views() {
    for tab in [true, false] {
        let fixture = tempfile::tempdir().unwrap();
        let project = fixture.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let mut app = blank_app(tab);
        app.store.state_path = Some(fixture.path().join("state.json"));
        app.open_folder_now(&project);
        if tab {
            app.new_agent_editor_chat();
        } else {
            app.toggle_agent();
            app.terminal.width = 330.0;
            app.relayout();
        }
        let prompt = "请根据 [设计说明](https://example.org/design) 帮我整理项目入口，说明页面、组件和样式分别放在哪里，并列出可以复用的文件。如果页面使用了通用组件，也请标注组件名称和引用位置。";
        let reply = "页面在 `src/pages`，公共组件在 `src/components`。";
        app.agent.chat.messages = vec![
            Message {
                role: Role::User,
                text: "你好".into(),
            },
            listing("."),
            listing("src"),
            Message {
                role: Role::Assistant,
                text: "你好！项目入口是 `index.html`。\n\n需要我帮你梳理目录结构吗？".into(),
            },
            Message {
                role: Role::User,
                text: prompt.into(),
            },
            Message {
                role: Role::Assistant,
                text: reply.into(),
            },
        ];
        paint(&mut app);
        let (left, width) = column(app.hits.agent.list);
        let rows = &app.agent.chat.layout.rows;
        assert!(rows[&0].inset > width * 0.7);
        assert!(rows[&4].inset > 0.0 && rows[&4].inset < rows[&0].inset);
        assert!(
            rows[&4].height > rows[&0].height,
            "tab={tab} height {:?} width {:?}",
            [rows[&4].height, rows[&0].height],
            width
        );
        assert_eq!(rows[&3].inset, 0.0);
        assert_eq!(rows[&5].inset, 0.0);
        assert_eq!(rows[&3].sections[0].y, 0.0);
        for i in [0, 4] {
            let row = &rows[&i];
            for item in row.sections.iter().flat_map(|s| &s.items) {
                assert!(row.inset + PAD + item.span_x().1 <= width + 1.0);
            }
        }
        let hits = &app.hits.agent.history;
        assert!(
            hits.iter()
                .any(|(r, a)| matches!(a, HistoryAction::ToggleGroup(1)) && r.x == left)
        );
        assert!(hits.iter().any(
            |(r, a)| matches!(a, HistoryAction::Link(url) if url.ends_with("/design"))
                && r.x >= left + rows[&4].inset
        ));
        let rect = |index| {
            hits.iter()
                .find_map(|(r, a)| {
                    matches!(a, HistoryAction::CopyMessage(n) if *n == index).then_some(*r)
                })
                .unwrap()
        };
        let prompt_copy = rect(0);
        assert!((prompt_copy.right() - (left + width)).abs() < 1.0);
        assert!(rect(5).right() < left + width / 2.0);
        let height = rows[&0].height;
        app.on_mouse_move(left + width / 2.0, app.hits.agent.list.y + 1.0);
        shoot_if_asked(
            &mut app,
            if tab {
                "messages-tab-dark"
            } else {
                "messages-sidebar-light"
            },
        );
        app.on_mouse_move(prompt_copy.x + 10.0, prompt_copy.y + 10.0);
        paint(&mut app);
        assert_eq!(height, app.agent.chat.layout.rows[&0].height);
        click(&mut app, (prompt_copy.x + 10.0, prompt_copy.y + 10.0));
        assert_eq!(app.clipboard_text().as_deref(), Some("你好"));
        assert!(app.focus_agent_history(true, false));
        app.on_key_agent_history(&Key::Named(NamedKey::Enter));
        assert_eq!(app.clipboard_text().as_deref(), Some(reply));
    }
}
