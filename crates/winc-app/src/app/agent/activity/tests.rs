use super::*;
use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
use crate::layout::agent::HistoryAction;

fn message(role: Role, text: &str) -> Message {
    Message {
        role,
        text: text.to_owned().into(),
    }
}

fn tool(name: &str, path: &str, status: ToolStatus, output: &str) -> Message {
    let key = if name == "run_command" {
        "command"
    } else {
        "path"
    };
    message(
        Role::Tool(Activity {
            call: ai::ToolCall {
                id: path.to_owned(),
                name: name.to_owned(),
                arguments: Json::object([(key, Json::String(path.to_owned()))]).compact(),
            },
            status,
            expanded: false,
            history: Default::default(),
        }),
        output,
    )
}

fn open(project: &Path, state: &Path, dark: bool) -> App {
    let mut app = blank_app(dark);
    app.store.state_path = Some(state.join("state.json"));
    app.open_folder_now(project);
    app.toggle_agent();
    app.terminal.width = 330.0;
    app.relayout();
    app
}

pub(in crate::app::agent) fn toggle_group(app: &mut App, row: usize) {
    paint(app);
    let rect = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(r, a)| {
            (r.h > 0.0 && matches!(a, HistoryAction::ToggleGroup(i) if *i == row)).then_some(*r)
        })
        .unwrap();
    click(app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
    paint(app);
}

#[test]
fn mixed_completed_steps_fold_without_hiding_failures_and_reopen_with_the_same_preferences() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut app = open(project.path(), state.path(), false);
    app.agent.chat.messages = vec![
        message(Role::User, "配置从哪里加载？测试失败的原因是什么？"),
        tool("read_file", "src/main.rs", ToolStatus::Done, "fn main() {}"),
        tool(
            "edit_file",
            "src/config.rs",
            ToolStatus::Done,
            "fn load_config() {}",
        ),
        tool(
            "run_command",
            "cargo fmt --check",
            ToolStatus::Done,
            "fn fixture() {}",
        ),
        tool(
            "web_search",
            "Rust compiler docs",
            ToolStatus::Done,
            "Search result",
        ),
        tool(
            "run_command",
            "cargo test",
            ToolStatus::Failed,
            "error[E0425]: cannot find value `config`\nexit 101",
        ),
        message(
            Role::Assistant,
            "### 配置入口\n\n`main.rs` 调用 **load_config** 读取配置。测试缺少 `config` 变量。\n\n```rust\nlet config = load_config()?;\n```",
        ),
        tool(
            "run_command",
            "git status --short",
            ToolStatus::Done,
            "Working tree status",
        ),
    ];
    paint(&mut app);
    let group = |app: &App| app.agent.chat.layout.groups.at(2).unwrap();
    assert_eq!(
        (group(&app).start, group(&app).end, group(&app).open),
        (1, 5, false)
    );
    assert_eq!(
        group(&app).steps().collect::<Vec<_>>(),
        [
            (StepKind::Read, 1),
            (StepKind::Edit, 1),
            (StepKind::Command, 1),
            (StepKind::Web, 1)
        ]
    );
    assert!(!app.agent.chat.layout.rows.contains_key(&2));
    assert!(!app.agent.chat.layout.rows.contains_key(&4));
    assert!(
        app.hits
            .agent
            .history
            .iter()
            .any(|(_, a)| matches!(a, HistoryAction::Toggle(5)))
    );
    assert!(
        app.agent.chat.layout.rows[&5]
            .sections
            .iter()
            .any(|s| s.text.contains("cannot find value"))
    );
    assert!(app.agent.chat.layout.rows[&7].sections.is_empty());
    shoot_if_asked(&mut app, "agent-collapsed-steps-light");
    toggle_group(&mut app, 1);
    assert!(group(&app).open);
    assert!(
        app.hits
            .agent
            .history
            .iter()
            .any(|(_, a)| matches!(a, HistoryAction::Toggle(3)))
    );
    assert!(app.agent_local_command("/find fixture"));
    paint(&mut app);
    assert!(app.agent.chat.layout.rows[&3].match_y.is_some());
    app.agent.chat.layout.search = None;
    toggle_group(&mut app, 1);
    assert!(!group(&app).open);
    app.write_agent_chat().unwrap();
    let id = app.agent.chat.session_id().to_owned();
    drop(app);
    let mut app = open(project.path(), state.path(), true);
    app.open_agent_chat(&id).unwrap();
    paint(&mut app);
    assert!(!group(&app).open);
    assert!(matches!(&app.agent.chat.messages[3].role, Role::Tool(t) if t.expanded));
    shoot_if_asked(&mut app, "agent-collapsed-steps-dark");
    assert!(app.agent_local_command("/find fixture"));
    paint(&mut app);
    assert!(group(&app).open);
    assert!(app.agent.chat.layout.rows[&3].match_y.is_some());
    shoot_if_asked(&mut app, "agent-expanded-steps-dark");
}

