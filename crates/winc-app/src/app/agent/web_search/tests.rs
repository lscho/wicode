use super::*;
use crate::app::snapshot::{blank_app, paint, shoot_if_asked};
use crate::layout::agent::HistoryAction;

#[test]
fn search_sources_stay_clickable_while_the_tool_details_are_folded() {
    let response = Json::parse(
        r#"{
          "structuredContent": {"results": [
            {"url":"https://docs.example.test/guide#cache", "title":"项目缓存指南", "snippet":"A local cache with a 60-minute expiration."},
            {"url":"https://docs.example.test/guide#cache", "title":"Duplicate"},
            {"url":"https://guest@docs.example.test/private", "title":"Embedded credentials"},
            {"url":"file:///unrelated/project", "title":"Local path"}
          ]},
          "content": [
            {"type":"text","text":"{\"results\":[{\"url\":\"https://docs.example.test/api#ttl\",\"title\":\"TTL 接口\"}]}"},
            {"type":"resource_link","uri":"https://docs.example.test/limits","name":"检索限制"}
          ]
        }"#,
    )
    .unwrap();
    let (status, output) = results(&response);
    assert_eq!(status, ToolStatus::Done);
    let links = sources(&output);
    assert_eq!(links.len(), 3);
    assert!(!output.contains("Embedded credentials"));

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let state_path = root.join("state.json");
    let open = || {
        let mut app = blank_app(true);
        app.store.state_path = Some(state_path.clone());
        app.open_folder_now(&root);
        app.show_agent_tab();
        app.terminal.width = 330.0;
        app
    };
    let mut app = open();
    let chat = &mut app.agent.chat;
    chat.messages.push(Message {
        role: Role::User,
        text: "/web 项目的缓存多久失效".into(),
    });
    chat.update(AgentEvent::McpStarted(
        ai::ToolCall {
            id: "retrieval".into(),
            name: TOOL.into(),
            arguments: r#"{"query":"项目的缓存多久失效"}"#.into(),
        },
        mcp::ToolLabel {
            server: "project-docs".into(),
            name: "search".into(),
        },
    ));
    chat.update(AgentEvent::Result {
        id: "retrieval".into(),
        status,
        wire: ChatMessage::new("assistant", ""),
        output,
    });
    chat.update(AgentEvent::Sources(links));
    chat.update(AgentEvent::FinalAnswer(ChatMessage::new(
        "assistant",
        "项目缓存会在 **60 分钟**后失效。可以在 TTL 接口调整这一时限。",
    )));
    chat.save(true).unwrap();
    let session = chat.session_id().to_owned();
    drop(app);

    let mut app = open();
    assert_eq!(app.agent.chat.session_id(), session);
    paint(&mut app);
    assert!(matches!(&app.agent.chat.messages[1].role, Role::Tool(tool) if !tool.expanded));
    assert!(
        app.hits
            .agent
            .history
            .iter()
            .any(|(_, action)| matches!(action, HistoryAction::Toggle(1)))
    );
    assert!(app.hits.agent.history.iter().any(|(_, action)| {
        matches!(action, HistoryAction::Link(url) if url.as_ref() == "https://docs.example.test/guide#cache")
    }));
    shoot_if_asked(&mut app, "agent-web-search-sources");
}
