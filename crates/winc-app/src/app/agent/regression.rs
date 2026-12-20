use super::*;
use std::fs;
use tempfile::tempdir;

fn call(name: &str, args: Json) -> ai::ToolCall {
    ai::ToolCall {
        id: "sample".into(),
        name: name.into(),
        arguments: args.compact(),
    }
}
fn write(path: &str, content: &str) -> ai::ToolCall {
    call(
        "write_file",
        Json::object([
            ("path", Json::String(path.into())),
            ("content", Json::String(content.into())),
        ]),
    )
}

#[test]
fn isolated_chat_reopens_in_its_checkout_and_hands_off_only_reviewed_files() {
    let tmp = tempdir().unwrap();
    let parent = tmp.path().canonicalize().unwrap();
    let repo = parent.join("repository");
    let project = repo.join("project");
    fs::create_dir_all(&project).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    git(&["init", "-q"]);
    fs::write(project.join("lib.txt"), "original\n").unwrap();
    fs::write(repo.join("outside"), "initial\n").unwrap();
    fs::write(project.join(".gitignore"), "ignored\n").unwrap();
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
        "commit",
        "-qm",
        "start",
    ]);
    fs::write(project.join("lib.txt"), "staged\n").unwrap();
    git(&["add", "project/lib.txt"]);
    fs::write(project.join("lib.txt"), "working\n").unwrap();
    fs::write(project.join("new file"), "new\n").unwrap();
    fs::write(project.join("ignored"), "private\n").unwrap();
    fs::write(repo.join("outside"), "local-only\n").unwrap();
    let staged = git(&["diff", "--cached", "--binary"]);
    let head = git(&["rev-parse", "HEAD"]);
    let mut app = App::for_test(
        winc_editor::Editor::default(),
        winc_config::Config::default(),
    );
    fs::create_dir(parent.join("state")).unwrap();
    app.store.state_path = Some(parent.join("state/state.json"));
    app.open_folder_now(&project);
    app.open_path(&project.join("lib.txt"));
    app.agent_local_command("/worktree");
    let tree = app.agent.chat.worktree.clone().expect("isolated chat");
    assert!(
        tree.validate(&project).is_ok(),
        "{:?}",
        app.agent.chat.messages
    );
    assert_eq!(app.agent_root(), Some(tree.cwd.as_path()));
    let reservation = tree.reserve(&project).unwrap();
    app.agent_local_command("/fork");
    assert_eq!(app.agent_root(), Some(tree.cwd.as_path()));
    assert_eq!(
        tree.reserve(&project).unwrap_err(),
        t!("agent-worktree-busy")
    );
    drop(reservation);
    assert_eq!(
        fs::read_to_string(tree.checkout.join("outside")).unwrap(),
        "initial\n"
    );
    assert_eq!(
        fs::read_to_string(tree.cwd.join("new file")).unwrap(),
        "new\n"
    );
    assert!(!tree.cwd.join("ignored").exists());
    assert!(app.agent_buffers().is_empty());
    let files = Files::open(&tree.cwd, app.agent_buffers()).unwrap();
    let edit = files.prepare(&write("lib.txt", "agent\n")).unwrap();
    assert!(matches!(app.apply_open_agent_edit(&edit), Decision::Allow));
    files.commit(&edit).unwrap();
    let context = app.collect_agent_context("@lib.txt").unwrap();
    assert!(context.text.contains("agent\n") && !context.text.contains("Active file"));
    assert_eq!(
        context::file_link(app.agent_root().unwrap(), "lib.txt:1")
            .unwrap()
            .0,
        tree.cwd.join("lib.txt")
    );
    fs::write(tree.cwd.join("binary"), [0, 128, 255]).unwrap();
    fs::write(tree.checkout.join("outside"), "separate\n").unwrap();
    assert_eq!(
        fs::read_to_string(project.join("lib.txt")).unwrap(),
        "working\n"
    );
    app.agent_local_command("/rename Isolated");
    app.agent_local_command("/fork");
    let fork = app.agent.chat.worktree.clone().unwrap();
    assert_ne!(tree.checkout, fork.checkout);
    assert_eq!(
        fs::read_to_string(fork.cwd.join("lib.txt")).unwrap(),
        "agent\n"
    );
    fs::write(fork.cwd.join("lib.txt"), "fork only\n").unwrap();
    app.agent_local_command("/sessions Isolated");
    app.choose_agent_chat(2);
    assert_eq!(app.agent_root(), Some(tree.cwd.as_path()));
    app.agent_local_command("/worktree diff");
    assert!(
        app.editor
            .active()
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string()
            .contains("GIT binary patch")
    );
    fs::write(tree.cwd.join("lib.txt"), "after preview\n").unwrap();
    app.agent_local_command("/worktree apply");
    assert_eq!(
        app.agent.chat.messages.last().unwrap().text,
        t!("agent-worktree-review-again")
    );
    assert_eq!(
        fs::read_to_string(project.join("lib.txt")).unwrap(),
        "working\n"
    );
    assert!(!project.join("binary").exists());
    fs::write(tree.cwd.join("lib.txt"), "agent\n").unwrap();
    app.agent_local_command("/worktree diff");
    fs::write(project.join("lib.txt"), "newer edit\n").unwrap();
    app.agent_local_command("/worktree apply");
    assert_eq!(
        fs::read_to_string(project.join("lib.txt")).unwrap(),
        "newer edit\n"
    );
    assert!(
        !project.join("binary").exists(),
        "{:?}\n{}",
        app.agent.chat.messages,
        app.editor.active().unwrap().text().rope().unwrap()
    );
    fs::write(project.join("lib.txt"), "working\n").unwrap();
    app.agent_local_command("/worktree apply");
    assert_eq!(
        fs::read_to_string(project.join("lib.txt")).unwrap(),
        "agent\n"
    );
    assert_eq!(fs::read(project.join("binary")).unwrap(), [0, 128, 255]);
    assert_eq!(
        fs::read_to_string(repo.join("outside")).unwrap(),
        "local-only\n"
    );
    assert_eq!(git(&["diff", "--cached", "--binary"]), staged);
    assert_eq!(git(&["rev-parse", "HEAD"]), head);
    app.agent_local_command("/worktree apply");
    assert_eq!(
        app.agent.chat.messages.last().unwrap().text,
        t!("agent-worktree-clean")
    );
    app.open_folder_now(&parent);
    app.open_folder_now(&project);
    assert_eq!(app.agent_root(), Some(tree.cwd.as_path()));
    let source_id = app.agent.chat.session_id().to_owned();
    let row = app.agent.chat.messages.len();
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "edit this historical question".into(),
    });
    app.edit_agent_prompt(row).unwrap();
    let edited = app.agent.chat.worktree.as_ref().unwrap();
    assert_ne!(edited.checkout, tree.checkout);
    assert_eq!(fs::read(edited.cwd.join("binary")).unwrap(), [0, 128, 255]);
    assert_eq!(app.agent.chat.input.text(), "edit this historical question");
    assert_eq!(git(&["diff", "--cached", "--binary"]), staged);
    app.open_agent_chat(&source_id).unwrap();
    fs::rename(&tree.checkout, parent.join("moved")).unwrap();
    assert!(app.check_agent_worktree().is_err());
    assert!(!matches!(
        app.apply_open_agent_edit(&edit),
        Decision::Allow | Decision::Buffer(..)
    ));
}

