//! 智能助手面板的测试：它作为终端面板里的一个辅助标签打开、有输入框、可以换到另一侧，
//! 再次切换时收起。

use super::*;
use crate::app::AuxTab;
use crate::app::agent::{AgentMenuKind, AgentThinking, Message, Role};

#[test]
fn collaboration_settings_save_and_reopen() {
    use crate::app::input::context_menu::{MenuCommand, MenuTarget};
    use winc_config::{Delegation, Planning};
    use winc_layout::Setting;
    let dir = sample_folder("agent-scheduling");
    let mut app = app_with(&dir, false);
    let file = dir.join("user.json");
    app.store.config_path = Some(file.clone());
    app.open_settings();
    app.settings_show_page(Setting::AiPlanning.page());
    paint(&mut app);
    shoot_if_asked(&mut app, "agent-collaboration-settings");
    app.open_context_menu(MenuTarget::AiPlanning, (10.0, 10.0));
    assert!(app.menu_checked(MenuCommand::AiPlanning(Planning::Auto)));
    app.run_menu_command(MenuCommand::AiPlanning(Planning::Always));
    app.open_context_menu(MenuTarget::AiDelegation, (10.0, 10.0));
    app.run_menu_command(MenuCommand::AiDelegation(Delegation::Eager));
    app.settings_adjust(Setting::AiParallel, true);
    app.settings_adjust(Setting::AiRetries, false);
    app.settings_toggle(Setting::AiReviewChanges);
    let (saved, errors) = Config::load_from(&file);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(saved.ai_agent.planning, Some(Planning::Always));
    assert_eq!(saved.ai_agent.delegation, Some(Delegation::Eager));
    assert_eq!(saved.ai_agent.parallel(), 5);
    assert_eq!(saved.ai_agent.retries(), 0);
    assert_eq!(saved.ai_agent.review_changes, Some(false));
}

mod images;
mod markdown;
mod messages;
mod selection;
mod waiting;

#[test]
fn project_permissions_menu_and_blocked_call_fit_the_agent_sidebar() {
    use crate::app::agent::{AgentEvent, AgentPermission, ToolStatus};
    use crate::layout::agent::HistoryAction;

    let workspace = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut app = blank_app(true);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(workspace.path());
    app.toggle_agent();
    app.terminal.width = 330.0;
    app.relayout();
    app.agent
        .chat
        .input
        .set_text("Check the changes around this call.");

    let click = |app: &mut App, area: Rect| {
        app.on_mouse_move(area.x + area.w / 2.0, area.y + area.h / 2.0);
        app.on_mouse_down(winit::event::MouseButton::Left);
        app.on_mouse_up(winit::event::MouseButton::Left);
    };
    paint(&mut app);
    let actions = app
        .hits
        .agent
        .pickers
        .iter()
        .find(|(_, kind)| *kind == AgentMenuKind::Actions)
        .unwrap()
        .0;
    click(&mut app, actions);
    paint(&mut app);
    let permission = app
        .agent_actions()
        .iter()
        .position(|(cmd, _)| *cmd == "/permissions")
        .unwrap();
    let area = app.hits.agent.menu[permission].0;
    click(&mut app, area);
    paint(&mut app);
    assert_eq!(app.agent.menu.unwrap().kind, AgentMenuKind::Permissions);
    assert_eq!(app.hits.agent.menu.len(), AgentPermission::ALL.len());
    let read_only = AgentPermission::ALL
        .iter()
        .position(|mode| *mode == AgentPermission::ReadOnly)
        .unwrap();
    let area = app.hits.agent.menu[read_only].0;
    click(&mut app, area);
    assert_eq!(app.agent_permission().unwrap(), AgentPermission::ReadOnly);
    assert_eq!(
        app.agent.chat.input.text(),
        "Check the changes around this call."
    );

    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: if winc_i18n::locale() == winc_i18n::Locale::ZhCn {
            "修改 `src/settings.rs` 里的超时时间，然后运行测试。"
        } else {
            "Update the timeout in `src/settings.rs` and run the tests."
        }
        .into(),
    });
    let (turn, _) = app.agent.chat.begin();
    app.agent_update(
        turn,
        AgentEvent::Started(winc_editor::ai::ToolCall {
            id: "blocked-edit".into(),
            name: "edit_file".into(),
            arguments: r#"{"path":"src/settings.rs","old":"timeout: 10","new":"timeout: 30"}"#
                .into(),
        }),
    );
    let reason = winc_i18n::t!("agent-permissions-project-read-only");
    app.agent_update(
        turn,
        AgentEvent::Result {
            id: "blocked-edit".into(),
            status: ToolStatus::Blocked,
            wire: winc_editor::ai::ChatMessage::tool_result("blocked-edit", reason),
            output: reason.to_owned(),
        },
    );
    app.agent_update(
        turn,
        AgentEvent::FinalAnswer(winc_editor::ai::ChatMessage::new(
            "assistant",
            if winc_i18n::locale() == winc_i18n::Locale::ZhCn {
                "当前超时时间为 `10` 秒。项目处于只读模式。"
            } else {
                "The timeout is currently `10` seconds. The project is set to read-only."
            },
        )),
    );
    app.agent_update(turn, AgentEvent::Done);
    paint(&mut app);
    let card = app
        .hits
        .agent
        .history
        .iter()
        .find(|(_, action)| matches!(action, HistoryAction::Toggle(1)))
        .unwrap()
        .0;
    assert!(card.w > 250.0);
    shoot_if_asked(&mut app, "agent-project-permissions-blocked");
    let collapsed =
        crate::app::agent::history::row_blocks(&app.agent.chat.messages[1], false, false);
    assert!(
        matches!(collapsed.as_slice(), [winc_preview::markdown::Block::Paragraph(line)] if line.text == reason)
    );
    click(&mut app, card);
    paint(&mut app);
    let expanded =
        crate::app::agent::history::row_blocks(&app.agent.chat.messages[1], false, false);
    assert!(
        matches!(expanded.as_slice(), [winc_preview::markdown::Block::Paragraph(line), winc_preview::markdown::Block::Code { lang, text, .. }] if line.text == reason && lang == "json" && text.contains("src/settings.rs"))
    );
    app.toggle_agent_menu(AgentMenuKind::Permissions);
    shoot_if_asked(&mut app, "agent-project-permissions-menu");
}

