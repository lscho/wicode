use super::*;
use crate::layout::agent::{GAP, HistoryAction};
use winit::dpi::PhysicalPosition;
use winit::event::{MouseButton, MouseScrollDelta};

fn open(dark: bool) -> App {
    let mut app = blank_app(dark);
    app.toggle_agent();
    app.terminal.width = 330.0;
    app.relayout();
    app
}

fn headers(app: &App) -> Vec<(usize, bool)> {
    app.agent.chat.layout.rows[&0]
        .sections
        .iter()
        .flat_map(|s| s.details.iter().copied())
        .collect()
}

fn press(app: &mut App, matches: impl Fn(&HistoryAction) -> bool) {
    let (r, _) = app
        .hits
        .agent
        .history
        .iter()
        .find(|(r, a)| r.w > 0.0 && r.h > 0.0 && matches(a))
        .expect("control visible in the sidebar");
    let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
    click(app, at);
    paint(app);
}

#[test]
fn mcp_approval_and_tool_output_remain_readable_in_a_narrow_sidebar() {
    use crate::app::agent::{AgentEvent, ApprovalRequest, McpToolLabel, ToolStatus};
    use winc_editor::ai::{ChatMessage, ToolCall};

    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut app = open(true);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(workspace.path());
    let label = McpToolLabel {
        server: "issues".into(),
        name: "lookup_issue".into(),
    };
    let args = "{\n  \"number\": 17,\n  \"project\": \"winc\"\n}";
    let output = "{\n  \"id\": 17,\n  \"state\": \"open\",\n  \"title\": \"Review the timeout\"\n}";
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "查看 Winc 的第 17 条问题。".into(),
    });
    let (turn, _) = app.agent.chat.begin();
    let call = ToolCall {
        id: "incident".into(),
        name: "mcp__issues__lookup_issue".into(),
        arguments: args.into(),
    };
    app.agent_update(turn, AgentEvent::McpStarted(call.clone(), label.clone()));
    app.agent_approval(
        turn,
        912,
        ApprovalRequest {
            project_visual: false,
            command_review: None,
            call_id: call.id.clone(),
            tool: call.name.clone(),
            title: winc_i18n::t!("agent-mcp-approve-call", tool = label.heading()),
            detail: args.into(),
            choices: vec![],
            diff: vec![],
            edit: None,
            elicitation: None,
        },
    );
    paint(&mut app);
    press(&mut app, |action| matches!(action, HistoryAction::Review));
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.text().rope().unwrap().to_string(), args);
    assert_eq!(doc.highlighter.language().id, "json");
    assert!(doc.readonly_reason().is_some());
    shoot_if_asked(&mut app, "agent-mcp-approval");
    app.answer_agent_approval(true);
    app.agent_update(
        turn,
        AgentEvent::Log(call.id.clone(), "正在查询第 17 条问题".into()),
    );
    let row = &app.agent.chat.messages[1];
    assert!(
        matches!(crate::app::agent::history::row_blocks(row, false, false).as_slice(), [winc_preview::markdown::Block::Paragraph(p)] if p.text.contains("17"))
    );
    app.agent_update(
        turn,
        AgentEvent::Result {
            id: call.id.clone(),
            status: ToolStatus::Done,
            wire: ChatMessage::tool_result(&call.id, output),
            output: output.into(),
        },
    );
    app.agent_update(
        turn,
        AgentEvent::FinalAnswer(ChatMessage::new(
            "assistant",
            "第 **17** 条问题仍为 `open`，需要复查超时。",
        )),
    );
    app.agent_update(turn, AgentEvent::Done);
    paint(&mut app);
    assert!(
        crate::app::agent::history::row_blocks(&app.agent.chat.messages[1], false, false)
            .is_empty()
    );
    press(&mut app, |action| {
        matches!(action, HistoryAction::Toggle(1))
    });
    let codes = app.agent.chat.layout.rows[&1]
        .sections
        .iter()
        .flat_map(|section| section.codes.iter().map(|(_, code)| code.language.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(codes, ["json", "json"]);
    press(
        &mut app,
        |a| matches!(a, HistoryAction::Copy(_, s) if s.as_ref() == output),
    );
    assert_eq!(app.clipboard_text().as_deref(), Some(output));
    shoot_if_asked(&mut app, "agent-mcp-output");
    app.find_agent_message("lookup_issue");
    paint(&mut app);
    assert_eq!(app.agent.chat.layout.search.as_ref().unwrap().total(), 1);
}

#[test]
fn keyboard_folds_copies_and_follows_a_link_without_using_the_pointer() {
    use crate::app::Focus;
    use crate::app::agent::{Activity, ToolStatus};
    use winc_editor::ai::ToolCall;
    use winit::keyboard::{Key, ModifiersState, NamedKey};

    fn seek(app: &mut App, matches: impl Fn(&HistoryAction) -> bool) {
        for _ in 0..=app.hits.agent.history.len() {
            if let Some(hit) = app.agent.chat.layout.keyboard.hit()
                && matches(&app.hits.agent.history[hit].1)
            {
                return;
            }
            app.on_key_agent_history(&Key::Named(NamedKey::Tab));
        }
        panic!("control was unreachable with Tab");
    }

    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let source = root.join("key.rs");
    std::fs::write(&source, "// header\nfn curated() {}\n").unwrap();
    let mut app = open(true);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(&root);
    for i in 0..2 {
        app.agent.chat.messages.push(Message {
            role: Role::Tool(Activity {
                call: ToolCall {
                    id: format!("read-{i}"),
                    name: "read_file".into(),
                    arguments: r#"{"path":"key.rs"}"#.into(),
                },
                expanded: false,
                status: ToolStatus::Done,
                history: Default::default(),
            }),
            text: "fn curated() {}".into(),
        });
    }
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: "### 验证结果\n\n<details open><summary>代码示例</summary>\n\n> ~~~rust\n> fn curated() {}\n> ~~~\n\n</details>\n\n[查看第二行](key.rs:2)".into(),
    });
    app.agent.chat.input.set_text("保留草稿");
    paint(&mut app);
    assert!(app.focus_agent_history(false, false));
    seek(&mut app, |a| matches!(a, HistoryAction::ToggleGroup(0)));
    app.on_key_agent_history(&Key::Named(NamedKey::Enter));
    paint(&mut app);
    assert!(app.agent.chat.layout.groups.at(0).unwrap().open);
    let hit = app.agent.chat.layout.keyboard.hit().unwrap();
    assert!(matches!(
        app.hits.agent.history[hit].1,
        HistoryAction::ToggleGroup(0)
    ));
    seek(&mut app, |a| matches!(a, HistoryAction::ToggleCode(2, _)));
    app.on_key_agent_history(&Key::Named(NamedKey::Space));
    paint(&mut app);
    assert_eq!(app.agent.chat.folded_code[&2].len(), 1);
    seek(
        &mut app,
        |a| matches!(a, HistoryAction::Copy(_, text) if text.as_ref() == "fn curated() {}"),
    );
    shoot_if_asked(&mut app, "agent-history-keyboard-dark");
    app.on_key_agent_history(&Key::Named(NamedKey::Enter));
    assert_eq!(app.clipboard_text().as_deref(), Some("fn curated() {}"));
    seek(
        &mut app,
        |a| matches!(a, HistoryAction::Link(url) if url.as_ref() == "key.rs:2"),
    );
    app.on_key_agent_history(&Key::Named(NamedKey::Enter));
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.path.as_deref(), Some(source.as_path()));
    assert_eq!(doc.selection.head, "// header\n".len());
    paint(&mut app);
    assert!(app.focus_agent_history(false, true));
    let hit = app.agent.chat.layout.keyboard.hit().unwrap();
    assert!(
        matches!(&app.hits.agent.history[hit].1, HistoryAction::Link(url) if url.as_ref() == "key.rs:2")
    );
    app.pointer.modifiers = ModifiersState::SHIFT;
    app.on_key_agent_history(&Key::Named(NamedKey::Tab));
    let previous = app.agent.chat.layout.keyboard.hit().unwrap();
    assert_ne!(hit, previous);
    app.pointer.modifiers = ModifiersState::empty();
    app.on_key_agent_history(&Key::Named(NamedKey::Escape));
    assert_eq!(app.focus, Focus::AgentInput);
    assert_eq!(app.agent.chat.input.text(), "保留草稿");

    for i in 0..60 {
        app.agent.chat.messages.push(Message {
            role: Role::Assistant,
            text: format!("第 {i} 条补充说明").into(),
        });
    }
    paint(&mut app);
    assert!(app.focus_agent_history(true, false));
    app.on_key_agent_history(&Key::Named(NamedKey::PageUp));
    paint(&mut app);
    assert!(app.agent.chat.scroll > 0.0);
    app.on_key_agent_history(&Key::Named(NamedKey::Home));
    paint(&mut app);
    let hit = app.agent.chat.layout.keyboard.hit().unwrap();
    assert!(matches!(
        app.hits.agent.history[hit].1,
        HistoryAction::ToggleGroup(0)
    ));
}