#[test]
fn only_standalone_tool_blocks_execute_and_render_consistently() {
    let block = r#"<tool>{"name":"read_file","path":"lib.rs"}</tool>"#;
    let fence = char::from(96).to_string().repeat(3);
    let sample = format!(
        "{fence}xml\n{block}\n{fence}\n\nInline example: {block}\n\n    {block}\n~~~\n{block}\n~~~"
    );
    let reply = format!("{sample}\n{block}\n");
    let (display, calls) = parse_tools(&reply);
    assert_eq!(display, sample);
    assert_eq!(visible_text(&reply, true), sample);
    assert_eq!(calls.len(), 1);
    assert_eq!(visible_text("Scanning\n<tool>{", true), "Scanning");
    assert_eq!(
        visible_text("Scanning\n<tool>{", false),
        "Scanning\n<tool>{"
    );
}

#[test]
fn full_text_search_opens_a_folded_result_and_large_history_blocks_survive_forks() {
    let state = tempdir().unwrap();
    let project = tempdir().unwrap();
    let restart = || {
        let mut app = App::for_test(
            winc_editor::Editor::default(),
            winc_config::Config::default(),
        );
        app.store.state_path = Some(state.path().join("state.json"));
        app.open_folder_now(project.path());
        app
    };
    let mut app = restart();
    app.agent_local_command("/rename Migration notes");
    let tool = call(
        "run_command",
        Json::parse(r#"{"command":"cargo check --offline"}"#).unwrap(),
    );
    app.agent.chat.messages.push(Message {
        role: Role::Tool(Activity {
            call: tool,
            status: ToolStatus::Done,
            expanded: false,
            history: Default::default(),
        }),
        text: format!("编译通过\n{}", "ok\n".repeat(8000)).into(),
    });
    let image: Arc<str> = format!("data:image/png;base64,{}", "A".repeat(80_000)).into();
    let mut user = ChatMessage::new("user", "inspect the image");
    user.images.push(image.clone());
    app.agent.chat.wire.push(user);
    for i in 0..9_999 {
        let text = format!("entry {i}\n\n```rust\nlet value = {i};\n```");
        app.agent
            .chat
            .wire
            .push(ChatMessage::new("assistant", &text));
        app.agent.chat.messages.push(Message {
            role: Role::Assistant,
            text: text.into(),
        });
    }
    app.save_agent_chat();
    let dir = fs::read_dir(state.path().join("agent-chats"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let objects = || fs::read_dir(dir.join("blocks")).unwrap().count();
    let original_count = objects();
    let manifest = dir.join(format!("{}.jsonl", app.agent.chat.session_id()));
    let manifest_bytes = fs::metadata(&manifest).unwrap().len();
    let block_bytes: u64 = fs::read_dir(dir.join("blocks"))
        .unwrap()
        .map(|file| file.unwrap().metadata().unwrap().len())
        .sum();
    assert!(manifest_bytes * 4 < block_bytes);
    assert!(original_count >= 4);
    app.new_agent_chat(true);
    assert_eq!(objects(), original_count);
    app.agent_local_command("/rename Forked copy");
    app.agent_local_command("/archive");
    drop(app);
    let mut app = restart();
    let search = std::time::Instant::now();
    app.agent_local_command("/sessions entry 9707");
    let searched = search.elapsed();
    let start = std::time::Instant::now();
    app.choose_agent_chat(2);
    assert_eq!(app.agent.chat.messages.len(), 10_000);
    assert!(app.agent.chat.wire.is_empty() && app.agent.chat.deferred_wire().is_some());
    eprintln!(
        "10,000 visible and 10,000 wire messages: disk search {searched:?}, opened chat in {:?}, {original_count} shared blocks, {block_bytes} block bytes, {manifest_bytes} manifest bytes",
        start.elapsed()
    );
    app.agent_local_command("/sessions 编译通过");
    app.choose_agent_chat(2);
    assert_eq!(app.agent.chat.title(), "Migration notes");
    assert!(matches!(&app.agent.chat.messages[0].role, Role::Tool(t) if t.expanded));
    let stored = app.agent.chat.deferred_wire().unwrap().read(None).unwrap();
    app.agent.chat.install_model_history(stored);
    assert_eq!(app.agent.chat.wire.len(), 10_000);
    assert!(
        app.agent
            .chat
            .wire
            .last()
            .unwrap()
            .content
            .contains("entry 9998")
    );
    assert_eq!(app.agent.chat.wire[0].images[0], image);
    assert_eq!(app.agent.chat.messages.len(), 10_000);
    let id = app.agent.chat.session_id().to_owned();
    app.save_agent_chat();
    assert_eq!(objects(), original_count);
    app.new_agent_chat(false);
    app.agent_local_command("/sessions CARGO CHECK");
    app.choose_agent_chat(2);
    assert_eq!(app.agent.chat.session_id(), id);
    app.agent_local_command("/archived entry 33");
    app.choose_agent_chat(2);
    assert_eq!(app.agent.chat.title(), "Forked copy");
    assert!(!matches!(&app.agent.chat.messages[0].role, Role::Tool(t) if t.expanded));
    let stored = app.agent.chat.deferred_wire().unwrap().read(None).unwrap();
    app.agent.chat.install_model_history(stored);
    app.agent
        .chat
        .replace_agent_wire(vec![ChatMessage::new("user", "summary")]);
    app.save_agent_chat();
    drop(app);
    let restored = restart();
    assert_eq!(restored.agent.chat.wire.len(), 1);
    assert_eq!(restored.agent.chat.wire[0].content, "summary");
}

#[test]
#[ignore = "release-profile measurement of a new process opening a saved project"]
fn cold_process_restores_ten_thousand_saved_messages() {
    use crate::app::snapshot::{blank_app, paint_once};
    use std::time::Instant;

    const FIXTURE: &str = "WINC_TEST_SAVED_HISTORY";
    const MODE: &str = "WINC_TEST_SAVED_HISTORY_MODE";
    const ROWS: usize = 10_000;
    if let Some(dir) = std::env::var_os(FIXTURE).map(PathBuf::from) {
        let start = Instant::now();
        let mut app = blank_app(false);
        app.store.state_path = Some(dir.join("state.json"));
        let open = Instant::now();
        app.open_folder_now(&dir.join("project"));
        app.toggle_agent();
        let mode = std::env::var(MODE).unwrap();
        assert_eq!(app.agent.chat.messages.len(), ROWS);
        assert!(app.agent.chat.wire.is_empty());
        let saved = app.agent.chat.deferred_wire().unwrap();
        if mode == "eager" {
            let loaded = saved.read(None).unwrap();
            app.agent.chat.install_model_history(loaded);
            app.estimate_agent_history();
            assert_eq!(app.agent.chat.wire.len(), ROWS);
        }
        let restored = open.elapsed();
        let paint = Instant::now();
        paint_once(&mut app);
        let painted = paint.elapsed();
        let first = start.elapsed();
        let rows = app.agent.chat.layout.cached_rows();
        assert!(rows > 0 && rows < 100);
        let search = Instant::now();
        app.find_agent_message("记录 9876");
        let indexed = search.elapsed();
        let found = app.agent.chat.layout.search.as_ref().unwrap();
        assert_eq!(found.total(), 1);
        assert_eq!(found.active.unwrap().row, 9876);
        eprintln!(
            "{mode}: project and chat {restored:?}, paint {painted:?}, initialization through first frame {first:?}, {rows} rows typeset, first in-chat search {indexed:?}"
        );
        return;
    }

    let dir = tempdir().unwrap();
    let project = dir.path().join("project");
    fs::create_dir(&project).unwrap();
    let mut app = App::for_test(Default::default(), Default::default());
    app.store.state_path = Some(dir.path().join("state.json"));
    app.open_folder_now(&project);
    let output = "previously recorded provider tool output\n".repeat(460);
    let mut wire_bytes = 0;
    for i in 0..ROWS {
        let text = format!("记录 {i}\n\n~~~rust\nlet value = {i};\n~~~");
        let mut record = ChatMessage::new("assistant", &text);
        if i % 20 == 0 {
            record.content.push('\n');
            record.content.push_str(&output);
        }
        wire_bytes += record.content.len();
        app.agent.chat.wire.push(record);
        app.agent.chat.messages.push(Message {
            role: Role::Assistant,
            text: text.into(),
        });
    }
    app.write_agent_chat().unwrap();
    drop(app);
    eprintln!("{ROWS} visible rows, {ROWS} model records, {wire_bytes} model text bytes");

    let exe = std::env::current_exe().unwrap();
    let test = std::thread::current();
    for mode in ["eager", "deferred"].into_iter().cycle().take(6) {
        let mut cmd = if cfg!(target_os = "macos") {
            let mut cmd = std::process::Command::new("/usr/bin/time");
            cmd.arg("-l").arg(&exe);
            cmd
        } else {
            std::process::Command::new(&exe)
        };
        let status = cmd
            .args(["--ignored", "--exact", test.name().unwrap(), "--nocapture"])
            .env(FIXTURE, dir.path())
            .env(MODE, mode)
            .status()
            .unwrap();
        assert!(status.success());
    }
}

#[test]
fn legacy_history_search_and_resume_keep_the_original_folds() {
    let state = tempdir().unwrap();
    let project = tempdir().unwrap();
    let mut app = App::for_test(
        winc_editor::Editor::default(),
        winc_config::Config::default(),
    );
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(project.path());
    app.agent_local_command("/rename Current");
    let dir = fs::read_dir(state.path().join("agent-chats"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let legacy = r#"{"title":"Old format","revision":1,"archived":false}
{"version":1,"messages":[{"role":{"call":{"id":"a","name":"read_file","args":"{}"},"expanded":true,"status":"done"},"text":"legacy output"}],"wire":[],"draft":"previous draft","name":"Old format"}"#;
    fs::write(dir.join("legacy.jsonl"), legacy).unwrap();
    app.agent_local_command("/sessions legacy output");
    app.choose_agent_chat(2);
    assert_eq!(app.agent.chat.session_id(), "legacy");
    assert_eq!(app.agent.chat.input.text(), "previous draft");
    assert!(matches!(&app.agent.chat.messages[0].role, Role::Tool(t) if t.expanded));
    app.save_agent_chat();
    assert!(
        fs::read_to_string(dir.join("legacy.jsonl"))
            .unwrap()
            .contains(r#""version":2"#)
    );
}

#[test]
fn turn_undo_checks_every_file_then_restores_buffers_disk_and_new_files() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fs::write(root.join("a"), "start").unwrap();
    fs::write(root.join("b"), "old").unwrap();
    let mut app = App::for_test(
        winc_editor::Editor::default(),
        winc_config::Config::default(),
    );
    app.open_folder_now(&root);
    app.open_path(&root.join("a"));
    let (turn, _) = app.agent.chat.begin();
    for (path, content) in [
        ("a", "intermediate"),
        ("new", "created"),
        ("b", "new"),
        ("a", "final"),
    ] {
        let files = Files::open(&root, app.agent_buffers()).unwrap();
        let edit = files.prepare(&write(path, content)).unwrap();
        match app.apply_open_agent_edit(&edit) {
            Decision::Buffer(..) => {}
            Decision::Allow => files.commit(&edit).unwrap(),
            d => panic!("Unexpected {d:?}"),
        }
        app.agent_update(turn, AgentEvent::Changed(edit.change.clone()));
    }
    app.agent_update(turn, AgentEvent::Done);
    fs::write(root.join("b"), "user edit").unwrap();
    app.agent_local_command("/undo turn");
    assert_eq!(app.agent.chat.changes.len(), 4);
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string(),
        "final"
    );
    assert!(root.join("new").exists());
    fs::write(root.join("b"), "new").unwrap();
    app.agent_local_command("/undo turn");
    assert!(app.agent.chat.changes.is_empty());
    assert_eq!(fs::read_to_string(root.join("b")).unwrap(), "old");
    assert_eq!(
        app.editor
            .active()
            .unwrap()
            .text()
            .rope()
            .unwrap()
            .to_string(),
        "start"
    );
    assert!(!root.join("new").exists());
}

#[test]
fn stopped_native_calls_are_completed_once_and_large_requests_stay_bounded() {
    let named = |id: &str| ai::ToolCall {
        id: id.into(),
        name: "read_file".into(),
        arguments: "{}".into(),
    };
    let mut wire = vec![
        ChatMessage::new("system", "System"),
        ChatMessage::new("user", "Inspect"),
        ChatMessage::assistant_calls("", vec![named("a"), named("b")]),
        ChatMessage::tool_result("a", "found"),
    ];
    transcript::close_pending(&mut wire);
    transcript::close_pending(&mut wire);
    assert_eq!(wire.len(), 5);
    assert_eq!(wire.last().unwrap().tool_call_id.as_deref(), Some("b"));
    wire.last_mut().unwrap().content = "字".repeat(HISTORY_TOKENS * 2);
    wire.push(ChatMessage::new("user", "Follow up"));
    let bounded = transcript::compact(&wire, transcript::Budget::new(None, &[])).unwrap();
    assert!(bounded.iter().map(transcript::cost).sum::<usize>() <= HISTORY_TOKENS);
    assert!(bounded.iter().all(|m| m.role != "tool"));
    assert_eq!(bounded.last().unwrap().content, "Follow up");
    assert!(bounded.iter().any(|m| m.content.contains("Inspect")));
}

#[test]
fn a_model_budget_keeps_the_full_user_request_and_the_latest_native_results() {
    let (cfg, _) =
        winc_config::Config::parse(r#"{"ai":{"model":"small","contextWindows":{"small":4096}}}"#);
    let endpoint = Endpoint::from_config(&cfg).unwrap();
    let budget = transcript::Budget::new(Some(&endpoint), &tool_defs());
    let prompt = format!("{}\nFinish by preserving the license.", "目标".repeat(300));
    let make_call = |id: &str| ai::ToolCall {
        id: id.into(),
        name: "read_file".into(),
        arguments: "{}".into(),
    };
    let mut history = vec![
        ChatMessage::new("system", "Project instructions"),
        ChatMessage::new("user", &prompt),
    ];
    for i in 0..20 {
        let id = i.to_string();
        history.push(ChatMessage::assistant_calls("", vec![make_call(&id)]));
        history.push(ChatMessage::tool_result(&id, "文".repeat(160)));
    }
    let request = transcript::compact(&history, budget).unwrap();
    assert!(request.iter().any(|m| m.content == prompt));
    assert_eq!(request[request.len() - 2..], history[history.len() - 2..]);
    assert!(budget.usage(&request) + endpoint.output_allowance() <= 4096);
    assert!(!request.iter().any(|m| m.role == "tool"
        && !request.iter().any(|a| {
            a.calls
                .iter()
                .any(|c| Some(c.id.as_str()) == m.tool_call_id.as_deref())
        })));
    let mut huge = history.clone();
    huge[1].content = "内容".repeat(4096);
    assert!(transcript::compact(&huge, budget).is_err());
}

#[test]
fn edits_preserve_encoding_eol_and_reject_versions_changed_after_review() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("source.txt");
    let original = winc_editor::encoding::Encoding::Utf16Le
        .encode("a\r\nb\r\n")
        .unwrap();
    fs::write(&path, original).unwrap();
    let files = Files::open(dir.path(), Buffers::new()).unwrap();
    let edit = files.prepare(&write("source.txt", "a\nB\n")).unwrap();
    assert_eq!(edit.change.after, "a\r\nB\r\n");
    files.commit(&edit).unwrap();
    assert_eq!(
        fs::read(&path).unwrap(),
        winc_editor::encoding::Encoding::Utf16Le
            .encode("a\r\nB\r\n")
            .unwrap()
    );
    let old = files.prepare(&write("source.txt", "hello")).unwrap();
    fs::write(&path, b"a later user edit").unwrap();
    assert!(files.commit(&old).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "a later user edit");
}

#[test]
fn tools_honor_approval_unique_edits_and_workspace_ignores() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join(".gitignore"), "ignored/\n").unwrap();
    fs::create_dir(dir.path().join("ignored")).unwrap();
    fs::write(dir.path().join("ignored/hidden"), "needle").unwrap();
    fs::write(dir.path().join("visible"), "needle needle").unwrap();
    let mut files = Files::open(dir.path(), Buffers::new()).unwrap();
    let cancel = Cancel::default();
    assert_eq!(
        files::page(
            &files,
            &call(
                "search_files",
                Json::parse(r#"{"path":".","query":"needle","limit":8}"#).unwrap()
            ),
            &cancel
        )
        .unwrap(),
        "visible:1: needle needle\n"
    );
    let edit = call(
        "edit_file",
        Json::parse(r#"{"path":"visible","old_text":"needle","new_text":"changed"}"#).unwrap(),
    );
    assert!(files.prepare(&edit).is_err());
    let denied = execute(
        &mut files,
        &Shell::default(),
        &write("new/a", "x"),
        &cancel,
        AgentCommandPolicy::Default,
        &|_| Decision::Deny,
        Arc::new(|_| {}),
        &|_| {},
    )
    .unwrap();
    assert!(denied.is_none());
    assert!(!dir.path().join("new").exists());
    let approved = execute(
        &mut files,
        &Shell::default(),
        &write("new/a", "x"),
        &cancel,
        AgentCommandPolicy::Default,
        &|_| Decision::Allow,
        Arc::new(|_| {}),
        &|_| {},
    )
    .unwrap();
    assert!(approved.unwrap().1.is_some());
    assert_eq!(fs::read_to_string(dir.path().join("new/a")).unwrap(), "x");
}

#[cfg(unix)]
#[test]
fn links_outside_the_workspace_are_never_used_for_file_operations() {
    let dir = tempdir().unwrap();
    let other = tempdir().unwrap();
    fs::write(other.path().join("actual"), "private").unwrap();
    std::os::unix::fs::symlink(other.path(), dir.path().join("outside")).unwrap();
    let files = Files::open(dir.path(), Buffers::new()).unwrap();
    assert!(files.read("outside/actual").is_err());
    assert!(files.prepare(&write("outside/actual", "new")).is_err());
    assert!(
        files::page(
            &files,
            &call(
                "list_files",
                Json::parse(r#"{"path":"outside","limit":10}"#).unwrap()
            ),
            &Cancel::default()
        )
        .is_err()
    );
    assert!(
        !files::page(
            &files,
            &call(
                "list_files",
                Json::parse(r#"{"path":".","limit":10}"#).unwrap()
            ),
            &Cancel::default()
        )
        .unwrap()
        .contains("actual")
    );
    assert_eq!(
        fs::read_to_string(other.path().join("actual")).unwrap(),
        "private"
    );
}

#[test]
fn project_history_recovers_native_calls_folds_drafts_and_forks() {
    use winc_editor::Editor;
    let data = tempdir().unwrap();
    let first = tempdir().unwrap();
    let second = tempdir().unwrap();
    let mut app = App::for_test(Editor::default(), winc_config::Config::default());
    app.store.state_path = Some(data.path().join("state.json"));
    app.open_folder_now(first.path());
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "Read this".into(),
    });
    let c = write("x", "a");
    app.agent
        .chat
        .wire
        .push(ChatMessage::new("user", "Read this"));
    app.agent
        .chat
        .wire
        .push(ChatMessage::assistant_calls("", vec![c.clone()]));
    app.agent.chat.messages.push(Message {
        role: Role::Tool(Activity {
            call: c,
            status: ToolStatus::Running,
            expanded: true,
            history: Default::default(),
        }),
        text: "partial".into(),
    });
    app.agent.chat.folded_code.insert(1, BTreeSet::from([0]));
    app.agent.chat.input.set_text("draft");
    let (old, _) = app.agent.chat.begin();
    app.open_folder_now(second.path());
    assert!(app.agent.chat.messages.is_empty());
    let (_new, _) = app.agent.chat.begin();
    app.agent_update(old, AgentEvent::Delta("background reply".into()));
    assert!(app.agent.chat.messages.is_empty());
    app.open_folder_now(first.path());
    assert!(app.agent.chat.owns_turn(old));
    assert_eq!(
        app.agent.chat.messages.last().unwrap().text,
        "background reply"
    );
    assert!(
        matches!(&app.agent.chat.messages[1].role, Role::Tool(a) if a.expanded && a.status == ToolStatus::Running)
    );
    // Opening the last checkpoint in a fresh process recovers completed wire
    // pairs and display folds without resurrecting the original worker.
    app.save_agent_chat();
    let mut app = App::for_test(Editor::default(), winc_config::Config::default());
    app.store.state_path = Some(data.path().join("state.json"));
    app.open_folder_now(first.path());
    assert_eq!(app.agent.chat.input.text(), "draft");
    assert_eq!(app.agent.chat.folded_code[&1], BTreeSet::from([0]));
    assert!(
        matches!(&app.agent.chat.messages[1].role,Role::Tool(a) if a.expanded && a.status==ToolStatus::Interrupted)
    );
    assert_eq!(
        app.agent.chat.wire.last().unwrap().tool_call_id.as_deref(),
        Some("sample")
    );
    app.new_agent_chat(true);
    assert_eq!(app.agent.chat.folded_code[&1], BTreeSet::from([0]));
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: "fork".into(),
    });
    app.save_agent_chat();
    app.refresh_agent_chats();
    assert_eq!(app.agent_chat_choices().len(), 4);
    assert!(fs::read_dir(first.path()).unwrap().next().is_none());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let project = fs::read_dir(data.path().join("agent-chats"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|dir| {
                dir.join(format!("{}.jsonl", app.agent.chat.session_id()))
                    .is_file()
            })
            .unwrap();
        let chats = fs::read_dir(project)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|s| s == "jsonl"))
            .collect::<Vec<_>>();
        assert_eq!(chats.len(), 2);
        assert!(
            chats
                .iter()
                .all(|f| f.metadata().unwrap().permissions().mode() & 0o077 == 0)
        );
    }
}

