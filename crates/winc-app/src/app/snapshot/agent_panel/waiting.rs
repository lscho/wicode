use super::*;
use crate::app::agent::{AgentEvent, ToolStatus};
use crate::layout::agent::HistoryAction;
use winc_editor::ai::{ChatMessage, ToolCall};
use winc_i18n::t;

#[test]
fn waiting_indicator_follows_the_visible_turn_through_tools_and_streaming() {
    let fixture = tempfile::tempdir().unwrap();
    let project = fixture.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let mut app = blank_app(true);
    app.store.state_path = Some(fixture.path().join("state.json"));
    app.config.ui_animations = Some(true);
    app.open_folder_now(&project);
    app.new_agent_editor_chat();
    let original = app.editor.active().unwrap().id;
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "看一下项目的目录结构。".into(),
    });
    let (turn, _) = app.agent.chat.begin();
    paint(&mut app);
    assert!(app.hits.agent.waiting.is_some());
    assert!(app.frame.agent_waiting_pulse);
    assert_eq!(app.agent.chat.messages.len(), 1);

    for delta in [" ", "<thin", "k>hidden", "</think>\n<to"] {
        app.agent_update(turn, AgentEvent::Delta(delta.into()));
        paint(&mut app);
        assert!(app.hits.agent.waiting.is_some(), "delta {delta:?}");
        assert_eq!(app.agent.chat.layout.rows[&1].height, 0.0);
    }

    let calls = ["root", "src"].map(|id| ToolCall {
        id: id.into(),
        name: "list_files".into(),
        arguments: format!(r#"{{"path":"{id}"}}"#),
    });
    app.agent_update(
        turn,
        AgentEvent::Answer(ChatMessage::assistant_calls("", calls.to_vec())),
    );
    for call in &calls {
        app.agent_update(turn, AgentEvent::Started(call.clone()));
    }
    for call in calls {
        paint(&mut app);
        assert!(app.hits.agent.waiting.is_none());
        assert!(!app.frame.agent_waiting_pulse);
        app.agent_update(
            turn,
            AgentEvent::Result {
                status: ToolStatus::Done,
                wire: ChatMessage::tool_result(&call.id, "main.rs"),
                id: call.id,
                output: "main.rs".into(),
            },
        );
    }
    shoot_if_asked(&mut app, "agent-waiting-after-folded-tools");
    assert!(app.frame.agent_progress_wake.is_some());
    app.agent.chat.advance_progress(11);
    let status = app.agent.chat.waiting_status().unwrap();
    assert_eq!(status.elapsed, 10);
    assert_eq!(status.message, t!("agent-progress-after-list"));
    shoot_if_asked(&mut app, "agent-progress-directory");
    app.agent_update(
        turn,
        AgentEvent::ModelActivity(winc_editor::ai::ModelActivity::PreparingEdit),
    );
    app.agent.chat.advance_progress(10);
    let status = app.agent.chat.waiting_status().unwrap();
    assert_eq!(status.elapsed, 20);
    assert_eq!(status.message, t!("agent-progress-prepare-edit"));
    shoot_if_asked(&mut app, "agent-progress-edit");
    let group = app
        .hits
        .agent
        .history
        .iter()
        .find(|(_, action)| matches!(action, HistoryAction::ToggleGroup(1)))
        .unwrap()
        .0;
    assert!(app.hits.agent.waiting.unwrap().y >= group.bottom());
    assert_eq!(app.agent.chat.messages.len(), 3);

    app.new_agent_editor_chat();
    paint(&mut app);
    assert!(app.hits.agent.waiting.is_none());
    assert!(!app.frame.agent_waiting_pulse);
    let tab = app
        .hits
        .tabs
        .iter()
        .find(|hit| app.editor.documents[hit.index].id == original)
        .unwrap()
        .tab;
    click(&mut app, (tab.x + 15.0, tab.y + tab.h / 2.0));
    paint(&mut app);
    assert!(app.hits.agent.waiting.is_some());

    app.agent_update(turn, AgentEvent::ModelRetry("HTTP 503".into()));
    paint(&mut app);
    assert!(app.hits.agent.waiting.is_none());
    assert!(!app.frame.agent_waiting_pulse);

    app.agent_update(turn, AgentEvent::Delta("<!-- hidden -->\n\n".into()));
    paint(&mut app);
    assert!(app.hits.agent.waiting.is_some());
    app.agent_update(turn, AgentEvent::Delta("项目入口在".into()));
    paint(&mut app);
    assert!(app.hits.agent.waiting.is_none());
    assert!(app.agent.chat.layout.rows[&3].height > 0.0);
    app.agent_update(
        turn,
        AgentEvent::FinalAnswer(ChatMessage::new("assistant", "项目入口在 `src/main.rs`。")),
    );
    paint(&mut app);
    assert!(app.hits.agent.waiting.is_none());
    app.agent_update(turn, AgentEvent::Done);

    let (turn, _) = app.agent.chat.begin();
    app.agent_update(turn, AgentEvent::Failed("Connection closed".into()));
    paint(&mut app);
    assert!(app.hits.agent.waiting.is_none());
    app.agent_update(turn, AgentEvent::Done);
}

#[test]
fn waiting_indicator_respects_motion_settings_and_preserves_history_scroll() {
    let mut app = blank_app(false);
    app.toggle_agent();
    app.terminal.width = 330.0;
    app.agent.chat.messages = (0..30)
        .map(|i| Message {
            role: Role::User,
            text: format!("Earlier question {i}").into(),
        })
        .collect();
    let (turn, cancel) = app.agent.chat.begin();
    app.config.ui_animations = Some(false);
    paint(&mut app);
    assert!(app.hits.agent.waiting.is_some());
    assert!(!app.frame.agent_waiting_pulse);

    let first = app.frame.agent_progress_wake.unwrap();
    app.agent.chat.advance_progress(10);
    paint(&mut app);
    assert!(app.frame.agent_progress_wake.is_some());
    assert!(app.agent.chat.waiting_status().unwrap().elapsed >= 10);
    app.frame.agent_progress_wake = Some(first - std::time::Duration::from_secs(11));
    app.tick();
    assert!(app.frame.agent_progress_wake.is_none());
    app.config.ui_animations = Some(true);
    app.agent.chat.scroll = 200.0;
    paint(&mut app);
    assert!(app.hits.agent.waiting.is_none());
    assert!(!app.frame.agent_waiting_pulse);
    assert!(app.frame.agent_progress_wake.is_none());
    let top = app.agent.chat.scroll_max - app.agent.chat.scroll;
    app.stop_agent();
    paint(&mut app);
    assert!(cancel.is_cancelled());
    assert!((app.agent.chat.scroll_max - app.agent.chat.scroll - top).abs() < 0.01);

    app.agent.chat.scroll = 0.0;
    app.agent_update(turn, AgentEvent::Delta("Ignored after stop".into()));
    paint(&mut app);
    assert!(app.hits.agent.waiting.is_none());
    assert!(!app.frame.agent_waiting_pulse);
    assert_eq!(app.agent.chat.messages.len(), 30);
    app.agent_update(turn, AgentEvent::Done);
}