#[test]
fn retry_status_shows_the_latest_reason_without_adding_messages() {
    use crate::app::agent::AgentEvent;
    use crate::layout::agent::HistoryAction;

    let mut app = blank_app(true);
    app.toggle_agent();
    app.terminal.width = 330.0;
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "检查最近一次提交的改动。".into(),
    });
    app.agent.chat.input.set_text("请留意错误处理");
    let (turn, _) = app.agent.chat.begin();
    let status = |app: &App| {
        app.hits
            .agent
            .history
            .iter()
            .position(|(_, a)| matches!(a, HistoryAction::RetryDetails))
    };
    app.agent_update(turn, AgentEvent::ModelRetry("连接中断".into()));
    paint(&mut app);
    assert!(status(&app).is_some());
    let reason = "服务暂时不可用\nHTTP 503";
    app.agent_update(turn, AgentEvent::ModelRetry(reason.into()));
    paint(&mut app);
    assert_eq!(app.agent.chat.messages.len(), 1);
    assert_eq!(app.agent.chat.input.text(), "请留意错误处理");
    let index = status(&app).unwrap();
    let bar = app.hits.agent.history[index].0;
    assert!(bar.y >= app.hits.agent.list.bottom() && bar.bottom() < app.hits.agent.field.y);
    shoot_if_asked(&mut app, "agent-retry-status-dark");
    app.activate_agent_history(index);
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string(),
        reason
    );
    app.agent_update(turn, AgentEvent::Delta("已恢复".into()));
    paint(&mut app);
    assert!(status(&app).is_none());
    app.agent_update(turn, AgentEvent::ModelRetry("重连".into()));
    app.stop_agent();
    paint(&mut app);
    assert!(status(&app).is_none());
}

#[test]
fn historical_prompt_action_opens_an_editable_branch_in_the_sidebar() {
    use crate::layout::agent::HistoryAction;
    let dir = sample_folder("agent-edit-history");
    let mut app = app_with(&dir, false);
    app.toggle_agent();
    app.terminal.width = 325.0;
    app.relayout();
    app.agent.chat.messages = vec![
        Message {
            role: Role::User,
            text: "先检查配置文件。".into(),
        },
        Message {
            role: Role::Assistant,
            text: "配置由 `load_config` 读取。".into(),
        },
        Message {
            role: Role::User,
            text: "把读取逻辑移到独立模块。".into(),
        },
        Message {
            role: Role::Assistant,
            text: "以下是模块拆分方案。".into(),
        },
    ];
    paint(&mut app);
    let area = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(rect, a)| matches!(a, HistoryAction::EditPrompt(2)).then_some(*rect))
        .unwrap();
    app.on_mouse_move(area.x + area.w / 2.0, area.y + area.h / 2.0);
    shoot_if_asked(&mut app, "agent-fork-prompt");
    // Moving the pointer can reveal the Copy action too, so use the live hit map.
    let hit = app
        .hits
        .agent
        .history
        .iter()
        .position(|(_, a)| matches!(a, HistoryAction::EditPrompt(2)))
        .unwrap();
    app.activate_agent_history(hit);
    assert_eq!(app.agent.chat.input.text(), "把读取逻辑移到独立模块。");
    assert_eq!(app.agent.chat.messages.len(), 2);
    assert_eq!(app.focus, crate::app::Focus::AgentInput);
    shoot_if_asked(&mut app, "agent-fork-draft");
    let _ = std::fs::remove_dir_all(dir);
}

