use super::*;
use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
use crate::layout::agent::HistoryAction;
use std::cell::RefCell;

#[test]
fn runtime_returns_each_answer_to_its_question_and_records_only_public_interactions() {
    let params = Json::parse(r#"{"questions":[{"id":"a","header":"版本","question":"用哪个版本？","options":[{"label":"稳定版","description":"保留现有格式"}]},{"id":"b","question":"需要迁移吗？"},{"id":"c","isSecret":true,"question":"private field"}]}"#).unwrap();
    let events = RefCell::new(Vec::new());
    let replies = runtime(&params, true, &|e| events.borrow_mut().push(e), &|r| {
        if r.title == "版本" {
            assert_eq!(r.choices[0].description, "保留现有格式");
            Decision::Text(r.choices[0].label.clone())
        } else {
            assert_eq!(r.detail, "需要迁移吗？");
            Decision::Deny
        }
    });
    assert_eq!(
        replies,
        Json::parse(r#"{"answers":{"a":{"answers":["稳定版"]}}}"#).unwrap()
    );
    let events = events.into_inner();
    assert_eq!(events.len(), 4);
    assert!(
        matches!((&events[0], &events[1]), (AgentEvent::Started(call), AgentEvent::Result { id, status: ToolStatus::Done, output, .. }) if call.id == *id && output == "稳定版")
    );
    assert!(
        matches!((&events[2], &events[3]), (AgentEvent::Started(call), AgentEvent::Result { id, status: ToolStatus::Denied, .. }) if call.id == *id)
    );
    assert_eq!(
        runtime(&params, false, &|_| panic!(), &|_| panic!()),
        Json::parse(r#"{"answers":{}}"#).unwrap()
    );
}

#[test]
fn a_question_offers_clickable_answers_in_a_narrow_dock_and_keeps_a_draft() {
    let mut app = blank_app(false);
    app.show_agent_tab();
    app.move_aux_tab(crate::app::AuxTab::Agent, true);
    app.terminal.width = 380.0;
    app.relayout();
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "把本地配置的读取逻辑移到独立模块。".into(),
    });
    let (turn, _) = app.agent.chat.begin();
    let args = Json::parse(r#"{"question":"旧版配置文件在迁移后应该如何处理？","options":["继续兼容旧格式","显式提示用户迁移"]}"#).unwrap();
    let call = ai::ToolCall {
        id: "q".into(),
        name: "request_user_input".into(),
        arguments: args.compact(),
    };
    app.agent_update(turn, AgentEvent::Started(call.clone()));
    app.agent.chat.input.set_text("下一步再补一个测试。");
    let cell = RefCell::new(&mut app);
    let (status, text) = ask(&call.id, &args, &|request| {
        let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = std::sync::mpsc::channel();
        APPROVALS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(ticket, tx);
        let mut app = cell.borrow_mut();
        app.agent_approval(turn, ticket, request);
        assert!(app.agent.chat.task().unwrap().needs_reply);
        assert!(app.agent.chat.input.text().is_empty());
        paint(&mut app);
        let choices: Vec<_> = app
            .hits
            .agent
            .history
            .iter()
            .filter_map(|(r, a)| {
                matches!(a, HistoryAction::Answer(t, _) if *t == ticket).then_some(*r)
            })
            .collect();
        assert_eq!(choices.len(), 2);
        assert!(choices[0].bottom() <= choices[1].y);
        shoot_if_asked(&mut app, "agent-question");
        app.choose_answer(ticket + 1, 0);
        assert!(rx.try_recv().is_err());
        let r = choices[0];
        click(&mut app, (r.x + r.w / 2.0, r.y + r.h / 2.0));
        rx.recv_timeout(Duration::from_secs(2)).unwrap()
    });
    assert_eq!(
        (status, text.as_str()),
        (ToolStatus::Done, "继续兼容旧格式")
    );
    assert_eq!(app.agent.chat.input.text(), "下一步再补一个测试。");
    app.agent_update(
        turn,
        AgentEvent::Result {
            id: call.id.clone(),
            status,
            wire: ChatMessage::tool_result(&call.id, &text),
            output: text,
        },
    );
    app.agent_update(turn, AgentEvent::Done);
    let saved = app.agent.chat.messages.last().unwrap();
    assert!(
        matches!(&saved.role, Role::Tool(t) if t.detail().contains("旧版配置") && t.status == ToolStatus::Done)
    );
    assert_eq!(saved.text, "继续兼容旧格式");
}

#[test]
fn a_typed_reply_is_separate_from_the_saved_draft_even_if_the_window_closes() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let open = || {
        let mut app = App::for_test(Default::default(), Default::default());
        app.store.state_path = Some(state.path().join("state.json"));
        app.open_folder_now(project.path());
        app.sync_agent_project();
        app
    };
    let mut app = open();
    let (id, _) = app.agent.chat.begin();
    let sid = app.agent.chat.session_id().to_owned();
    app.agent.chat.input.set_text("later task");
    let question = Json::parse(r#"{"question":"Which format?"}"#).unwrap();
    for stop in [false, true] {
        let cell = RefCell::new(&mut app);
        let (status, answer) = ask("q", &question, &|request| {
            let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
            let (tx, rx) = std::sync::mpsc::channel();
            APPROVALS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(ticket, tx);
            let mut app = cell.borrow_mut();
            app.agent_approval(id, ticket, request);
            assert!(app.agent.chat.input.text().is_empty());
            app.agent.chat.input.set_text("custom format");
            assert!(!app.agent.chat.send_stops_turn());
            assert_eq!(app.agent.chat.fork().input.text(), "later task");
            app.save_agent_chat();
            let mut reopened = open();
            reopened.open_agent_chat(&sid).unwrap();
            assert_eq!(reopened.agent.chat.input.text(), "later task");
            if stop {
                app.stop_agent();
            } else {
                app.submit_agent();
            }
            rx.recv_timeout(Duration::from_secs(2)).unwrap()
        });
        assert_eq!(app.agent.chat.input.text(), "later task");
        if stop {
            assert_eq!(status, ToolStatus::Denied);
        } else {
            assert_eq!(
                (status, answer.as_str()),
                (ToolStatus::Done, "custom format")
            );
        }
    }
    app.agent_update(id, AgentEvent::Done);
}