#[test]
fn nested_fences_keep_their_own_controls_source_and_search_position() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut app = open(false);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(project.path());
    let source = format!(
        "{}\nassert_eq!(actual, expected); // 核对结果",
        "verify_entry()?;\n".repeat(42)
    );
    let quoted = source
        .lines()
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: format!("### 工作树验证\n\n<details open><summary>对照步骤</summary>\n\n1. 获取当前分支\n\n   ~~~sh\n   git branch --show-current\n   ~~~\n\n<details><summary>逐项核对</summary>\n\n> ~~~rust\n{quoted}\n> ~~~\n\n</details>\n\n</details>\n\n保留两个工作目录的核对结果。").into(),
    });
    paint(&mut app);
    assert_eq!(headers(&app), [(0, true), (1, false)]);
    let code_ids = |app: &App| {
        app.agent.chat.layout.rows[&0]
            .sections
            .iter()
            .flat_map(|s| s.codes.iter().map(|(_, c)| c.id))
            .collect::<Vec<_>>()
    };
    let first = code_ids(&app)[0];
    press(
        &mut app,
        |a| matches!(a, HistoryAction::Copy(_, s) if s.as_ref() == "git branch --show-current"),
    );
    assert_eq!(
        app.clipboard_text().as_deref(),
        Some("git branch --show-current")
    );
    press(&mut app, |a| {
        matches!(a, HistoryAction::ToggleDetails(0, 1, false))
    });
    let second = code_ids(&app)[1];
    assert_ne!(first, second);
    press(
        &mut app,
        |a| matches!(a, HistoryAction::ToggleCode(0, id) if *id == second),
    );
    assert_eq!(
        app.agent.chat.folded_code[&0],
        [second].into_iter().collect()
    );
    press(
        &mut app,
        |a| matches!(a, HistoryAction::Copy(_, s) if s.as_ref() == source),
    );
    assert_eq!(app.clipboard_text().as_deref(), Some(source.as_str()));
    shoot_if_asked(&mut app, "agent-nested-code-light");
    press(
        &mut app,
        |a| matches!(a, HistoryAction::OpenCode { text, .. } if text.as_ref() == source),
    );
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.text().rope().unwrap().to_string(), source);
    assert_eq!(doc.highlighter.language().id, "rust");
    assert!(doc.readonly_reason().is_some());
    press(
        &mut app,
        |a| matches!(a, HistoryAction::ToggleCode(0, id) if *id == first),
    );
    press(&mut app, |a| {
        matches!(a, HistoryAction::ToggleDetails(0, 0, true))
    });
    // Appending during streaming must not renumber already displayed controls.
    app.agent.chat.messages[0]
        .text
        .push_str("\n\n~~~toml\nenabled = true\n~~~");
    assert!(app.agent_local_command("/rename 工作树验证"));
    drop(app);

    let mut app = open(true);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(project.path());
    assert!(app.agent_local_command("/fork"));
    assert_eq!(
        app.agent.chat.folded_code[&0],
        [first, second].into_iter().collect()
    );
    paint(&mut app);
    assert_eq!(headers(&app), [(0, false)]);
    app.find_agent_message("核对结果");
    paint(&mut app);
    assert_eq!(headers(&app), [(0, true), (1, true)]);
    assert_eq!(
        app.agent.chat.folded_code[&0],
        [first].into_iter().collect()
    );
    assert_eq!(code_ids(&app)[..2], [first, second]);
    let active = |app: &App| {
        let row = &app.agent.chat.layout.rows[&0];
        let y = row
            .sections
            .iter()
            .find_map(|s| {
                s.items.iter().find_map(|item| {
                    if let winc_typeset::Item::Fill { rect, color, .. } = item
                        && *color == app.palette.search_current
                    {
                        Some(s.y + rect.y)
                    } else {
                        None
                    }
                })
            })
            .expect("the occurrence has a highlight");
        let visible = y + GAP + app.agent.chat.scroll - app.agent.chat.scroll_max;
        assert!(visible >= 0.0 && visible < app.hits.agent.list.h);
        y
    };
    let code_y = active(&app);
    assert_eq!(app.agent.chat.layout.search.as_ref().unwrap().total(), 2);
    assert!(
        app.agent.chat.layout.rows[&0].sections[1]
            .text
            .contains("…\nassert_eq!")
    );
    shoot_if_asked(&mut app, "agent-nested-code-dark");
    app.step_agent_match(false);
    paint(&mut app);
    assert_ne!(code_y, active(&app));
}