/// 截图：打开的智能助手面板，含几条对话，供人工检查排版。
#[test]
#[ignore = "截图，手动运行"]
fn snapshot_agent_panel() {
    let dir = sample_folder("agent-shot");
    for (tag, dark) in [("light", false), ("dark", true)] {
        let mut app = app_with(&dir, dark);
        app.toggle_agent();
        app.agent.chat.messages.push(Message {
            role: Role::User,
            text: "看一下 src/main.rs 里做了什么".into(),
        });
        app.agent.chat.messages.push(Message {
            role: Role::Assistant,
            text: "我先读一下这个文件。\n<tool>{\"name\":\"read_file\",\"path\":\"src/main.rs\"}</tool>".into(),
        });
        app.agent.chat.messages.push(Message {
            role: Role::Tool(crate::app::agent::Activity {
                call: winc_editor::ai::ToolCall {
                    id: "c1".into(),
                    name: "read_file".into(),
                    arguments: r#"{"path":"src/main.rs"}"#.into(),
                },
                status: crate::app::agent::ToolStatus::Done,
                expanded: false,
                history: Default::default(),
            }),
            text: "1: fn main() {\n2:     println!(\"hello\");\n3: }".into(),
        });
        app.agent.chat.messages.push(Message {
            role: Role::Assistant,
            text: "### 入口函数\n\n`main` 将 **hello** 写到标准输出。\n\n```rust\nfn main() {\n    println!(\"hello\");\n}\n```".into(),
        });
        app.agent.chat.input.set_text("再帮我补一个单元测试");
        app.agent.chat.input.set_caret(usize::MAX, false);
        shoot(&mut app, &format!("agent-{tag}"));

        if let Role::Tool(activity) = &mut app.agent.chat.messages[2].role {
            activity.expanded = true;
        }
        shoot(&mut app, &format!("agent-expanded-{tag}"));
        if let Role::Tool(activity) = &mut app.agent.chat.messages[2].role {
            activity.expanded = false;
        }

        // 上下文占用的说明卡片。
        app.toggle_agent_menu(AgentMenuKind::Context);
        paint(&mut app);
        shoot(&mut app, &format!("agent-context-{tag}"));
        app.toggle_agent_menu(AgentMenuKind::Context);

        // 模型回答期间：右端的按键变成「停止」。
        let (_, cancel) = app.agent.chat.begin();
        paint(&mut app);
        shoot(&mut app, &format!("agent-running-{tag}"));
        cancel.cancel();
        app.agent.chat.cancel();

        app.terminal.width = 280.0;
        app.relayout();
        shoot(&mut app, &format!("agent-narrow-{tag}"));
        // 换到下方：与终端面板一样，拖动分隔条调整高度。
        app.move_aux_tab(AuxTab::Agent, false);
        paint(&mut app);
        shoot(&mut app, &format!("agent-bottom-{tag}"));

        app.move_aux_tab(AuxTab::Agent, true);
        app.terminal.width = 460.0;
        app.relayout();
        app.agent.chat.input.set_text("");
        app.agent.chat.messages = vec![
            Message { role: Role::User, text: "看看这次测试为什么失败。".into() },
            Message {
                role: Role::Tool(crate::app::agent::Activity {
                    call: winc_editor::ai::ToolCall { id: "test".into(), name: "run_command".into(),
                        arguments: r#"{"command":"cargo test"}"#.into() },
                    status: crate::app::agent::ToolStatus::Failed,
                    expanded: true,
                    history: Default::default(),
                }),
                text: format!("{}error[E0308]: mismatched types\n  expected u64, found usize\n",
                    "checking dependency\n".repeat(120)).into(),
            },
            Message { role: Role::Assistant, text: "### 类型不匹配\n\n测试将 `usize` 传给了接受 `u64` 的参数。可先检查转换是否成功。\n\n```rust\nlet count = u64::try_from(items.len())?;\n```".into() },
        ];
        app.find_agent_message("error[e0308]");
        shoot(&mut app, &format!("agent-log-{tag}"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 打开智能助手：它成为辅助栏里的一个标签，输入框有可点击的范围。
#[test]
fn the_agent_opens_as_an_auxiliary_tab_in_the_terminal_dock() {
    let dir = sample_folder("agent-panel-dock");
    let mut app = app_with(&dir, false);
    assert!(!app.agent.in_panel);

    app.toggle_agent();
    paint(&mut app);

    assert!(app.agent.open);
    assert!(app.agent.in_panel);
    assert!(app.agent_tab_shown());
    let dock = app.aux_tab_dock(AuxTab::Agent);
    assert!(app.aux_tabs_in(dock).contains(&AuxTab::Agent));
    assert_eq!(app.shown_aux_tab_in(dock), Some(AuxTab::Agent));
    assert!(
        app.hits.agent.field.w > 0.0 && app.hits.agent.field.h > 0.0,
        "输入框应当有可点击的范围"
    );

    // 再切换一次：标签收起，面板里不再有它。
    app.toggle_agent();
    paint(&mut app);
    assert!(!app.agent.in_panel);
    assert!(!app.aux_tabs_in(dock).contains(&AuxTab::Agent));
}

/// 换位置：与终端面板的辅助标签一样，把整个标签移到另一侧。
#[test]
fn the_agent_moves_to_the_other_dock() {
    let dir = sample_folder("agent-panel-move");
    let mut app = app_with(&dir, false);
    app.toggle_agent();
    paint(&mut app);

    let before = app.aux_tab_dock(AuxTab::Agent);
    app.move_aux_tab(AuxTab::Agent, !app.agent.right);
    paint(&mut app);

    assert_ne!(app.aux_tab_dock(AuxTab::Agent), before);
    assert!(app.agent_tab_shown());
}

#[test]
fn the_agent_picks_a_model_and_remembers_its_own_thinking_level() {
    use winc_config::{AiProtocol, AiProvider, ThinkingLevel};

    let dir = sample_folder("agent-panel-pick");
    let mut app = app_with(&dir, false);
    let mut provider = AiProvider::new(
        "测试服务商".into(),
        AiProtocol::ChatCompletions,
        "https://example.test/v1".into(),
    );
    provider.models = vec!["gpt-5.4".into(), "gpt-5-mini".into(), "gpt-4.1".into()];
    provider.model = Some("gpt-5.4".into());
    app.config.ai_providers.push(provider);

    app.toggle_agent();
    paint(&mut app);
    assert!(
        !app.hits
            .agent
            .pickers
            .iter()
            .any(|(_, kind)| *kind == AgentMenuKind::Skill)
    );

    app.toggle_agent_menu(AgentMenuKind::Model);
    paint(&mut app);
    assert_eq!(app.hits.agent.menu.len(), 3);
    app.set_agent_thinking(AgentThinking(ThinkingLevel::XHigh));
    assert_eq!(app.agent_thinking(), AgentThinking(ThinkingLevel::XHigh));
    app.set_agent_model("gpt-5-mini".into());
    assert_eq!(app.agent_thinking(), AgentThinking(ThinkingLevel::Default));
    assert!(
        app.agent_thinking_choices()
            .contains(&AgentThinking(ThinkingLevel::Minimal))
    );
    assert!(
        !app.agent_thinking_choices()
            .contains(&AgentThinking(ThinkingLevel::XHigh))
    );
    app.set_agent_thinking(AgentThinking(ThinkingLevel::XHigh));
    assert_eq!(app.agent_thinking(), AgentThinking(ThinkingLevel::Default));
    app.set_agent_thinking(AgentThinking(ThinkingLevel::Minimal));
    app.set_agent_model("gpt-5.4".into());
    assert_eq!(app.agent_thinking(), AgentThinking(ThinkingLevel::XHigh));
    app.set_agent_model("gpt-5-mini".into());
    assert_eq!(app.agent_thinking(), AgentThinking(ThinkingLevel::Minimal));

    app.set_agent_model("gpt-4.1".into());
    paint(&mut app);
    assert!(
        !app.hits
            .agent
            .pickers
            .iter()
            .any(|(_, kind)| *kind == AgentMenuKind::Thinking)
    );
}

#[test]
fn project_channels_are_persisted_and_provider_browsing_does_not_switch_them() {
    use crate::app::input::context_menu::{MenuCommand, MenuTarget};
    use winc_config::{AiProtocol, AiProvider, ThinkingLevel};
    use winc_layout::Setting;

    let dir = sample_folder("agent-project-channels");
    let other = sample_folder("agent-project-channels-other");
    let config_path = dir.join("user.json");
    let mut app = app_with(&dir, false);
    app.store.config_path = Some(config_path.clone());
    let mut first = AiProvider::new(
        "First".into(),
        AiProtocol::Responses,
        "https://one.example/v1".into(),
    );
    first.api_key = Some("first-test-key".into());
    first.model = Some("gpt-5.4".into());
    first.models = vec!["gpt-5.4".into(), "gpt-4.1".into()];
    let mut second = AiProvider::new(
        "Second".into(),
        AiProtocol::Messages,
        "https://two.example/v1".into(),
    );
    second.api_key = Some("second-test-key".into());
    second.model = Some("claude-opus-4-6".into());
    second.models = vec!["claude-opus-4-6".into(), "claude-sonnet-4-6".into()];
    app.config.ai_providers = vec![first, second];
    app.open_settings();

    app.open_context_menu(MenuTarget::AiProjectProvider, (10.0, 10.0));
    app.run_menu_command(MenuCommand::AiProjectProvider(1));
    app.settings_show_page(Setting::AiProviderBack.page());
    app.settings_open_menu(Setting::AiProviderItem("Second"));
    app.open_context_menu(MenuTarget::AiModelPick, (10.0, 10.0));
    assert!(app.menu_checked(MenuCommand::AiModelPick(0)));
    app.run_menu_command(MenuCommand::AiModelPick(1));
    for (role, index) in [("default", 1), ("review", 2), ("plan", 1), ("plan", 0)] {
        assert!(app.settings.listed.ai_roles.contains(&role));
        app.open_context_menu(MenuTarget::AiRole(role), (10.0, 10.0));
        app.run_menu_command(MenuCommand::AiRole(role, index));
        assert!(app.menu_checked(MenuCommand::AiRole(role, index)));
    }
    assert_eq!(app.ai_role_model("plan"), None);
    assert_eq!(app.ai_role_model("default"), Some("claude-opus-4-6"));
    assert_eq!(app.ai_role_model("review"), Some("claude-sonnet-4-6"));
    assert!(app.config.ai_providers[0].agent_roles.is_empty());
    shoot_if_asked(&mut app, "agent-role-models");
    app.settings_open_menu(Setting::AiModelItem(1));
    app.open_context_menu(MenuTarget::AiThinking, (10.0, 10.0));
    app.run_menu_command(MenuCommand::AiThinking(ThinkingLevel::Medium));
    assert_eq!(app.ai_settings_service().model(), Some("claude-sonnet-4-6"));
    assert_eq!(
        app.ai_settings_service().thinking_level(),
        ThinkingLevel::Medium
    );
    assert_eq!(app.agent_models(), ["gpt-5.4", "gpt-4.1"]);
    app.set_agent_model("claude-sonnet-4-6".into());
    assert_eq!(app.agent_model(), Some("gpt-5.4"));
    assert_eq!(app.agent_service().unwrap().key(), Some("first-test-key"));

    app.close_settings();
    app.open_folder_now(&other);
    app.select_project_ai_provider(2);
    assert_eq!(app.agent_service().unwrap().key(), Some("second-test-key"));
    let (saved, problems) = Config::load_from(&config_path);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        saved.ai_providers[1].agent_roles,
        app.config.ai_providers[1].agent_roles
    );
    let mut reopened = app_with(&dir, false);
    reopened.config = saved.clone();
    assert_eq!(reopened.agent_models(), ["gpt-5.4", "gpt-4.1"]);
    reopened.open_folder_now(&other);
    assert_eq!(
        reopened.agent_models(),
        ["claude-opus-4-6", "claude-sonnet-4-6"]
    );
    assert_eq!(
        reopened.agent_thinking(),
        AgentThinking(ThinkingLevel::Medium)
    );
    reopened.open_settings();
    reopened.settings_show_page(Setting::AiProviderBack.page());
    reopened.settings_open_menu(Setting::AiProviderItem("Second"));
    reopened.delete_ai_provider();
    assert!(reopened.agent_service().is_none());
    assert!(reopened.agent_models().is_empty());
}

/// 模型、思考级别和上下文都在输入框下面一行，输入框随行数长高。
#[test]
fn the_composer_holds_model_thinking_and_context() {
    use crate::app::agent::AgentMenuKind;

    let dir = sample_folder("agent-composer");
    let mut app = app_with(&dir, false);
    app.config.ai_model = Some("gpt-5.4".into());
    app.toggle_agent();
    paint(&mut app);

    let field = app.hits.agent.field;
    assert!(field.w > 0.0 && field.h > 0.0);
    assert!(app.hits.agent.send.w > 0.0, "输入框右端应当有发送按钮");
    let kinds: Vec<AgentMenuKind> = app
        .hits
        .agent
        .pickers
        .iter()
        .map(|(_, k)| *k)
        .filter(|k| *k != AgentMenuKind::Skill)
        .collect();
    // 审批、上下文、思考级别和模型都在文字区下面。
    assert_eq!(
        kinds,
        [
            AgentMenuKind::Sessions,
            AgentMenuKind::Actions,
            AgentMenuKind::ApprovalModes,
            AgentMenuKind::Context,
            AgentMenuKind::Thinking,
            AgentMenuKind::Model
        ]
    );
    for (rect, kind) in &app.hits.agent.pickers {
        if matches!(kind, AgentMenuKind::Sessions | AgentMenuKind::Actions) {
            continue;
        }
        assert!(rect.y >= field.bottom(), "选择按钮应当排在下方的操作行里");
    }

    // 输入框随行数长高，最多 8 行。
    let one = app.hits.agent.field.h;
    app.agent.chat.input.set_text("第一行\n第二行\n第三行");
    paint(&mut app);
    let three = app.hits.agent.field.h;
    assert!(three > one, "多行输入时输入框应当长高");
    app.agent.chat.input.set_text(&"行\n".repeat(30));
    paint(&mut app);
    assert_eq!(app.hits.agent.field.h, 8.0 * crate::view::area_line());
}

/// 上下文说明卡片：占用按消息估算，点开只有说明、没有可选项。
#[test]
fn the_agent_reports_its_context_usage() {
    use crate::app::agent::AgentMenuKind;

    let dir = sample_folder("agent-context");
    let mut app = app_with(&dir, false);
    app.toggle_agent();
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "你好，看一下这个项目".into(),
    });
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: "这是一个 Rust 项目。".into(),
    });
    paint(&mut app);

    let usage = app.agent_context();
    assert_eq!(usage.messages, 2);
    assert!(usage.tokens > 0);
    assert!(usage.limit > usage.tokens);

    app.toggle_agent_menu(AgentMenuKind::Context);
    paint(&mut app);
    assert!(app.hits.agent.menu.is_empty(), "上下文卡片没有可选的项");
    app.toggle_agent_menu(AgentMenuKind::Context);
    assert!(app.agent.menu.is_none());
}