#[test]
fn approved_buffer_edits_support_review_per_hunk_undo_and_reject_intervening_edits() {
    let root = tempdir().unwrap();
    let path = root.path().join("open.txt");
    fs::write(&path, "a\nb\nc\nd\ne\n").unwrap();
    let mut app = App::for_test(
        winc_editor::Editor::default(),
        winc_config::Config::default(),
    );
    app.open_folder_now(root.path());
    app.open_path(&path);
    let files = Files::open(root.path(), app.agent_buffers()).unwrap();
    let edit = files
        .prepare(&write("open.txt", "A\nb\nc\nd\nE\n"))
        .unwrap();
    assert!(matches!(
        app.apply_open_agent_edit(&edit),
        Decision::Buffer(..)
    ));
    app.agent.chat.changes.push(edit.change.clone());
    assert_eq!(fs::read_to_string(&path).unwrap(), "a\nb\nc\nd\ne\n");
    app.agent_local_command("/undo 1 1");
    let text = app
        .editor
        .active()
        .unwrap()
        .text()
        .rope()
        .unwrap()
        .to_string();
    assert_eq!(text, "a\nb\nc\nd\nE\n");
    assert!(matches!(
        app.apply_open_agent_edit(&edit),
        Decision::Error(_)
    ));
    app.agent_local_command("/diff 1");
    assert!(app.editor.active().unwrap().diff.is_some());
}

