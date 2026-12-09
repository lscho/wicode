use super::super::*;
use crate::app::snapshot::{blank_app, click, paint};
use crate::winc::Winc;
use std::fs;
use tempfile::tempdir;

fn user(text: &str) -> Message {
    Message {
        role: Role::User,
        text: text.to_owned().into(),
    }
}

fn window(project: &Path, state: &Path) -> App {
    let mut app = blank_app(false);
    app.store.state_path = Some(state.join("state.json"));
    app.open_folder_now(project);
    app.show_agent_tab();
    app
}

#[test]
fn a_remote_task_target_leaves_the_local_project_and_draft_open() {
    let project = tempdir().unwrap();
    let state = tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let mut app = window(&root, state.path());
    app.agent.chat.input.set_text("Keep the local draft");
    let remote = winc_backend::Target::new("fixture.invalid").unwrap();
    let task = TaskTarget {
        turn: 42,
        project: Some(winc_backend::virtual_path(&remote, b"/project")),
        session: "old-task".into(),
    };
    app.show_agent_task(task.clone());
    assert_eq!(
        app.notices.history().front().unwrap().text,
        t!("agent-local-only")
    );
    app.open_agent_task_project(task);
    assert_eq!(app.editor.root(), Some(root.as_path()));
    assert_eq!(app.agent.chat.input.text(), "Keep the local draft");
}

#[test]
fn task_click_after_origin_closes_routes_approval_write_and_history_to_its_project() {
    let temp = tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let (a, b, state) = (base.join("app"), base.join("library"), base.join("state"));
    for dir in [&a, &b, &state] {
        fs::create_dir(dir).unwrap();
    }
    for dir in [&a, &b] {
        fs::write(dir.join("same.txt"), "before").unwrap();
    }
    let mut winc = Winc::new(None, None);
    let origin = winc.add_detached(window(&a, &state));
    let other = winc.add_detached(window(&b, &state));
    let app = winc.app(other);
    app.agent.chat.messages.push(user("Explain library"));
    app.agent.chat.input.set_text("library draft");
    let (explain, _) = app.agent.chat.begin();
    let app = winc.app(origin);
    app.agent.chat.messages.push(user("Update application"));
    let (turn, cancel) = app.agent.chat.begin();
    let call = ai::ToolCall {
        id: "edit".into(),
        name: "write_file".into(),
        arguments: r#"{"path":"same.txt","content":"after"}"#.into(),
    };
    let files = Files::open(&a, app.agent_buffers()).unwrap();
    let edit = files.prepare(&call).unwrap();
    app.agent_update(turn, AgentEvent::Started(call.clone()));
    app.agent.chat.input.set_text("application draft");
    app.request_close_window();
    winc.settle_for_test();
    assert_eq!(winc.keys(), [other]);
    assert!(!cancel.is_cancelled());

    let app = winc.app(other);
    app.agent_local_command("/tasks");
    winc.settle_for_test();
    let app = winc.app(other);
    paint(app);
    assert_eq!(app.hits.agent.task_targets[0].turn, explain);
    assert_eq!(app.hits.agent.task_targets[1].turn, turn);
    let original_row = app.hits.agent.menu[1].0;
    let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    APPROVALS.lock().unwrap().insert(ticket, tx);
    let request = approval_request(&call, Some(edit.clone())).unwrap();
    winc.route_agent_event(UserEvent::AgentApproval(
        turn,
        ticket,
        Box::new(request.clone()),
    ));
    let update = |w: &mut Winc, e| w.route_agent_event(UserEvent::AgentUpdate(turn, Box::new(e)));
    update(&mut winc, AgentEvent::Delta("Application change".into()));
    winc.settle_for_test();
    let app = winc.app(other);
    assert_eq!(app.agent.chat.messages.len(), 1);
    assert_eq!(app.agent.chat.input.text(), "library draft");
    assert!(app.agent.chat.approval.is_none());
    assert_eq!(app.agent.tasks.visible()[0].target.turn, turn);
    assert!(app.agent.tasks.visible()[0].waiting);

    // Reopening a project must adopt the original task instead of loading
    // its incomplete checkpoint. Park it behind a draft in that window.
    let replacement = winc.add_detached(blank_app(true));
    let app = winc.app(replacement);
    app.store.state_path = Some(state.join("state.json"));
    app.open_folder_now(&a);
    assert!(app.agent.chat.owns_turn(turn));
    app.clear_agent();
    app.agent.chat.input.set_text("another draft");
    winc.set_active(other);
    click(
        winc.app(other),
        (original_row.x + 30.0, original_row.y + original_row.h / 2.0),
    );
    winc.settle_for_test();
    let app = winc.app(replacement);
    assert!(app.agent.chat.owns_turn(turn));
    assert_eq!(app.agent.chat.input.text(), "application draft");
    assert_eq!(app.agent.chat.approval.as_ref().unwrap().ticket, ticket);
    paint(app);
    let button = app
        .hits
        .agent
        .approval
        .iter()
        .find(|(_, allow)| *allow)
        .unwrap()
        .0;
    click(app, (button.x + button.w / 2.0, button.y + button.h / 2.0));
    assert!(matches!(rx.try_recv(), Ok(Decision::Allow)));
    files.commit(&edit).unwrap();
    update(&mut winc, AgentEvent::Changed(edit.change.clone()));
    update(
        &mut winc,
        AgentEvent::Result {
            id: call.id,
            status: ToolStatus::Done,
            wire: ChatMessage::tool_result("edit", "saved"),
            output: "saved".into(),
        },
    );
    update(
        &mut winc,
        AgentEvent::Answer(ChatMessage::new("assistant", "Application change complete")),
    );
    update(&mut winc, AgentEvent::Done);
    winc.settle_for_test();
    assert_eq!(fs::read_to_string(a.join("same.txt")).unwrap(), "after");
    assert_eq!(fs::read_to_string(b.join("same.txt")).unwrap(), "before");
    let restored = window(&a, &state);
    assert_eq!(
        restored.agent.chat.changes,
        [Change {
            turn: Some(1),
            ..edit.change.clone()
        }]
    );
    assert_eq!(
        restored.agent.chat.messages.last().unwrap().text,
        "Application change complete"
    );
    let app = winc.app(other);
    assert!(app.agent.chat.owns_turn(explain));
    assert_eq!(app.agent.chat.input.text(), "library draft");
    app.agent_local_command("/tasks");
    winc.settle_for_test();
    assert_eq!(winc.app(other).agent.tasks.visible().len(), 1);
    let (tx, late) = std::sync::mpsc::channel();
    APPROVALS.lock().unwrap().insert(ticket, tx);
    winc.route_agent_event(UserEvent::AgentApproval(turn, ticket, Box::new(request)));
    assert!(matches!(late.try_recv(), Ok(Decision::Deny)));
}

