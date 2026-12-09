use super::*;
use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
use crate::layout::agent::HistoryAction;
use std::cell::RefCell;

fn form() -> Json {
    Json::parse(r#"{
        "message":"请选择发布环境并核对配置。",
        "requestedSchema":{
            "type":"object",
            "properties":{
                "environment":{"type":"string","title":"发布环境","oneOf":[
                    {"const":"sandbox","title":"沙箱"}, {"const":"dev","title":"开发"},
                    {"const":"staging","title":"预演"}, {"const":"production","title":"生产"}]},
                "limit":{"type":"integer","title":"批次上限","minimum":1,"maximum":8,"default":4},
                "options":{"type":"array","title":"检查项","minItems":1,"maxItems":2,
                    "items":{"anyOf":[{"const":"log","title":"日志"},{"const":"audit","title":"审计"}]}}
            },
            "required":["environment","limit","options"]
        }
    }"#).unwrap()
}

#[test]
fn validates_flat_forms_with_limits_required_fields_and_formats() {
    let data = Json::parse(r#"{
        "type":"object",
        "properties":{
            "name":{"type":"string","minLength":2,"maxLength":5,"pattern":"^[a-z]+$","default":"ada"},
            "email":{"type":"string","format":"email"},
            "day":{"type":"string","format":"date"},
            "time":{"type":"string","format":"date-time"},
            "link":{"type":"string","format":"uri"},
            "factor":{"type":"number","minimum":1,"maximum":2},
            "enabled":{"type":"boolean","default":false},
            "tags":{"type":"array","minItems":1,"maxItems":2,"items":{"type":"string","enum":["a","b"]}}
        },
        "required":["name","enabled"]
    }"#).unwrap();
    let schema = Form::parse(&data).unwrap();
    assert_eq!(
        Json::Object(schema.defaults(true)).compact(),
        r#"{"enabled":false,"name":"ada"}"#
    );
    assert!(schema.payload(r#"{"name":"sam","enabled":true,"email":"a@b.example","day":"2028-02-29","time":"2028-03-10T14:27:01.5+05:30","link":"urn:example:guide","factor":1.5,"tags":["a","b"]}"#).is_ok());
    for invalid in [
        r#"{"name":"sam"}"#,
        r#"{"name":"Sa","enabled":true}"#,
        r#"{"name":"s","enabled":true}"#,
        r#"{"name":"sam","enabled":1}"#,
        r#"{"name":"sam","enabled":true,"email":"missing-domain"}"#,
        r#"{"name":"sam","enabled":true,"day":"2026-02-29"}"#,
        r#"{"name":"sam","enabled":true,"time":"2028-02-29T23:60:00Z"}"#,
        r#"{"name":"sam","enabled":true,"link":"relative/file"}"#,
        r#"{"name":"sam","enabled":true,"factor":3}"#,
        r#"{"name":"sam","enabled":true,"tags":["a","a"]}"#,
        r#"{"name":"sam","enabled":true,"tags":["c"]}"#,
        r#"{"name":"sam","enabled":true,"tags":[]}"#,
        r#"{"name":"sam","enabled":true,"unexpected":"x"}"#,
    ] {
        assert!(schema.payload(invalid).is_err(), "{invalid}");
    }
    let request = form();
    let schema = Form::parse(request.get("requestedSchema").unwrap()).unwrap();
    assert!(
        schema
            .payload(r#"{"environment":"dev","limit":1.5,"options":["log"]}"#)
            .is_err()
    );
    assert!(
        schema
            .payload(r#"{"environment":"test","limit":2,"options":["log"]}"#)
            .is_err()
    );
    let unsupported =
        Json::parse(r#"{"type":"object","properties":{"nested":{"type":"object"}}}"#).unwrap();
    assert!(Form::parse(&unsupported).is_none());
}

#[test]
fn a_form_paginates_choices_validates_and_preserves_the_composer_draft() {
    let mut app = blank_app(true);
    app.show_agent_tab();
    app.move_aux_tab(crate::app::AuxTab::Agent, true);
    app.terminal.width = 330.0;
    app.relayout();
    app.agent.chat.input.set_text("稍后再问发布结果。");
    let (turn, cancel) = app.agent.chat.begin();
    let app = RefCell::new(app);
    let click_action = |app: &mut App, action: &HistoryAction| {
        paint(app);
        let rect = app
            .hits
            .agent
            .history
            .iter()
            .find_map(|(rect, hit)| {
                (rect.w > 0.0 && rect.h > 0.0 && hit == action).then_some(*rect)
            })
            .unwrap_or_else(|| panic!("missing {action:?}"));
        click(app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    };
    let decide = |request: ApprovalRequest| {
        assert_eq!(request.title, "release");
        let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = std::sync::mpsc::channel();
        APPROVALS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(ticket, tx);
        let mut app = app.borrow_mut();
        app.agent_approval(turn, ticket, request);
        assert!(app.agent.chat.task().unwrap().needs_reply);
        assert!(app.agent.chat.input.text().is_empty());
        shoot_if_asked(&mut app, "agent-mcp-form-fields");
        click_action(&mut app, &HistoryAction::FormOptions);
        click_action(&mut app, &HistoryAction::Answer(ticket, 3));
        assert_eq!(app.agent.chat.input.text(), "production");
        click_action(&mut app, &HistoryAction::Approval(true));
        assert_eq!(app.agent.chat.input.text(), "4");
        app.agent.chat.input.set_text("1.5");
        click_action(&mut app, &HistoryAction::Approval(true));
        assert_eq!(app.agent.chat.input.text(), "1.5");
        assert!(rx.try_recv().is_err());
        click_action(&mut app, &HistoryAction::FormBack);
        assert_eq!(app.agent.chat.input.text(), "production");
        click_action(&mut app, &HistoryAction::Answer(ticket, 1));
        click_action(&mut app, &HistoryAction::Approval(true));
        assert_eq!(app.agent.chat.input.text(), "1.5");
        app.agent.chat.input.set_text("6");
        click_action(&mut app, &HistoryAction::Approval(true));
        click_action(&mut app, &HistoryAction::Answer(ticket, 0));
        click_action(&mut app, &HistoryAction::Answer(ticket, 1));
        click_action(&mut app, &HistoryAction::Answer(ticket, 0));
        assert_eq!(app.agent.chat.input.text(), r#"["audit"]"#);
        click_action(&mut app, &HistoryAction::Approval(true));
        assert_eq!(
            Json::parse(app.agent.chat.input.text()),
            Json::parse(r#"{"environment":"dev","limit":6,"options":["audit"]}"#)
        );
        shoot_if_asked(&mut app, "agent-mcp-form-review");
        click_action(&mut app, &HistoryAction::Approval(true));
        assert_eq!(app.agent.chat.input.text(), "稍后再问发布结果。");
        rx.try_recv().unwrap()
    };
    let emit = |event| app.borrow_mut().agent_update(turn, event);
    let mut exchange = Exchange::new("release", &decide, &emit);
    let result = exchange
        .prompt(&form(), true, &cancel, None, &|s| s)
        .unwrap();
    assert_eq!(value(&result, "action"), Some("accept"));
    assert_eq!(
        value(result.get("content").unwrap(), "environment"),
        Some("dev")
    );
    exchange.acknowledged(true);
    let mut app = app.into_inner();
    let row = app.agent.chat.messages.len() - 1;
    let last = &app.agent.chat.messages[row];
    assert_eq!(last.text, t!("agent-form-submitted"));
    let Role::Tool(tool) = &last.role else {
        panic!("form card")
    };
    assert_eq!(tool.status, ToolStatus::Done);
    assert!(!tool.call.arguments.contains("production") && !tool.call.arguments.contains("audit"));
    click_action(&mut app, &HistoryAction::Toggle(row));
    shoot_if_asked(&mut app, "agent-mcp-form-history");
    assert!(app.agent.chat.wire.is_empty());
}

#[test]
fn url_consent_records_the_domain_and_distinguishes_decline_cancel_and_completion() {
    use std::cell::Cell;

    let address = "https://configure.example/flow?nonce=fixture-query-value";
    let params = Json::object([
        ("mode", text("url")),
        ("message", text(&format!("Continue at {address}"))),
        ("url", text(address)),
        ("elicitationId", text("browser-1")),
    ]);
    let name = "integration";
    let answer = Cell::new(0);
    let decide = |request: ApprovalRequest| {
        assert_eq!(request.title, name);
        assert!(!request.detail.contains("fixture-query-value"));
        let browser = request.elicitation.as_ref().unwrap().browser().unwrap();
        assert_eq!(browser.origin, "https://configure.example");
        assert_eq!(browser.address(), address);
        let next = answer.get();
        answer.set(next + 1);
        match next {
            0 => Decision::Deny,
            1 => Decision::Cancel,
            _ => Decision::Allow,
        }
    };
    let events = RefCell::new(Vec::new());
    let emit = |event| events.borrow_mut().push(event);
    let mut exchange = Exchange::new(name, &decide, &emit);
    let cancel = Cancel::default();
    assert!(
        exchange
            .prompt(&params, false, &cancel, None, &|s| s)
            .is_none()
    );
    for expected in ["decline", "cancel", "accept"] {
        let response = exchange
            .prompt(&params, true, &cancel, None, &|s| s)
            .unwrap();
        assert_eq!(value(&response, "action"), Some(expected));
        assert!(response.get("content").is_none());
    }
    exchange.completed(&Json::object([("elicitationId", text("foreign"))]));
    assert_eq!(events.borrow().len(), 5);
    exchange.completed(&params);
    let events = events.into_inner();
    assert!(
        matches!(events.last(), Some(AgentEvent::Result { status: ToolStatus::Done, output, .. }) if output == t!("agent-form-browser-complete"))
    );
    assert!(
        events
            .iter()
            .all(|event| !format!("{event:?}").contains("fixture-query-value"))
    );
    assert!(Browser::parse("file:///tmp/unsafe").is_none());
    assert!(Browser::parse("https://localhost@evil.example/").is_none());
    assert!(Browser::parse("http://remote.example/").is_none());
    assert!(Browser::parse("http://127.0.0.1:9000/#step").is_some());
}

#[test]
fn codex_extended_forms_keep_the_json_entry_path() {
    for mode in ["openai/form", "openaiForm"] {
        let params = Json::object([
            ("mode", text(mode)),
            ("serverName", text("runtime")),
            ("message", text("Extra options")),
            (
                "requestedSchema",
                Json::parse(r#"{"type":"object","properties":{"input":{"type":"object"}}}"#)
                    .unwrap(),
            ),
        ]);
        let result = native(&params, true, &|request| {
            let request = request.elicitation.unwrap();
            assert!(request.takes_text());
            assert!(matches!(request.kind, Kind::JsonForm(_)));
            Decision::Text(r#"{"input":{"enabled":true}}"#.into())
        });
        assert_eq!(value(&result, "action"), Some("accept"));
        assert_eq!(
            result.get("content").unwrap().compact(),
            r#"{"input":{"enabled":true}}"#
        );
        assert!(request(&params, true, false, None, &|s| s).is_none());
    }
}

#[test]
fn a_long_browser_address_can_be_reviewed_before_any_navigation() {
    let mut app = blank_app(true);
    app.show_agent_tab();
    app.move_aux_tab(crate::app::AuxTab::Agent, true);
    app.terminal.width = 330.0;
    app.relayout();
    let (turn, cancel) = app.agent.chat.begin();
    let app = RefCell::new(app);
    let address = "https://consent.example/prepare?context=".to_owned() + &"fixture".repeat(90);
    let params = Json::object([
        ("mode", text("url")),
        ("url", text(&address)),
        ("elicitationId", text("long-url")),
        ("message", text("在浏览器中核对访问项目的权限。")),
    ]);
    let decide = |request| {
        let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let (send, receive) = std::sync::mpsc::channel();
        APPROVALS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(ticket, send);
        let mut app = app.borrow_mut();
        app.agent_approval(turn, ticket, request);
        paint(&mut app);
        let review = app
            .hits
            .agent
            .history
            .iter()
            .find_map(|(rect, hit)| (*hit == HistoryAction::Approval(true)).then_some(*rect))
            .unwrap();
        assert!(
            !app.agent
                .chat
                .approval
                .as_ref()
                .unwrap()
                .elicitation
                .as_ref()
                .unwrap()
                .browser()
                .unwrap()
                .reviewed
        );
        shoot_if_asked(&mut app, "agent-mcp-browser-consent");
        click(
            &mut app,
            (review.x + review.w / 2.0, review.y + review.h / 2.0),
        );
        assert!(receive.try_recv().is_err());
        let doc = app.editor.active().unwrap();
        assert!(doc.readonly_reason().is_some());
        assert_eq!(doc.text().rope().unwrap().to_string(), address);
        assert!(
            app.agent
                .chat
                .approval
                .as_ref()
                .unwrap()
                .elicitation
                .as_ref()
                .unwrap()
                .browser()
                .unwrap()
                .reviewed
        );
        paint(&mut app);
        let cancel = app
            .hits
            .agent
            .history
            .iter()
            .find_map(|(rect, hit)| (*hit == HistoryAction::ElicitationCancel).then_some(*rect))
            .unwrap();
        click(
            &mut app,
            (cancel.x + cancel.w / 2.0, cancel.y + cancel.h / 2.0),
        );
        receive.try_recv().unwrap()
    };
    let emit = |event| app.borrow_mut().agent_update(turn, event);
    let mut exchange = Exchange::new("project-tools", &decide, &emit);
    let reply = exchange
        .prompt(&params, true, &cancel, None, &|text| text)
        .unwrap();
    assert_eq!(value(&reply, "action"), Some("cancel"));
    let app = app.into_inner();
    assert!(app.agent.chat.approval.is_none());
    assert!(!format!("{:?}", app.agent.chat.messages).contains("context="));
}