#[test]
fn markdown_disclosures_open_independently_and_reveal_nested_search_hits() {
    let folder = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut app = open(false);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(folder.path());
    app.agent.chat.input.set_text("继续检查暂存区");
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: "### 交接验证\n\n<details><summary>执行记录</summary>\n\n已在两端运行 `pwd`。\n\n<details><summary>工作树输出</summary>\n\n当前工作目录与 **目标目录** 一致。\n\n</details>\n\n</details>\n\n<details open><summary>本地改动</summary>\n\n暂存的修改保留在原分支。\n\n</details>".into(),
    });
    paint(&mut app);
    assert_eq!(headers(&app), [(0, false), (2, true)]);
    let toggle = |app: &mut App, id: usize| {
        let rect = app
            .hits
            .agent
            .history
            .iter()
            .find_map(|(r, action)| {
                matches!(action, HistoryAction::ToggleDetails(0, n, _) if *n == id).then_some(*r)
            })
            .unwrap();
        click(app, (rect.x + 5.0, rect.y + rect.h / 2.0));
        paint(app);
    };
    toggle(&mut app, 2);
    toggle(&mut app, 0);
    assert_eq!(headers(&app), [(0, true), (1, false), (2, false)]);
    toggle(&mut app, 0);
    app.find_agent_message("目标目录");
    paint(&mut app);
    assert_eq!(headers(&app), [(0, true), (1, true), (2, false)]);
    assert_eq!(app.agent.chat.layout.search.as_ref().unwrap().total(), 1);
    assert!(
        app.agent.chat.layout.rows[&0].sections[1]
            .text
            .contains("目标目录")
    );
    shoot_if_asked(&mut app, "agent-markdown-details-light");
    assert_eq!(app.agent.chat.input.text(), "继续检查暂存区");
    assert!(app.agent_local_command("/rename 交接验证"));
    drop(app);
    let mut app = open(false);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(folder.path());
    paint(&mut app);
    assert!(app.agent_title().contains("交接验证"));
    assert_eq!(headers(&app), [(0, true), (1, true), (2, false)]);
}