#[test]
fn history_file_links_open_workspace_paths_with_encoded_spaces_and_line_numbers() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a b.rs"), "one\ntwo\nthree\n").unwrap();
    for url in [
        "a%20b.rs#L2".into(),
        format!("{}/a%20b.rs:2", dir.path().display()),
    ] {
        let (path, pos) = context::file_link(dir.path(), &url).unwrap();
        assert_eq!(path, dir.path().join("a b.rs"));
        assert_eq!(pos.unwrap().line, 2);
    }
    assert!(context::file_link(dir.path(), "../outside.rs:2").is_none());
}

#[test]
fn a_named_chat_can_be_filtered_archived_and_restored_after_restart() {
    let root = tempdir().unwrap();
    let data = tempdir().unwrap();
    let open = || {
        let mut app = App::for_test(
            winc_editor::Editor::default(),
            winc_config::Config::default(),
        );
        app.store.state_path = Some(data.path().join("state.json"));
        app.open_folder_now(root.path());
        app
    };
    let mut app = open();
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "original question".into(),
    });
    app.agent_local_command("/rename Parser 中文");
    app.agent_local_command("/archive");
    drop(app);
    let mut app = open();
    app.agent_local_command("/sessions parser");
    assert!(!app.agent_chat_choices().iter().any(|s| s == "Parser 中文"));
    app.agent_local_command("/archived PARSER");
    let index = app
        .agent_chat_choices()
        .iter()
        .position(|s| s == "Parser 中文")
        .unwrap();
    app.choose_agent_chat(index);
    assert_eq!(app.agent.chat.messages[0].text, "original question");
    assert_eq!(app.agent_title(), "Parser 中文");
    drop(app);
    let mut app = open();
    app.refresh_agent_chats();
    assert!(app.agent_chat_choices().iter().any(|s| s == "Parser 中文"));
}