#[test]
fn crash_and_exit_mark_a_text_only_turn_once_and_keep_its_draft() {
    let project = tempdir().unwrap();
    let state = tempdir().unwrap();
    let mut app = window(project.path(), state.path());
    app.agent.chat.messages.push(user("Summarize the module"));
    let (turn, cancel) = app.agent.chat.begin();
    app.agent_update(turn, AgentEvent::Delta("Partial answer".into()));
    app.agent.chat.input.set_text("next question");
    app.save_agent_chat();
    let interrupted = |chat: &AgentChat| {
        assert_eq!(
            chat.messages
                .iter()
                .filter(|m| m.role == Role::Notice)
                .count(),
            1
        );
        assert_eq!(
            chat.messages.last().unwrap().text,
            t!("agent-turn-interrupted")
        );
        assert_eq!(chat.input.text(), "next question");
        assert!(!chat.running());
    };
    interrupted(&window(project.path(), state.path()).agent.chat);
    app.stop_agent_tasks_on_exit();
    assert!(cancel.is_cancelled());
    let mut restored = window(project.path(), state.path());
    interrupted(&restored.agent.chat);
    restored.save_agent_chat();
    interrupted(&window(project.path(), state.path()).agent.chat);
}

#[test]
fn opening_a_task_in_a_different_project_file_sharing_the_root_honors_save_cancel() {
    use crate::app::SaveChoice;
    use winc_editor::Command;
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let file = root.join("team.winc-project");
    fs::write(&file, r#"{"folders":[{"path":"."}]}"#).unwrap();
    let state = tempdir().unwrap();
    let mut winc = Winc::new(None, None);
    let owner = winc.add_detached(window(&file, state.path()));
    let plain = winc.add_detached(window(&root, state.path()));
    let app = winc.app(owner);
    app.agent.chat.messages.push(user("Team project task"));
    let (turn, cancel) = app.agent.chat.begin();
    let target = app.agent.chat.task().unwrap().target;
    app.request_close_window();
    winc.settle_for_test();
    let app = winc.app(plain);
    assert_eq!(app.session_path(), Some(root.as_path()));
    app.new_file();
    app.run(Command::Insert("unsaved note".into()));
    app.show_agent_task(target.clone());
    assert!(app.closing.prompt.is_some());
    app.answer_save_prompt(SaveChoice::Cancel);
    assert_eq!(app.session_path(), Some(root.as_path()));
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string(),
        "unsaved note"
    );
    assert!(!cancel.is_cancelled());
    app.show_agent_task(target);
    app.answer_save_prompt(SaveChoice::Discard);
    assert_eq!(app.session_path(), Some(file.as_path()));
    assert!(app.agent.chat.owns_turn(turn));
}