#[test]
fn partial_listing_requires_a_single_read_and_evidence_of_directory_output() {
    let unread = |script, output| {
        let Role::Tool(activity) = tool("run_command", script, ToolStatus::Failed, output).role
        else {
            unreachable!()
        };
        activity.unread_after_listing(output)
    };
    let listing = "total 8\n-rw-r--r--  1 user staff 6148 Dec 19 15:34 .DS_Store\n\nexit 1";
    let script = "ls -la && cat package.json 2>/dev/null";
    assert_eq!(unread(script, listing).as_deref(), Some("package.json"));
    assert_eq!(
        unread("ls -a -lh .&&cat 'docs/我的 文件' 2> /dev/null", listing).as_deref(),
        Some("docs/我的 文件")
    );
    assert_eq!(
        unread(
            "ls && cat a",
            "b\n[stderr]\ncat: a: Permission denied\nexit 1"
        )
        .as_deref(),
        Some("a")
    );
    for script in [
        "ls -la",
        "ls -la && cat x",
        "ls -la broken && cat x 2>/dev/null",
        "ls -la && cat a b 2>/dev/null",
        "ls && cat $(pwd) 2>/dev/null",
        "ls && false && cat x 2>/dev/null",
        "ls | cat x 2>/dev/null",
        "ls && cat x 2>/dev/null; false",
        "ls && cat x 2>/dev/null && false",
    ] {
        assert_eq!(unread(script, listing), None, "{script}");
    }
    for output in [
        "\nexit 1",
        "total 8\nexit ?",
        "total 8\nexit 2",
        "total 8\nexit 0",
        "total 8\n[stderr]\nls: .: Permission denied\nexit 1",
    ] {
        assert_eq!(unread(script, output), None, "{output}");
    }
}

#[test]
fn automatic_approval_stays_silent_and_partial_listing_preserves_the_log() {
    let mut app = blank_app(true);
    app.new_agent_editor_chat();
    let script = "ls -la && cat package.json 2>/dev/null";
    let output = "total 8\n-rw-r--r--  1 user staff 6148 Dec 19 15:34 .DS_Store\n\nexit 1";
    let mut row = tool("run_command", script, ToolStatus::Failed, output);
    let Role::Tool(activity) = &mut row.role else {
        unreachable!()
    };
    activity.history.approved_automatically = true;
    activity.history.model_approved = true;
    app.agent.chat.messages = vec![message(Role::User, "看看项目里有什么。"), row];
    shoot_if_asked(&mut app, "agent-partial-listing");
    let sections = &app.agent.chat.layout.rows[&1].sections;
    assert_eq!(sections.len(), 1);
    assert_eq!(
        sections[0].text,
        t!("agent-listed-unread", path = "package.json")
    );
    let rect = app
        .hits
        .agent
        .history
        .iter()
        .find(|(_, a)| matches!(a, HistoryAction::Toggle(1)))
        .unwrap()
        .0;
    click(&mut app, (rect.x + 12.0, rect.y + rect.h / 2.0));
    shoot_if_asked(&mut app, "agent-partial-listing-expanded");
    let row = &app.agent.chat.messages[1];
    assert!(
        matches!(&row.role, Role::Tool(t) if t.expanded && t.status == ToolStatus::Failed && t.history.model_approved)
    );
    let blocks = history::row_blocks(row, false, false);
    assert_eq!(blocks.len(), 2);
    assert!(matches!(&blocks[1], winc_preview::markdown::Block::Code {text, ..} if text == output));
    for model in [false, true] {
        let mut done = tool("run_command", "ls", ToolStatus::Done, "a\nexit 0");
        let Role::Tool(t) = &mut done.role else {
            unreachable!()
        };
        t.history.approved_automatically = true;
        t.history.model_approved = model;
        assert!(history::row_blocks(&done, false, false).is_empty());
        assert_eq!(history::row_blocks(&done, false, true).len(), 2);
    }
}

#[test]
fn a_large_group_skips_hidden_layout_and_ends_at_live_or_failed_steps() {
    let mut app = blank_app(false);
    app.toggle_agent();
    let chat = &mut app.agent.chat;
    chat.messages = (0..10_000)
        .map(|i| tool("read_file", &format!("{i}.rs"), ToolStatus::Done, "ok"))
        .collect();
    for (name, state) in [
        ("read_file", ToolStatus::Running),
        ("read_file", ToolStatus::Failed),
        ("list_files", ToolStatus::Done),
        ("list_files", ToolStatus::Done),
        ("write_file", ToolStatus::Done),
        ("write_file", ToolStatus::Done),
    ] {
        chat.messages.push(tool(name, name, state, "output"));
    }
    paint(&mut app);
    let layout = &app.agent.chat.layout;
    assert_eq!(layout.groups.at(9_999).unwrap().end, 10_000);
    assert_eq!(layout.offsets[1], layout.offsets[10_000]);
    assert!(layout.cached_rows() < 20);
    assert!(layout.groups.at(10_000).is_none());
    assert!(layout.groups.at(10_001).is_none());
    assert_eq!(
        layout
            .groups
            .at(10_005)
            .unwrap()
            .steps()
            .collect::<Vec<_>>(),
        [(StepKind::List, 2), (StepKind::Edit, 2)]
    );
    let chat = &mut app.agent.chat;
    chat.update(AgentEvent::Result {
        id: "read_file".into(),
        status: ToolStatus::Done,
        wire: ChatMessage::new("assistant", ""),
        output: "now complete".into(),
    });
    paint(&mut app);
    assert_eq!(app.agent.chat.layout.groups.at(10_000).unwrap().start, 0);
    assert!(app.agent.chat.layout.groups.at(10_001).is_none());
}