#[test]
fn parallel_chats_keep_their_approvals_drafts_and_background_results_separate() {
    let root = tempdir().unwrap();
    let data = tempdir().unwrap();
    let open = || {
        let mut app = App::for_test(winc_editor::Editor::default(), Default::default());
        app.store.state_path = Some(data.path().join("state.json"));
        app.open_folder_now(root.path());
        app
    };
    let mut app = open();
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "Compile".into(),
    });
    let (compile, cancel) = app.agent.chat.begin();
    app.agent_update(compile, AgentEvent::Started(write("test.txt", "ok")));
    app.agent.chat.input.set_text("first draft");
    app.new_agent_chat(false);
    assert!(!cancel.is_cancelled());
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "Explain".into(),
    });
    let (explain, _) = app.agent.chat.begin();
    app.agent.chat.input.set_text("second draft");
    let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    APPROVALS.lock().unwrap().insert(ticket, tx);
    app.agent_approval(
        compile,
        ticket,
        ApprovalRequest {
            project_visual: false,
            command_review: None,
            call_id: "sample".into(),
            tool: "write_file".into(),
            title: "write".into(),
            detail: "test.txt".into(),
            choices: vec![],
            diff: vec![],
            edit: None,
            elicitation: None,
        },
    );
    assert!(app.agent.chat.approval.is_none());
    assert_eq!(app.agent.chat.input.text(), "second draft");
    app.agent_local_command("/tasks compile");
    let rows = app.agent.tasks.visible();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].waiting);
    assert_eq!(rows[0].title, "Compile");
    app.show_agent_task(rows[0].target.clone());
    assert_eq!(app.agent.chat.input.text(), "first draft");
    assert_eq!(app.agent.chat.approval.as_ref().unwrap().ticket, ticket);
    app.answer_agent_approval(false);
    assert!(matches!(rx.try_recv().unwrap(), Decision::Deny));
    app.agent_local_command("/tasks explain");
    let task = app.agent.tasks.visible()[0].target.clone();
    app.show_agent_task(task);
    app.agent_update(
        compile,
        AgentEvent::Result {
            id: "sample".into(),
            status: ToolStatus::Denied,
            wire: ChatMessage::tool_result("sample", "declined"),
            output: "declined".into(),
        },
    );
    app.agent_update(
        compile,
        AgentEvent::Answer(ChatMessage::new("assistant", "Finished compile")),
    );
    app.agent_update(compile, AgentEvent::Done);
    assert!(app.agent.chat.owns_turn(explain));
    assert!(app.link.shared.agent_chats.borrow().is_empty());
    assert_eq!(app.agent.chat.messages.len(), 1);
    // Background checkpoints must leave the foreground selection intact on restart.
    let mut restored = open();
    assert_eq!(restored.agent_title(), "Explain");
    assert_eq!(restored.agent.chat.input.text(), "second draft");
    restored.agent_local_command("/sessions compile");
    restored.choose_agent_chat(2);
    assert_eq!(
        restored.agent.chat.messages.last().unwrap().text,
        "Finished compile"
    );
    assert!(
        matches!(&restored.agent.chat.messages[1].role, Role::Tool(a) if a.status == ToolStatus::Denied)
    );
}