#[test]
fn markdown_wide_table_scrolls_by_wheel_and_drag_and_reveals_the_matching_cell() {
    let mut app = open(true);
    app.agent.chat.messages = vec![Message {
        role: Role::Assistant,
        text: "### 环境对照\n\n两端运行同一组测试。\n\n| 工作目录 | 分支名称 | 编译目标 | 测试类型 | 工具状态 | 验收结果 |\n| --- | --- | --- | --- | --- | --- |\n| local-checkout | feature/handoff | aarch64-apple-darwin | integration-tests | completed | [LOCAL-OK](https://example.org/local) |\n| agent-worktree | detached-head | aarch64-apple-darwin | integration-tests | completed | [TREE-OK](https://example.org/tree) |".into(),
    }];
    paint(&mut app);
    let bar = app.hits.agent.tables[0];
    let max = bar.content - bar.track.w;
    assert!(max > 32.0);
    app.on_mouse_move(bar.area.x + 10.0, bar.area.y + 10.0);
    app.on_wheel(MouseScrollDelta::PixelDelta(PhysicalPosition::new(
        -40.0, 0.0,
    )));
    paint(&mut app);
    let offset = app.agent.chat.layout.table_offset(bar.key, max);
    assert!(offset > 0.0);
    let thumb = crate::layout::hscrollbar_thumb(bar.track, offset, bar.content).unwrap();
    app.on_mouse_move(thumb.x + 2.0, thumb.y + thumb.h / 2.0);
    app.on_mouse_down(MouseButton::Left);
    app.on_mouse_move(bar.track.x - 10.0, thumb.y);
    app.on_mouse_up(MouseButton::Left);
    paint(&mut app);
    assert_eq!(app.agent.chat.layout.table_offset(bar.key, max), 0.0);
    assert!(app.focus_agent_history(true, false));
    use winit::keyboard::{Key, NamedKey};
    let focused = app.agent.chat.layout.keyboard.hit().unwrap();
    assert!(matches!(
        app.hits.agent.history[focused].1,
        HistoryAction::CopyMessage(0)
    ));
    assert!(app.agent.chat.layout.keyboard.step(true));
    let focused = app.agent.chat.layout.keyboard.hit().unwrap();
    assert!(matches!(
        app.hits.agent.history[focused].1,
        HistoryAction::TableScroll(_)
    ));
    app.on_key_agent_history(&Key::Named(NamedKey::ArrowRight));
    assert!(app.agent.chat.layout.table_offset(bar.key, max) > 0.0);
    app.on_key_agent_history(&Key::Named(NamedKey::ArrowLeft));
    assert_eq!(app.agent.chat.layout.table_offset(bar.key, max), 0.0);
    app.on_key_agent_history(&Key::Named(NamedKey::Escape));
    assert!(
        !app.hits
            .agent
            .history
            .iter()
            .any(|(_, a)| matches!(a, HistoryAction::Link(u) if u.ends_with("/tree")))
    );
    app.find_agent_message("TREE-OK");
    paint(&mut app);
    let offset = app.agent.chat.layout.table_offset(bar.key, max);
    assert!(offset > 0.0);
    let hit = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(r, a)| {
            matches!(a, HistoryAction::Link(u) if u.ends_with("/tree")).then_some(*r)
        })
        .unwrap();
    let section = &app.agent.chat.layout.rows[&0].sections[bar.key.block];
    let (table, mark) = section.table_match.unwrap();
    let left = mark.x - offset;
    let view = section.tables[table].rect;
    assert!(left >= view.x && left + mark.w <= view.right() + 1.0);
    let text_y = app.agent.chat.layout.offsets[0] + section.y + mark.y + mark.h * 0.5;
    let point = app
        .agent
        .chat
        .layout
        .text_point(left + 1.0, text_y, false)
        .unwrap();
    assert_eq!(
        point.offset,
        section.text[..section.text.find("TREE-OK").unwrap()]
            .chars()
            .count()
    );
    let bar = app.hits.agent.tables[0];
    assert!(bar.area.contains(hit.x + 1.0, hit.y + 1.0));
    assert!(hit.y >= app.hits.agent.list.y + GAP);
    shoot_if_asked(&mut app, "agent-markdown-table-dark");
}
