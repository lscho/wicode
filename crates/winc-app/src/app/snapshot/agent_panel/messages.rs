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

#[test]
fn context_window_popup_tracks_the_project_provider_in_both_chat_views() {
    use winc_config::{AiProtocol, AiProvider, ContextWindowSource};
    const MODEL: &str = "workbuddy/deepseek-v4.1-flash";
    for tab in [true, false] {
        let fixture = tempfile::tempdir().unwrap();
        let project = fixture.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let mut app = blank_app(tab);
        app.store.state_path = Some(fixture.path().join("state.json"));
        app.open_folder_now(&project);
        let mut first = AiProvider::new(
            "WorkBuddy".into(),
            AiProtocol::ChatCompletions,
            "https://fixture.example/v1".into(),
        );
        first.select_model(Some(MODEL.to_owned()));
        let mut second = first.clone();
        second.name = "WorkBuddy · Team".into();
        second.reported_windows.insert(MODEL.to_owned(), 128_000);
        app.config.ai_providers = vec![first, second];
        if tab {
            app.new_agent_editor_chat();
        } else {
            app.toggle_agent();
            app.terminal.width = 330.0;
            app.select_project_ai_provider(2);
            app.relayout();
        }
        for _ in 0..6 {
            app.agent.chat.messages.extend([
                Message {
                    role: Role::User,
                    text: "帮我检查当前会话的上下文。".into(),
                },
                Message {
                    role: Role::Assistant,
                    text: "可以点击输入框下方的百分比查看用量。".into(),
                },
            ]);
        }
        app.agent.chat.usage = Some(29_100);
        paint(&mut app);
        let button = app
            .hits
            .agent
            .pickers
            .iter()
            .find(|(_, kind)| *kind == AgentMenuKind::Context)
            .unwrap()
            .0;
        click(
            &mut app,
            (button.x + button.w / 2.0, button.y + button.h / 2.0),
        );
        let (name, source, tokens, shot) = if tab {
            (
                "WorkBuddy",
                ContextWindowSource::Model,
                1_000_000,
                "agent-context-model",
            )
        } else {
            (
                "WorkBuddy · Team",
                ContextWindowSource::Provider,
                128_000,
                "agent-context-provider",
            )
        };
        shoot_if_asked(&mut app, shot);
        assert_eq!(app.agent.menu.unwrap().kind, AgentMenuKind::Context);
        let area = app.hits.agent.popup.unwrap();
        assert!(area.w > 270.0 && area.bottom() < button.y);
        assert!(app.hits.agent.menu.is_empty());
        assert_eq!(app.agent_provider_name(), Some(name));
        let usage = app.agent_context();
        assert_eq!(usage.messages, 12);
        assert_eq!(usage.tokens, 29_100);
        assert_eq!(usage.limit, tokens);
        assert_eq!(usage.source, Some(source));
        app.agent_local_command("/context 32768");
        paint(&mut app);
        assert_eq!(
            app.agent_context().source,
            Some(ContextWindowSource::Manual)
        );
        app.agent_local_command("/context auto");
        assert_eq!(app.agent_context().source, Some(source));
        assert_eq!(app.agent_context().limit, tokens);
    }
}
