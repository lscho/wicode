use super::*;
use crate::app::App;
use crate::app::agent::{Activity, AgentEvent};
use crate::app::snapshot::{blank_app, paint, shoot_if_asked};
use crate::keymap::Action;
use crate::layout::agent::HistoryAction;
use winc_editor::ai::ToolCall;
use winc_typeset::Item;

fn position(app: &App) -> (usize, usize, usize) {
    let s = app.agent.chat.layout.search.as_ref().unwrap();
    (s.position, s.total(), s.active.unwrap().row)
}

fn marked(app: &App, row: usize, block: usize) -> (f32, f32) {
    app.agent.chat.layout.rows[&row].sections[block]
        .items
        .iter()
        .find_map(|item| {
            if let Item::Fill { rect, color, .. } = item
                && *color == app.palette.search_current
            {
                Some((rect.x, rect.y))
            } else {
                None
            }
        })
        .expect("the selected occurrence must have its own highlight")
}

#[test]
fn find_steps_between_occurrences_in_the_same_rendered_paragraph_and_beyond_a_log_preview() {
    let mut app = blank_app(true);
    app.toggle_agent();
    app.terminal.width = 345.0;
    app.relayout();
    let log = format!(
        "错误 令牌 · 初次失败\n{}错误 令牌 · 第二次，错误 令牌 · 第三次\nexit 1",
        "checking module\n".repeat(650)
    );
    app.agent.chat.messages = vec![
        Message {
            role: Role::Assistant,
            text: "错误 **令牌**，以及另一个 错误 令牌。".into(),
        },
        Message {
            role: Role::Tool(Activity {
                call: ToolCall {
                    id: "build".into(),
                    name: "run_command".into(),
                    arguments: r#"{"command":"cargo test"}"#.into(),
                },
                status: ToolStatus::Failed,
                expanded: false,
                history: Default::default(),
            }),
            text: log.clone().into(),
        },
    ];
    app.agent
        .chat
        .folded_code
        .insert(1, [0, 1].into_iter().collect());
    app.agent.chat.input.set_text("保留这条草稿");
    assert!(app.agent_local_command("/find 错误 令牌"));
    paint(&mut app);
    assert_eq!(position(&app), (1, 5, 0));
    let first = marked(&app, 0, 0);
    assert!(app.run_action(Action::FindNext));
    paint(&mut app);
    assert_eq!(position(&app), (2, 5, 0));
    assert_ne!(first, marked(&app, 0, 0));
    let arrow = app
        .hits
        .agent
        .history
        .iter()
        .position(|(_, a)| matches!(a, HistoryAction::NextMatch))
        .unwrap();
    app.activate_agent_history(arrow);
    paint(&mut app);
    assert_eq!(position(&app), (3, 5, 1));
    let output = &app.agent.chat.layout.rows[&1].sections[1];
    assert!(output.text.contains("初次失败") && !output.text.contains("第三次"));
    assert_eq!(output.codes[0].1.text.as_ref(), log);
    assert_eq!(
        app.agent.chat.folded_code[&1]
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [0]
    );
    assert!(app.run_action(Action::FindNext));
    paint(&mut app);
    assert_eq!(position(&app), (4, 5, 1));
    let second = marked(&app, 1, 1);
    let output = &app.agent.chat.layout.rows[&1].sections[1].text;
    assert!(output.contains("第二次") && !output.contains("初次失败"));
    assert!(app.run_action(Action::FindNext));
    paint(&mut app);
    assert_eq!(position(&app), (5, 5, 1));
    assert_ne!(second, marked(&app, 1, 1));
    shoot_if_asked(&mut app, "agent-history-occurrences");
    app.agent
        .chat
        .update(AgentEvent::Delta("又有一处 错误 令牌".into()));
    paint(&mut app);
    assert_eq!(position(&app), (5, 6, 1));
    assert!(app.run_action(Action::FindNext));
    assert_eq!(position(&app), (6, 6, 2));
    assert!(app.run_action(Action::FindNext));
    assert_eq!(position(&app), (1, 6, 0));
    assert!(app.run_action(Action::FindPrevious));
    assert_eq!(position(&app), (6, 6, 2));
    assert_eq!(app.agent.chat.input.text(), "保留这条草稿");
}

#[test]
fn hidden_link_destinations_and_tool_names_reveal_the_exact_matching_text() {
    let mut app = blank_app(false);
    app.toggle_agent();
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: "[指南](docs/guide.md) 和 [示例](examples/guide.md)".into(),
    });
    assert!(app.agent_local_command("/find guide.md"));
    paint(&mut app);
    assert_eq!(position(&app), (1, 2, 0));
    let first = marked(&app, 0, 1);
    app.step_agent_match(false);
    paint(&mut app);
    assert_ne!(first, marked(&app, 0, 1));
    app.agent.chat.messages.push(Message {
        role: Role::Tool(Activity {
            call: ToolCall {
                id: "tool".into(),
                name: "read_file".into(),
                arguments: "{}".into(),
            },
            status: ToolStatus::Done,
            expanded: false,
            history: Default::default(),
        }),
        text: "hello".into(),
    });
    assert!(app.agent_local_command("/find read_file"));
    paint(&mut app);
    assert_eq!(position(&app), (1, 1, 1));
    let section = app.agent.chat.layout.rows[&1].sections.last().unwrap();
    assert_eq!(section.text, "read_file");
    marked(&app, 1, 2);
}
