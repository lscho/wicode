//! 交互请求通过真实管道的应用测试。

use winc_editor::Command;

use super::*;

/// 等到语言服务器完成初始化和文档登记。
pub(super) fn ready(name: &str) -> (App, PathBuf, PathBuf) {
    let (app, dir, key, trace) = server_app(name, false);
    (attach(app, key), dir, trace)
}

/// 启动服务器，等到文档登记后把光标放在 `main` 之后。
pub(super) fn attach(mut app: App, key: ServerKey) -> App {
    app.enable_lsp(key);
    wait_for(&mut app, |app| app.editor.active().unwrap().lsp_attached());
    app.jump_to(0, 7, 0);
    paint(&mut app);
    app
}

/// 返回服务器收到的 `method` 请求数。
pub(super) fn count(trace: &Path, method: &str) -> usize {
    methods(trace).iter().filter(|m| *m == method).count()
}

/// 保持快速打开和输入不变，重启时清掉旧符号，新进程就绪后自动补查。
#[test]
fn workspace_symbols_follow_a_restarted_server() {
    let (app, dir, key, trace) = server_app("lsp-symbols-restart", false);
    let mut app = attach(app, key.clone());
    app.open_picker();
    app.overlays.picker.input.set_text("#main");
    app.picker_refresh();
    app.lsp_feature_tick(Instant::now());
    wait_for(&mut app, |app| app.workspace_symbol_row(0).is_some());
    app.stop_lsp(&key, true);
    assert!(app.overlays.picker.hits.is_empty());
    wait_for(&mut app, |app| {
        starts(&trace) == 2 && app.editor.active().unwrap().lsp_attached()
    });
    app.lsp_feature_tick(Instant::now());
    wait_for(&mut app, |app| app.workspace_symbol_row(0).is_some());
    assert_eq!(count(&trace, "workspace/symbol"), 2);
    finish_server_fixture(app, dir);
}

/// 确认不带版本的工作区编辑在文档有尚未发送的修改时被拒绝，并向服务器报告失败。
#[test]
fn lsp_unversioned_workspace_edit_requires_synced_document() {
    let (mut app, dir, trace) = ready("lsp-stale-edit");
    show_actions(&mut app);
    app.run_menu_command(MenuCommand::LspApplyAction(0));
    wait_for(&mut app, |_| {
        methods(&trace)
            .iter()
            .any(|method| method == "workspace/executeCommand")
    });
    // 服务器在 0.5 秒后发出编辑；此前插入的内容尚未发送，编辑的范围依据的是旧文本。
    app.jump_to(0, 0, 0);
    app.run(Command::Insert("x".into()));
    std::thread::sleep(Duration::from_secs(1));
    wait_for(&mut app, |_| {
        std::fs::read_to_string(&trace)
            .unwrap_or_default()
            .contains(r#""id":"apply-1","result":{"applied":false"#)
    });
    assert!(text(&app).starts_with("xfn main("));
    finish_server_fixture(app, dir);
}

/// 通过实际命令显示快速修复菜单。
pub(super) fn show_actions(app: &mut App) {
    app.show_lsp_actions();
    wait_for(app, |app| app.overlays.context_menu.is_some());
}

/// 返回当前测试文档的全文。
pub(super) fn text(app: &App) -> String {
    app.editor
        .active()
        .unwrap()
        .text()
        .rope()
        .unwrap()
        .to_string()
}

#[test]
fn agent_symbol_requests_use_the_attached_document_without_moving_the_caret() {
    use crate::app::agent::{
        AgentEvent,
        symbols::{Operation, Query},
    };
    use winc_lsp::{HierarchyDirection as Direction, InteractiveResponse, Response};
    let (mut app, dir, trace) = ready("lsp-agent-symbols");
    let (turn, _) = app.agent.chat.begin();
    let doc = app.editor.active().unwrap();
    let (id, revision, selection) = (doc.id, doc.revision, doc.selection);
    let path = doc.path.clone().unwrap();
    for operation in [
        Operation::Outline,
        Operation::Definition,
        Operation::References,
        Operation::Hierarchy(Direction::IncomingCalls),
        Operation::Hierarchy(Direction::OutgoingCalls),
        Operation::Hierarchy(Direction::Supertypes),
        Operation::Hierarchy(Direction::Subtypes),
    ] {
        let (reply, received) = std::sync::mpsc::channel();
        app.agent_update(
            turn,
            AgentEvent::SymbolQuery(Query {
                doc: id,
                path: path.clone(),
                revision,
                operation,
                offset: 3,
                reply,
            }),
        );
        let mut result = None;
        wait_for(&mut app, |_| {
            result = received.try_recv().ok();
            result.is_some()
        });
        let (encoding, response) = result.unwrap();
        assert_eq!(encoding, winc_lsp::PositionEncoding::Utf16);
        match response {
            Response::Interactive(InteractiveResponse::Symbols(items)) => {
                assert_eq!(items[0].name, "Server symbol")
            }
            Response::Definition(items) | Response::References(items) => assert!(!items.is_empty()),
            Response::Interactive(InteractiveResponse::Hierarchy(result)) => {
                assert!(!result.truncated);
                let entries = result.entries;
                assert_eq!(entries.len(), 2);
                assert_eq!(entries[0].name, "first-related");
                assert_eq!(entries[1].name, "second-related");
                let related = winc_lsp::file_uri(&dir.join("related.rs")).unwrap();
                for entry in &entries {
                    assert_eq!(entry.location.uri, related);
                }
                match operation {
                    Operation::Hierarchy(Direction::IncomingCalls) => {
                        assert_eq!(entries[0].caller_uri.as_deref(), Some(related.as_str()));
                        assert_eq!(entries[0].call_sites.len(), 1);
                    }
                    Operation::Hierarchy(Direction::OutgoingCalls) => {
                        assert_eq!(entries[0].caller_uri, winc_lsp::file_uri(&path));
                        assert_eq!(entries[1].caller_uri.as_deref(), Some(related.as_str()));
                        assert_eq!(entries[1].call_sites.len(), 1);
                    }
                    _ => assert!(entries.iter().all(|entry| entry.call_sites.is_empty())),
                }
            }
            _ => panic!("unexpected result"),
        }
        assert_eq!(app.editor.active().unwrap().selection, selection);
    }
    let trace = methods(&trace);
    for method in [
        "textDocument/documentSymbol",
        "textDocument/definition",
        "textDocument/references",
        "textDocument/prepareCallHierarchy",
        "textDocument/prepareTypeHierarchy",
        "callHierarchy/incomingCalls",
        "callHierarchy/outgoingCalls",
        "typeHierarchy/supertypes",
        "typeHierarchy/subtypes",
    ] {
        assert!(trace.iter().any(|s| s == method));
    }
    app.agent_update(turn, AgentEvent::Done);
    finish_server_fixture(app, dir);
}
