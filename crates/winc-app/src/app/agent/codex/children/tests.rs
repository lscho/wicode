use super::*;
use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
use crate::layout::agent::HistoryAction;
use std::os::unix::fs::PermissionsExt;

const RUNTIME: &str = r#"#!/bin/sh
cd "${0%/*}" || exit 1
while IFS= read -r line; do
    printf '%s\n' "$line" >> requests.jsonl
    case "$line" in
        *'"method":"initialize"'*) printf '%s\n' '{"id":1,"result":{}}' ;;
        *'"method":"thread/start"'*) printf '%s\n' '{"id":2,"result":{"thread":{"id":"parent-thread"}}}' ;;
        *'"method":"model/list"'*) printf '%s\n' '{"id":4,"result":{"data":[]}}' ;;
        *'"method":"turn/start"'*)
            printf '%s\n' '{"id":3,"result":{"turn":{"id":"parent-turn"}}}'
            printf '%s\n' '{"method":"item/started","params":{"threadId":"parent-thread","turnId":"parent-turn","item":{"id":"delegation","type":"collabAgentToolCall","senderThreadId":"parent-thread","receiverThreadIds":[],"status":"inProgress","tool":"spawnAgent"}}}'
            printf '%s\n' '{"method":"item/completed","params":{"threadId":"parent-thread","turnId":"parent-turn","item":{"id":"delegation","type":"collabAgentToolCall","senderThreadId":"parent-thread","receiverThreadIds":["child-thread","unrelated"],"agentsStates":{"child-thread":{"status":"completed","message":"Checked the first module."}},"status":"completed","tool":"spawnAgent"}}}'
            printf '%s\n' '{"method":"item/completed","params":{"threadId":"parent-thread","turnId":"parent-turn","item":{"id":"activity","type":"subAgentActivity","agentThreadId":"child-thread","agentPath":"reviewer","kind":"completed"}}}'
            printf '%s\n' '{"method":"turn/completed","params":{"threadId":"parent-thread","turn":{"id":"parent-turn","status":"completed"}}}' ;;
        *'"method":"thread/read"'*'"threadId":"unrelated"'*)
            printf '%s\n' '{"id":2,"result":{"thread":{"id":"unrelated","parentThreadId":"other-parent"}}}' ;;
        *'"method":"thread/read"'*'"threadId":"child-thread"'*)
            printf '%s\n' '{"id":2,"result":{"thread":{"id":"child-thread","parentThreadId":"parent-thread","agentNickname":"reviewer"}}}' ;;
        *'"method":"thread/turns/list"'*'"threadId":"child-thread"'*)
            printf '%s\n' '{"id":3,"result":{"data":[{"status":"completed","items":[{"type":"userMessage","content":[{"type":"text","text":"Check the first module."}]},{"type":"reasoning","text":"Hidden reasoning"},{"type":"agentMessage","text":"The first module compiles."}]}],"nextCursor":"older"}}' ;;
    esac
done
"#;

#[test]
fn child_preview_opens_from_saved_parent_history_without_resuming_threads() {
    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let runtime = tempfile::tempdir().unwrap();
    let program = runtime.path().join("codex");
    std::fs::write(&program, RUNTIME).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let root = workspace.path().canonicalize().unwrap();
    let open = || {
        let mut app = blank_app(true);
        app.store.state_path = Some(state.path().join("state.json"));
        app.format.formatter = winc_editor::format::Formatter::with_vars(vec![(
            "PATH".into(),
            runtime.path().as_os_str().into(),
        )]);
        app.open_folder_now(&root);
        app.show_agent_tab();
        app.terminal.width = 330.0;
        app
    };
    let mut app = open();
    app.new_codex_chat();
    app.agent.chat.input.set_text("Review the first module.");
    app.submit_agent();
    let session = app.agent.chat.session_id().to_owned();
    let activities = app
        .agent
        .chat
        .messages
        .iter()
        .filter_map(|message| {
            let Role::Tool(t) = &message.role else {
                return None;
            };
            (!t.history.children.is_empty()).then_some(t.call.name.as_str())
        })
        .collect::<Vec<_>>();
    assert_eq!(activities, ["collabAgentToolCall", "subAgentActivity"]);
    drop(app);

    let mut app = open();
    app.open_agent_chat(&session).unwrap();
    paint(&mut app);
    let row = app
        .agent
        .chat
        .messages
        .iter()
        .position(
            |message| matches!(&message.role, Role::Tool(t) if t.call.name == "subAgentActivity"),
        )
        .unwrap();
    let group = app.agent.chat.layout.groups.at(row).unwrap();
    assert!(!group.open);
    activity::toggle_group(&mut app, group.start);
    let rect = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(r, hit)| (hit == &HistoryAction::Toggle(row)).then_some(*r))
        .unwrap();
    click(&mut app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    paint(&mut app);
    let rect = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(r, hit)| {
            matches!(hit, HistoryAction::Link(url) if url.as_ref() == "winc-child:child-thread")
                .then_some(*r)
        })
        .unwrap();
    shoot_if_asked(&mut app, "agent-codex-child");
    click(&mut app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    assert_eq!(app.agent.chat.session_id(), session);
    let doc = app.editor.active().unwrap();
    let text = doc.text().rope().unwrap().to_string();
    assert!(doc.readonly_reason().is_some());
    assert!(
        text.contains("Check the first module.") && text.contains("The first module compiles.")
    );
    assert!(!text.contains("Hidden reasoning"));
    app.open_agent_child("unrelated");
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string(),
        text
    );
    app.open_agent_child("invented");

    let raw = std::fs::read_to_string(runtime.path().join("requests.jsonl")).unwrap();
    let requests: Vec<_> = raw.lines().map(|line| Json::parse(line).unwrap()).collect();
    assert_eq!(
        requests
            .iter()
            .filter(|m| get(m, "method") == "turn/start")
            .count(),
        1
    );
    assert_eq!(
        requests
            .iter()
            .filter(|m| get(m, "method") == "thread/read")
            .count(),
        2
    );
    assert_eq!(
        requests
            .iter()
            .filter(|m| get(m, "method") == "thread/turns/list")
            .count(),
        1
    );
    assert!(!requests.iter().any(|m| get(m, "method") == "thread/resume"));
}

#[test]
fn legacy_collaboration_cards_recover_child_links_from_the_saved_result() {
    let message = Message {
        role: Role::Tool(Activity {
            call: ai::ToolCall { id: "old".into(), name: "collabAgentToolCall".into(), arguments: "{}".into() },
            status: ToolStatus::Done,
            expanded: false,
            history: ActivityHistory::default(),
        }),
        text: r#"{"type":"collabAgentToolCall","senderThreadId":"parent","receiverThreadIds":["child","parent","../../file"],"agentsStates":{"child":{"status":"errored","message":"fixture failure"}}}"#.into(),
    };
    let links = Link::for_message(&message);
    assert_eq!(links.len(), 1);
    assert_eq!(
        (&*links[0].thread, &*links[0].note),
        ("child", "fixture failure")
    );
    assert!(links[0].label(0).ends_with(t!("agent-tool-failed")));
}