#[test]
fn forking_and_switching_projects_keep_both_tasks_until_process_exit() {
    let root = tempdir().unwrap();
    let next = tempdir().unwrap();
    let mut app = App::for_test(winc_editor::Editor::default(), Default::default());
    app.open_folder_now(root.path());
    let (first, source) = app.agent.chat.begin();
    let tool = write("a", "b");
    app.agent_update(
        first,
        AgentEvent::Answer(ChatMessage::assistant_calls("", vec![tool.clone()])),
    );
    app.agent_update(first, AgentEvent::Started(tool));
    app.new_agent_chat(true);
    assert!(!source.is_cancelled());
    assert!(!app.agent.chat.running());
    assert!(
        matches!(&app.agent.chat.messages[0].role, Role::Tool(a) if a.status == ToolStatus::Interrupted)
    );
    assert!(
        matches!(&app.link.shared.agent_chats.borrow()[0].messages[0].role, Role::Tool(a) if a.status == ToolStatus::Running)
    );
    assert_eq!(
        app.agent.chat.wire.last().unwrap().tool_call_id.as_deref(),
        Some("sample")
    );
    let (second, child) = app.agent.chat.begin();
    app.open_folder_now(next.path());
    assert!(!source.is_cancelled() && !child.is_cancelled());
    for id in [first, second] {
        app.agent_update(id, AgentEvent::Delta("late".into()));
    }
    assert!(app.agent.chat.messages.is_empty());
    app.agent_local_command("/sessions late");
    assert_eq!(app.agent_chat_choices().len(), 2);
    app.agent_local_command("/tasks");
    let tasks = app.agent.tasks.visible();
    assert_eq!(tasks.len(), 2);
    let target = tasks
        .iter()
        .find(|t| t.target.turn == first)
        .unwrap()
        .target
        .clone();
    app.show_agent_task(target);
    assert!(app.agent.chat.owns_turn(first));
    assert_eq!(app.agent.chat.messages.last().unwrap().text, "late");
    app.stop_agent_tasks_on_exit();
    assert!(source.is_cancelled() && child.is_cancelled());
}

#[test]
fn interleaved_progress_keeps_one_streamed_answer_and_the_citations() {
    let mut chat = AgentChat::default();
    chat.update(AgentEvent::Delta("part".into()));
    chat.update(AgentEvent::Plan("- [ ] Next".into()));
    chat.update(AgentEvent::Started(call("web_search", Json::Null)));
    chat.update(AgentEvent::Sources(vec![(
        "Example".into(),
        "https://example.org".into(),
    )]));
    chat.update(AgentEvent::Steered("Also check tests".into()));
    chat.update(AgentEvent::Delta(" two".into()));
    chat.update(AgentEvent::Answer(ChatMessage::new(
        "assistant",
        "part two",
    )));
    chat.update(AgentEvent::Plan("- [x] Next".into()));
    chat.update(AgentEvent::Done);
    assert_eq!(
        chat.messages
            .iter()
            .filter(|m| m.text.contains("part"))
            .count(),
        1
    );
    assert_eq!(chat.messages[1].text, "part two");
    assert_eq!(chat.messages[2].text, "- [x] Next");
    assert!(
        chat.messages
            .iter()
            .any(|m| m.text.contains("https://example.org"))
    );
}