/// 截图：AI 设置页的供应商一组，以及 Agent 面板打开模型菜单的样子。
#[test]
#[ignore = "截图，手动运行"]
fn snapshot_ai_providers() {
    use crate::app::agent::AgentMenuKind;
    use winc_config::{AiProtocol, AiProvider, ThinkingLevel};
    use winc_layout::{Setting, SettingsPage};

    let dir = sample_folder("ai-provider-shot");
    for (tag, dark) in [("light", false), ("dark", true)] {
        let mut app = app_with(&dir, dark);
        let mut provider = AiProvider::new(
            "OpenAI".into(),
            AiProtocol::Responses,
            "https://api.openai.com/v1".into(),
        );
        provider.models = vec!["gpt-5.4".into(), "gpt-5-mini".into(), "o3".into()];
        provider.model = Some("gpt-5.4".into());
        provider.select_thinking(ThinkingLevel::XHigh);
        app.config.ai_provider = Some(provider.name.clone());
        app.config.ai_providers.push(provider);
        app.open_settings();
        app.settings_show_page(SettingsPage::Ai);
        shoot(&mut app, &format!("settings-ai-{tag}"));
        app.settings_open_menu(Setting::AiProviderItem("OpenAI"));
        app.settings_open_menu(Setting::AiModelItem(0));
        app.settings.selected = Setting::AiThinkingProfile;
        app.settings_scroll_into_view();
        shoot(&mut app, &format!("settings-ai-models-{tag}"));

        app.close_settings();
        app.toggle_agent();
        app.toggle_agent_menu(AgentMenuKind::Model);
        paint(&mut app);
        shoot(&mut app, &format!("agent-menu-{tag}"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn sample_skills() -> Vec<crate::app::agent_skills::Skill> {
    use crate::app::agent_skills::Skill;
    vec![
        Skill {
            name: "commit".into(),
            description: "按仓库习惯写提交说明".into(),
            body: "先看 git diff，再写一条提交说明。".into(),
            tools: None,
        },
        Skill {
            name: "review".into(),
            description: "审查改动并给出意见".into(),
            body: "通读改动，指出风险。".into(),
            tools: Some(vec!["read_file".into(), "search_files".into()]),
        },
    ]
}

#[test]
fn entering_a_slash_filters_skills_and_selection_keeps_the_draft() {
    use winit::event::Ime;
    use winit::keyboard::{Key, NamedKey};

    let dir = sample_folder("agent-skills");
    let legacy = dir.join(".winc/skills/winc-fixture-old");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(legacy.join("SKILL.md"), "Old project skill.").unwrap();
    let skill = dir.join(".wicode/skills/winc-fixture");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(skill.join("SKILL.md"), "---\nname: winc-fixture\ndescription: Inspect this workspace\ntools: read_file, search_files\n---\nRead the project.").unwrap();
    let mut app = app_with(&dir, false);
    app.toggle_agent();
    app.terminal.width = 330.0;
    app.relayout();
    paint(&mut app);
    assert!(
        !app.hits
            .agent
            .pickers
            .iter()
            .any(|(_, kind)| *kind == AgentMenuKind::Skill)
    );
    assert!(app.agent.menu.is_none());

    app.focus = Focus::AgentInput;
    app.on_ime(Ime::Commit("/".into()));
    assert_eq!(
        app.agent.menu.map(|menu| menu.kind),
        Some(AgentMenuKind::Skill)
    );
    app.on_ime(Ime::Commit("winc-fixture".into()));
    paint(&mut app);
    assert_eq!(app.hits.agent.menu.len(), 1);
    let row = app.hits.agent.menu[0].0;
    assert!(row.bottom() < app.hits.agent.field.y);
    click(&mut app, (row.x + row.w / 2.0, row.y + row.h / 2.0));
    assert_eq!(app.agent.chat.input.text(), "/winc-fixture ");
    assert!(app.agent.menu.is_none());
    assert!(app.agent.chat.messages.is_empty());
    app.submit_agent();
    assert!(app.agent.chat.messages.is_empty());
    assert_eq!(
        app.agent_tools(
            app.agent
                .chat
                .skills
                .iter()
                .find(|s| s.name == "winc-fixture")
        )
        .len(),
        2
    );

    app.agent.chat.input.set_text("/");
    app.agent.chat.skills = sample_skills();
    app.toggle_agent_menu(AgentMenuKind::Skill);
    paint(&mut app);
    assert!(app.on_key_agent_skill(&Key::Named(NamedKey::ArrowDown)));
    assert_eq!(app.agent.skill_cursor, 1);
    assert!(app.on_key_agent_skill(&Key::Named(NamedKey::Tab)));
    assert_eq!(app.agent.chat.input.text(), "/skill:review ");
    app.on_ime(Ime::Commit("检查改动".into()));
    assert_eq!(app.agent.chat.input.text(), "/skill:review 检查改动");
    app.agent.chat.input.set_text("/");
    app.toggle_agent_menu(AgentMenuKind::Skill);
    assert!(app.on_key_agent_skill(&Key::Named(NamedKey::Escape)));
    assert!(app.agent.menu.is_none());
    assert_eq!(app.agent.chat.input.text(), "/");
}

/// 审批卡片：写文件和命令都要先批准，卡片上有允许/拒绝两个按钮。
#[test]
fn an_approval_card_offers_allow_and_deny() {
    use crate::app::agent::{Approval, DiffKind, DiffLine};

    let dir = sample_folder("agent-approval");
    let mut app = app_with(&dir, false);
    app.toggle_agent();
    app.agent.chat.approval = Some(Approval {
        call_id: "write".into(),
        ticket: 99_999,
        choices: vec![],
        tool: "write_file".into(),
        edit: None,
        elicitation: None,
        title: "写入文件".into(),
        detail: "src/main.rs".into(),
        diff: vec![
            DiffLine {
                kind: DiffKind::Removed,
                text: "fn main() {}".into(),
            },
            DiffLine {
                kind: DiffKind::Added,
                text: "fn main() { println!(\"hi\"); }".into(),
            },
        ],
    });
    paint(&mut app);
    assert_eq!(app.hits.agent.approval.len(), 2);
    assert!(app.hits.agent.approval.iter().any(|(_, allow)| *allow));
    assert!(app.hits.agent.approval.iter().any(|(_, allow)| !*allow));
    app.answer_agent_approval(false);
    assert!(app.agent.chat.approval.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// 截图：技能下拉和等待批准的卡片，供人工检查排版与可读性。
#[test]
#[ignore = "截图，手动运行"]
fn snapshot_agent_skills_and_approval() {
    use crate::app::agent::{AgentMenuKind, Approval, DiffKind, DiffLine};

    let dir = sample_folder("agent-skill-approval-shot");
    let core = dir.join("winc-core");
    let settings = dir.join("winc-settings");
    std::fs::create_dir_all(&core).unwrap();
    std::fs::create_dir_all(&settings).unwrap();
    for (tag, dark) in [("light", false), ("dark", true)] {
        let mut app = app_with(&core, dark);
        app.config.ai_model = Some("gpt-5.4".into());
        app.config.ai_thinking = Some(winc_config::ThinkingLevel::XHigh);
        app.toggle_agent();
        app.terminal.width = 330.0;
        app.relayout();
        app.agent.chat.skills = sample_skills();
        app.agent.chat.input.set_text("/");
        app.toggle_agent_menu(AgentMenuKind::Skill);
        shoot(&mut app, &format!("agent-skill-menu-{tag}"));

        app.toggle_agent_menu(AgentMenuKind::Skill);
        app.agent.chat.input.set_text("");
        app.agent.chat.messages.push(Message {
            role: Role::User,
            text: "让程序在启动时输出 hi，再补一个测试。".into(),
        });
        app.agent.chat.messages.push(Message {
            role: Role::Assistant,
            text: "我会先改入口函数，再验证输出。".into(),
        });
        app.agent.chat.messages.push(Message {
            role: Role::Tool(crate::app::agent::Activity {
                call: winc_editor::ai::ToolCall {
                    id: "write".into(),
                    name: "edit_file".into(),
                    arguments: r#"{"path":"src/main.rs"}"#.into(),
                },
                status: crate::app::agent::ToolStatus::Running,
                expanded: false,
                history: Default::default(),
            }),
            text: String::new().into(),
        });
        app.agent.chat.approval = Some(Approval {
            call_id: "write".into(),
            ticket: 1,
            choices: vec![],
            tool: "write_file".into(),
            edit: None,
            elicitation: None,
            title: "写入文件".into(),
            detail: "src/main.rs".into(),
            diff: vec![
                DiffLine {
                    kind: DiffKind::Removed,
                    text: "fn main() {}".into(),
                },
                DiffLine {
                    kind: DiffKind::Added,
                    text: "fn main() { println!(\"hi\"); }".into(),
                },
                DiffLine {
                    kind: DiffKind::Added,
                    text: "// 附带一个单元测试".into(),
                },
            ],
        });
        shoot(&mut app, &format!("agent-approval-{tag}"));
        let (edit, _) = app.agent.chat.begin();
        app.open_folder_now(&settings);
        app.show_agent_tab();
        app.agent.chat.messages.push(Message {
            role: Role::User,
            text: "解释配置加载的顺序".into(),
        });
        let (explain, _) = app.agent.chat.begin();
        app.agent_local_command("/tasks");
        let tasks = app.agent.tasks.visible();
        assert_eq!(tasks.len(), 2);
        assert!(tasks[0].waiting && tasks[0].target.turn == edit);
        assert!(!tasks[1].waiting && tasks[1].target.turn == explain);
        shoot(&mut app, &format!("agent-tasks-{tag}"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agent_history_expands_copies_code_and_scrolls_inside_a_narrow_sidebar() {
    use crate::app::agent::{Activity, ToolStatus};
    use crate::layout::agent::HistoryAction;
    let dir = sample_folder("agent-history-actions");
    let mut app = app_with(&dir, true);
    app.toggle_agent();
    app.terminal.width = 280.0;
    app.relayout();
    for _ in 0..20 {
        app.agent.chat.messages.push(Message {
            role: Role::User,
            text: "Earlier message".into(),
        });
    }
    app.agent.chat.messages.push(Message {
        role: Role::Tool(Activity {
            call: winc_editor::ai::ToolCall {
                id: "r".into(),
                name: "read_file".into(),
                arguments: r#"{"path":"src/lib.rs"}"#.into(),
            },
            status: ToolStatus::Done,
            expanded: false,
            history: Default::default(),
        }),
        text: "result".into(),
    });
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: "### Result\n\n```rust\nfn run() {}\n```".into(),
    });
    paint(&mut app);
    let toggle = app
        .hits
        .agent
        .history
        .iter()
        .position(|(_, a)| matches!(a, HistoryAction::Toggle(20)))
        .unwrap();
    let top = app.hits.agent.history[toggle].0.y;
    app.activate_agent_history(toggle);
    paint(&mut app);
    assert!(matches!(&app.agent.chat.messages[20].role, Role::Tool(a) if a.expanded));
    let (header, _) = app
        .hits
        .agent
        .history
        .iter()
        .find(|(_, a)| matches!(a, HistoryAction::Toggle(20)))
        .unwrap();
    assert!(
        (header.y - top).abs() < 1.0,
        "Expanding a tool should keep its heading in place"
    );
    let list = app.hits.agent.list;
    app.on_mouse_move(list.x + 40.0, list.y + 55.0);
    app.scroll_by_wheel(
        winit::event::MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(
            0.0, -10000.0,
        )),
        true,
    );
    paint(&mut app);
    let copy = app
        .hits
        .agent
        .history
        .iter()
        .position(|(_, a)| matches!(a,HistoryAction::Copy(_, s) if s.trim_end()=="fn run() {}"))
        .unwrap();
    app.activate_agent_history(copy);
    assert_eq!(app.clipboard_text().unwrap().trim_end(), "fn run() {}");
    app.scroll_by_wheel(winit::event::MouseScrollDelta::LineDelta(0.0, 3.0), false);
    assert!(app.agent.chat.scroll > 0.0);
    app.scroll_by_wheel(
        winit::event::MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(
            0.0, -10000.0,
        )),
        true,
    );
    assert_eq!(app.agent.chat.scroll, 0.0);
    let pickers = &app.hits.agent.pickers;
    for (i, (a, _)) in pickers.iter().enumerate() {
        for (b, _) in pickers.iter().skip(i + 1) {
            let overlap = a.intersect(*b);
            assert!(
                overlap.w <= 0.0 || overlap.h <= 0.0,
                "Controls overlap: {a:?} {b:?}"
            );
        }
    }
}

#[test]
fn long_history_keeps_the_visible_message_anchored_with_bounded_layout() {
    use crate::app::agent::{Activity, ToolStatus};
    use crate::layout::agent::HistoryAction;

    let dir = sample_folder("agent-large-history");
    let mut app = app_with(&dir, true);
    app.toggle_agent();
    for i in 0..10_000 {
        let message = if i == 1500 {
            Message {
                role: Role::Tool(Activity {
                    call: winc_editor::ai::ToolCall {
                        id: "found".into(),
                        name: "read_file".into(),
                        arguments: r#"{"path":"src/main.rs"}"#.into(),
                    },
                    status: ToolStatus::Done,
                    expanded: false,
                    history: Default::default(),
                }),
                text: "fn located() {}".into(),
            }
        } else {
            Message {
                role: Role::Assistant,
                text: format!("### 第 {i} 条\n\n```rust\nlet value = {i};\n```").into(),
            }
        };
        app.agent.chat.messages.push(message);
    }
    let start = std::time::Instant::now();
    paint_once(&mut app);
    let first_paint = start.elapsed();
    let initial_rows = app.agent.chat.layout.cached_rows();
    assert!(initial_rows < 100);
    assert!(app.hits.agent.history.iter().any(|(_, a)| {
        matches!(a, HistoryAction::Copy(_, code) if code.trim() == "let value = 9999;")
    }));
    app.agent.chat.layout.reveal(1500);
    paint_once(&mut app);
    let tool = |app: &App| {
        app.hits
            .agent
            .history
            .iter()
            .enumerate()
            .find(|(_, (_, a))| matches!(a, HistoryAction::Toggle(1500)))
            .map(|(i, (r, _))| (i, r.y))
            .unwrap()
    };
    let (hit, y) = tool(&app);
    app.activate_agent_history(hit);
    paint_once(&mut app);
    assert!((tool(&app).1 - y).abs() < 1.0);
    assert!(app.hits.agent.history.iter().any(|(_, a)| {
        matches!(a, HistoryAction::Copy(_, code) if code.trim() == "fn located() {}")
    }));
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: "A new reply".into(),
    });
    paint_once(&mut app);
    assert!((tool(&app).1 - y).abs() < 1.0);
    assert!(app.agent.chat.layout.cached_rows() < 100);
    app.agent.chat.scroll = app.agent.chat.scroll_max;
    paint_once(&mut app);
    assert!(app.hits.agent.history.iter().any(|(_, a)| {
        matches!(a, HistoryAction::Copy(_, code) if code.trim() == "let value = 0;")
    }));
    let latest = app
        .hits
        .agent
        .history
        .iter()
        .position(|(_, a)| matches!(a, HistoryAction::Latest))
        .unwrap();
    app.activate_agent_history(latest);
    paint_once(&mut app);
    assert_eq!(app.agent.chat.scroll, 0.0);
    assert!(
        !app.hits
            .agent
            .history
            .iter()
            .any(|(_, a)| matches!(a, HistoryAction::Latest))
    );
    assert!(app.hits.agent.history.iter().any(|(_, a)| {
        matches!(a, HistoryAction::Copy(_, code) if code.trim() == "let value = 9999;")
    }));
    eprintln!("10,000 messages: first frame {first_paint:?}, {initial_rows} rows typeset");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn folding_copying_and_opening_a_long_tool_result_preserve_the_full_source() {
    use crate::app::agent::{Activity, ToolStatus};
    use crate::layout::agent::HistoryAction;

    let dir = sample_folder("agent-long-tool-output");
    let mut app = app_with(&dir, false);
    app.toggle_agent();
    let source = format!("{}// 最后一行\n", "fn example() {}\n".repeat(250));
    app.agent.chat.messages.push(Message {
        role: Role::Tool(Activity {
            call: winc_editor::ai::ToolCall {
                id: "long".into(),
                name: "read_file".into(),
                arguments: r#"{"path":"src/main.rs"}"#.into(),
            },
            status: ToolStatus::Done,
            expanded: true,
            history: Default::default(),
        }),
        text: source.clone().into(),
    });
    paint(&mut app);
    let expanded = app.agent.chat.scroll_max;
    app.agent.chat.scroll = expanded;
    paint(&mut app);
    let hit = |app: &App, matches: &dyn Fn(&HistoryAction) -> bool| {
        app.hits
            .agent
            .history
            .iter()
            .position(|(r, a)| r.h > 0.0 && r.w > 0.0 && matches(a))
            .unwrap()
    };
    app.activate_agent_history(hit(&app, &|a| matches!(a, HistoryAction::ToggleCode(0, 1))));
    paint(&mut app);
    assert!(app.agent.chat.scroll_max < expanded);
    assert!(app.agent.chat.folded_code[&0].contains(&1));
    app.activate_agent_history(hit(
        &app,
        &|a| matches!(a, HistoryAction::Copy(_, text) if **text == source),
    ));
    assert_eq!(app.clipboard_text().unwrap(), source);
    app.activate_agent_history(hit(&app, &|a| {
        matches!(
            a,
            HistoryAction::OpenCode {
                row: 0,
                block: 1,
                ..
            }
        )
    }));
    let doc = app.editor.active().unwrap();
    assert_eq!(doc.text().rope().unwrap().to_string(), source);
    assert_eq!(doc.highlighter.language().id, "rust");
    assert!(doc.readonly_reason().is_some());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn find_in_chat_preserves_the_draft_and_wraps_through_live_markdown_and_tool_matches() {
    use crate::app::agent::{Activity, ToolStatus};
    use crate::layout::agent::HistoryAction;
    use winc_keymap::Action;

    let dir = sample_folder("agent-find-message");
    let mut app = app_with(&dir, false);
    app.toggle_agent();
    app.terminal.width = 280.0;
    app.relayout();
    app.agent.chat.messages = vec![
        Message {
            role: Role::Assistant,
            text: format!(
                "{}\n```rust\nlet needle = 42;\n```",
                "Earlier paragraph.\n\n".repeat(90)
            )
            .into(),
        },
        Message {
            role: Role::Tool(Activity {
                call: winc_editor::ai::ToolCall {
                    id: "read".into(),
                    name: "read_file".into(),
                    arguments: r#"{"path":"src/中文.rs"}"#.into(),
                },
                status: ToolStatus::Done,
                expanded: false,
                history: Default::default(),
            }),
            text: format!("{}fn needle() {{}}\n", "line\n".repeat(90)).into(),
        },
    ];
    app.agent.chat.folded_code.entry(1).or_default().insert(1);
    app.agent.chat.input.set_text("保留未发送的问题");
    assert!(app.run_action(Action::Find));
    assert_eq!(app.bars.prompt_kind, crate::app::PromptKind::AgentHistory);
    app.bars.goto_input.as_mut().unwrap().set_text("NEEDLE");
    app.submit_prompt();
    assert_eq!(app.focus, crate::app::Focus::AgentInput);
    assert_eq!(app.agent.chat.input.text(), "保留未发送的问题");
    let row = |app: &App| {
        app.agent
            .chat
            .layout
            .search
            .as_ref()
            .unwrap()
            .active
            .unwrap()
            .row
    };
    let press = |app: &mut App, target: fn(&HistoryAction) -> bool| {
        paint_once(app);
        let rect = app
            .hits
            .agent
            .history
            .iter()
            .find(|(_, a)| target(a))
            .unwrap()
            .0;
        click(app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    };
    paint_once(&mut app);
    let layout = &app.agent.chat.layout;
    let match_y = layout.rows[&0].match_y.unwrap();
    let view_y = match_y - (app.agent.chat.scroll_max - app.agent.chat.scroll);
    assert!(match_y > app.hits.agent.list.h);
    assert!((0.0..app.hits.agent.list.h).contains(&view_y));
    assert_eq!(row(&app), 0);
    press(&mut app, |a| matches!(a, HistoryAction::NextMatch));
    assert_eq!(row(&app), 1);
    assert!(matches!(&app.agent.chat.messages[1].role, Role::Tool(t) if t.expanded));
    assert!(!app.agent.chat.folded_code.contains_key(&1));
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "new needle".into(),
    });
    press(&mut app, |a| matches!(a, HistoryAction::NextMatch));
    assert_eq!(row(&app), 2);
    press(&mut app, |a| matches!(a, HistoryAction::NextMatch));
    assert_eq!(row(&app), 0);
    press(&mut app, |a| matches!(a, HistoryAction::PreviousMatch));
    assert_eq!(row(&app), 2);
    press(&mut app, |a| matches!(a, HistoryAction::CloseSearch));
    assert!(app.agent.chat.layout.search.is_none());
    assert!(app.agent_local_command("/find 中文.rs"));
    assert_eq!(row(&app), 1);
    assert!(app.agent_local_command("/find missing"));
    assert!(app.agent.chat.layout.search.is_none());
    assert_eq!(app.agent.chat.messages.len(), 3);
    let _ = std::fs::remove_dir_all(dir);
}
