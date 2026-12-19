use super::*;
use tempfile::tempdir;

fn app_for(project: &Path, state: &Path) -> App {
    let mut app = App::for_test(Default::default(), Default::default());
    app.store.state_path = Some(state.join("state.json"));
    app.open_folder_now(project);
    app
}

fn observe_files(app: &mut App, job: impl FnOnce()) {
    let root = app.agent_root().unwrap().to_owned();
    let store = app.agent.chat.checkpoint_store().unwrap();
    let (id, cancel) = app.agent.chat.begin();
    let (tx, rx) = std::sync::mpsc::channel();
    observe(
        &root,
        Some(&store),
        &cancel,
        &|event| tx.send(event).unwrap(),
        || {
            job();
            Ok(())
        },
    )
    .unwrap();
    for event in rx.try_iter() {
        app.agent_update(id, event);
    }
    app.agent_update(id, AgentEvent::Done);
}

#[test]
#[ignore = "release-profile measurement of snapshot I/O for a single-file edit"]
fn snapshot_cost_for_a_one_file_change() {
    use std::time::Instant;

    for (files, dense) in [(100usize, false), (10_000, false), (10_000, true)] {
        let project = tempdir().unwrap();
        let state = tempdir().unwrap();
        let store = Store(state.path().to_owned());
        let root = project.path();
        let mut bytes = [0; 4096];
        let mut seed = 0xa7b5283d95f361e7u64;
        for n in 0..files {
            let folder = root.join(format!("part-{}", n / 100));
            if n % 100 == 0 {
                fs::create_dir(&folder).unwrap();
            }
            if dense {
                // A second workload with deterministic, poorly compressible data.
                for word in bytes.as_chunks_mut::<8>().0 {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    *word = seed.to_le_bytes();
                }
            }
            bytes[..8].copy_from_slice(&(n as u64).to_le_bytes());
            fs::write(folder.join(format!("item-{n}")), bytes).unwrap();
        }
        for pass in 1..=3 {
            let changed = root.join("part-0/item-0");
            let original = fs::read(&changed).unwrap();
            let observation = writers::Observation::begin();
            let start = Instant::now();
            let snapshot = capture::Snapshot::take(root, &store, &Cancel::default()).unwrap();
            let before = start.elapsed();
            let capture_dir = fs::read_dir(state.path().join("captures"))
                .unwrap()
                .map(Result::unwrap)
                .find(|e| e.file_type().unwrap().is_dir())
                .unwrap();
            let staged_bytes: u64 = fs::read_dir(capture_dir.path())
                .unwrap()
                .map(|e| e.unwrap().metadata().unwrap().len())
                .sum();
            bytes[8] = pass;
            fs::write(&changed, bytes).unwrap();
            let end = Instant::now();
            let (changes, warnings) = snapshot.finish(&store, &observation).unwrap();
            let after = end.elapsed();
            assert!(warnings.is_empty());
            assert_eq!(changes.len(), 1);
            assert_eq!(changes[0].path, Path::new("part-0/item-0"));
            eprintln!(
                "{files} files, one changed (dense={dense}): before {before:?}, after {after:?}, {staged_bytes} staged bytes"
            );
            let dir = Dir::open_ambient_dir(root, cap_std::ambient_authority()).unwrap();
            changes[0].restore(&dir, &store).unwrap();
            assert_eq!(fs::read(&changed).unwrap(), original);
            if pass < 3 {
                // Start the next timing from the same revision as the historical benchmark.
                fs::write(&changed, bytes).unwrap();
            }
        }
    }
}

#[test]
fn packed_and_streamed_files_restore_even_with_the_same_size_and_timestamp() {
    let project = tempdir().unwrap();
    let state = tempdir().unwrap();
    let store = Store(state.path().to_owned());
    let root = project.path();
    let mut originals = Vec::new();
    for n in 0..24 {
        // Two batches of small files, duplicate contents and one streamed object.
        let bytes = vec![(n % 20) as u8; if n == 23 { 130_000 } else { 60_000 }];
        let path = root.join(format!("data-{n}"));
        fs::write(&path, &bytes).unwrap();
        originals.push((path, bytes));
    }
    let observation = writers::Observation::begin();
    let snapshot = capture::Snapshot::take(root, &store, &Cancel::default()).unwrap();
    for (path, before) in &originals {
        let timestamp = fs::metadata(path).unwrap().modified().unwrap();
        let mut file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.write_all(&[before[0] ^ 0xff]).unwrap();
        file.set_modified(timestamp).unwrap();
    }
    let (changes, warnings) = snapshot.finish(&store, &observation).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(changes.len(), originals.len());
    let dir = Dir::open_ambient_dir(root, cap_std::ambient_authority()).unwrap();
    for change in changes {
        change.restore(&dir, &store).unwrap();
    }
    for (path, before) in originals {
        assert_eq!(fs::read(path).unwrap(), before);
    }
}

#[cfg(unix)]
#[test]
fn binary_rename_permissions_and_links_survive_reopen_and_fork() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let project = tempdir().unwrap();
    let state = tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    #[cfg(target_os = "macos")]
    let binary = root.join("图像 ①");
    #[cfg(not(target_os = "macos"))]
    let binary = {
        use std::os::unix::ffi::OsStrExt;
        root.join(std::ffi::OsStr::from_bytes(b"img-\xff"))
    };
    fs::write(&binary, [0, 255, 128, 3]).unwrap();
    fs::write(root.join("tool"), "script").unwrap();
    fs::set_permissions(root.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(root.join("removed"), []).unwrap();
    symlink("../outside", root.join("link")).unwrap();
    let mut app = app_for(&root, state.path());
    app.agent_local_command("/rename Binary history");
    let original = app.agent.chat.session_id().to_owned();
    observe_files(&mut app, || {
        fs::rename(&binary, root.join("moved")).unwrap();
        fs::set_permissions(root.join("tool"), fs::Permissions::from_mode(0o644)).unwrap();
        fs::remove_file(root.join("removed")).unwrap();
        fs::remove_file(root.join("link")).unwrap();
        symlink("another target", root.join("link")).unwrap();
    });
    assert_eq!(
        app.agent.chat.changes.len(),
        5,
        "{:?}",
        app.agent.chat.messages
    );
    app.agent_local_command("/fork");
    let fork = app.agent.chat.session_id().to_owned();
    assert_ne!(fork, original);
    drop(app);
    let mut reopened = app_for(&root, state.path());
    reopened.open_agent_chat(&fork).unwrap();
    reopened.review_agent_turn().unwrap();
    let review = reopened
        .editor
        .active()
        .unwrap()
        .text()
        .rope()
        .unwrap()
        .to_string();
    assert!(
        review.contains("0755") && review.contains("0644") && review.contains("another target")
    );
    reopened.undo_agent_turn(&[]).unwrap();
    assert!(!binary.exists());
    reopened.undo_agent_turn(&["all"]).unwrap();
    assert_eq!(fs::read(&binary).unwrap(), [0, 255, 128, 3]);
    assert_eq!(
        fs::read_link(root.join("link")).unwrap(),
        Path::new("../outside")
    );
    assert_eq!(
        fs::metadata(root.join("tool"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert_eq!(fs::read(root.join("removed")).unwrap(), Vec::<u8>::new());
    assert!(!root.join("moved").exists());
    reopened.open_agent_chat(&original).unwrap();
    assert_eq!(reopened.agent.chat.changes.len(), 5);
    reopened.undo_agent_turn(&["all"]).unwrap();
}

#[cfg(unix)]
#[test]
fn journal_paths_round_trip_original_bytes_and_reject_unsafe_records() {
    use std::os::unix::ffi::OsStrExt;
    let store = tempdir().unwrap();
    let version = Store(store.path().to_owned())
        .record_file(b"test", 0o644)
        .unwrap();
    let mut change = DiskChange {
        path: std::ffi::OsStr::from_bytes(b"img-\xff").into(),
        before: None,
        after: Some(version),
        observed: true,
    };
    assert_eq!(DiskChange::parse(&change.json()), Some(change.clone()));
    for path in ["../x", ".git/config", "/absolute", "nul\0name"] {
        change.path = path.into();
        assert!(DiskChange::parse(&change.json()).is_none());
    }
}

#[test]
fn selective_undo_preflights_objects_disk_and_unsaved_editor_contents() {
    let project = tempdir().unwrap();
    let state = tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    for path in ["a", "b", "c"] {
        fs::write(root.join(path), path).unwrap();
    }
    let mut app = app_for(&root, state.path());
    observe_files(&mut app, || {
        for path in ["a", "b"] {
            fs::write(root.join(path), "during").unwrap();
        }
    });
    fs::write(root.join("c"), "user afterwards").unwrap();
    fs::write(root.join("b"), "later edit").unwrap();
    assert!(app.undo_agent_turn(&["all"]).is_err());
    assert_eq!(fs::read_to_string(root.join("a")).unwrap(), "during");
    fs::write(root.join("b"), "during").unwrap();
    let store = app.agent.chat.checkpoint_store().unwrap();
    let before = app.agent.chat.changes[1]
        .disk
        .as_ref()
        .unwrap()
        .before
        .as_ref()
        .unwrap();
    let object = store.path(&before.hash).unwrap();
    fs::write(&object, "damaged").unwrap();
    assert!(app.undo_agent_turn(&["all"]).is_err());
    assert_eq!(fs::read_to_string(root.join("a")).unwrap(), "during");
    fs::write(object, "b").unwrap();
    app.open_path(&root.join("b"));
    let files = Files::open(&root, app.agent_buffers()).unwrap();
    let unsaved = files.reversion("b", "unsaved").unwrap();
    assert!(matches!(
        app.apply_open_agent_edit(&unsaved),
        Decision::Buffer(..)
    ));
    assert!(app.undo_agent_turn(&["all"]).is_err());
    app.undo_agent_turn(&["1"]).unwrap();
    assert_eq!(app.agent.chat.changes.len(), 1);
    assert_eq!(fs::read_to_string(root.join("a")).unwrap(), "a");
    assert_eq!(fs::read_to_string(root.join("b")).unwrap(), "during");
    assert_eq!(
        app.editor.active().unwrap().text().rope().unwrap(),
        "unsaved"
    );
    assert_eq!(
        fs::read_to_string(root.join("c")).unwrap(),
        "user afterwards"
    );
}

#[test]
fn ignore_rule_changes_cannot_claim_preexisting_ignored_files_or_history_objects() {
    let project = tempdir().unwrap();
    let root = project.path();
    fs::create_dir(root.join("ignored")).unwrap();
    fs::write(root.join("ignored/user"), "preexisting").unwrap();
    fs::write(root.join(".gitignore"), "ignored/\n").unwrap();
    let store = Store(root.join("objects"));
    let snapshot = capture::Snapshot::take(root, &store, &Cancel::default()).unwrap();
    fs::write(root.join(".gitignore"), "").unwrap();
    fs::write(root.join("new"), "changed").unwrap();
    let (changes, _) = snapshot
        .finish(&store, &writers::Observation::begin())
        .unwrap();
    assert_eq!(
        changes.iter().map(|d| d.path.as_path()).collect::<Vec<_>>(),
        [Path::new(".gitignore"), Path::new("new")]
    );
}

#[test]
fn hunk_undo_preserves_bom_crlf_and_the_remaining_disk_revision() {
    let project = tempdir().unwrap();
    let state = tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let before = b"\xef\xbb\xbfone\r\nkeep\r\ntwo\r\n";
    let after = b"\xef\xbb\xbfONE\r\nkeep\r\nTWO\r\n";
    fs::write(root.join("source.txt"), before).unwrap();
    let mut app = app_for(&root, state.path());
    observe_files(&mut app, || {
        fs::write(root.join("source.txt"), after).unwrap();
    });
    app.undo_agent_change("1", Some("2")).unwrap();
    assert_eq!(
        fs::read(root.join("source.txt")).unwrap(),
        b"\xef\xbb\xbfONE\r\nkeep\r\ntwo\r\n"
    );
    assert_eq!(app.agent.chat.changes.len(), 1);
    app.undo_agent_turn(&["all"]).unwrap();
    assert_eq!(fs::read(root.join("source.txt")).unwrap(), before);
}

#[test]
fn a_concurrent_editor_save_is_excluded_from_both_undo_and_the_object_store() {
    let project = tempdir().unwrap();
    let state = tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    fs::write(root.join("personal.txt"), "unsaved before").unwrap();
    let mut observer = app_for(&root, state.path());
    let mut writer = app_for(&root, state.path());
    writer.open_path(&root.join("personal.txt"));
    let files = Files::open(&root, writer.agent_buffers()).unwrap();
    let edit = files
        .reversion("personal.txt", "another window's save")
        .unwrap();
    let Decision::Buffer(id, _) = writer.apply_open_agent_edit(&edit) else {
        panic!("expected editor buffer")
    };
    observe_files(&mut observer, || {
        assert!(writer.write_document_with(id, None, true, false));
        fs::write(root.join("result"), "command output").unwrap();
    });
    assert_eq!(observer.agent.chat.changes.len(), 1);
    assert_eq!(observer.agent.chat.changes[0].path, "result");
    let store = observer.agent.chat.checkpoint_store().unwrap();
    let saved = fs::read(root.join("personal.txt")).unwrap();
    assert!(
        !store
            .0
            .join(format!("{:x}", Sha256::digest(&saved)))
            .exists()
    );
    observer.undo_agent_turn(&["all"]).unwrap();
    assert!(!root.join("result").exists());
    assert_eq!(fs::read(root.join("personal.txt")).unwrap(), saved);
}

#[test]
fn quitting_collects_the_workers_final_file_versions_before_the_chat_is_saved() {
    let project = tempdir().unwrap();
    let state = tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let mut app = app_for(&root, state.path());
    app.agent_local_command("/rename Stopping with a write in progress");
    let session = app.agent.chat.session_id().to_owned();
    let (_, cancel) = app.agent.chat.begin();
    let store = app.agent.chat.checkpoint_store().unwrap();
    let tx = app.agent.chat.file_channel();
    let workspace = root.clone();
    let (written, started) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        observe(
            &workspace,
            Some(&store),
            &cancel,
            &|event| {
                assert!(matches!(
                    route_file_event(event, Some(&tx)),
                    AgentEvent::FilesReady
                ));
            },
            || {
                fs::write(workspace.join("before-stop"), "partial").unwrap();
                written.send(()).unwrap();
                let until = std::time::Instant::now() + Duration::from_secs(5);
                while !cancel.is_cancelled() && std::time::Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert!(cancel.is_cancelled());
                Ok(())
            },
        )
        .unwrap();
    });
    started.recv_timeout(Duration::from_secs(5)).unwrap();
    app.stop_agent_tasks_on_exit();
    worker.join().unwrap();
    drop(app);
    let mut app = app_for(&root, state.path());
    app.open_agent_chat(&session).unwrap();
    assert_eq!(app.agent.chat.changes.len(), 1);
    assert_eq!(app.agent.chat.changes[0].path, "before-stop");
    app.undo_agent_turn(&["all"]).unwrap();
    assert!(!root.join("before-stop").exists());
}

#[test]
fn abandoned_baselines_are_cleaned_without_removing_live_workers_data() {
    let project = tempdir().unwrap();
    let state = tempdir().unwrap();
    let store = Store(state.path().join("objects"));
    fs::write(project.path().join("tracked"), "old").unwrap();
    let first = capture::Snapshot::take(project.path(), &store, &Cancel::default()).unwrap();
    let abandoned = store.0.join("captures/turn-abandoned");
    fs::create_dir(&abandoned).unwrap();
    fs::write(abandoned.join(".owner"), []).unwrap();
    fs::write(abandoned.join("old-object"), "abandoned").unwrap();
    let _concurrent = capture::Snapshot::take(project.path(), &store, &Cancel::default()).unwrap();
    assert!(!abandoned.exists());
    fs::write(project.path().join("tracked"), "updated").unwrap();
    let (changes, _) = first
        .finish(&store, &writers::Observation::begin())
        .unwrap();
    assert_eq!(changes.len(), 1);
    let dir = Dir::open_ambient_dir(project.path(), cap_std::ambient_authority()).unwrap();
    changes[0].restore(&dir, &store).unwrap();
    assert_eq!(
        fs::read_to_string(project.path().join("tracked")).unwrap(),
        "old"
    );
}

#[test]
fn clicking_an_earlier_prompt_reviews_only_its_files() {
    use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
    use crate::layout::agent::HistoryAction;
    let project = tempdir().unwrap();
    let state = tempdir().unwrap();
    let root = project.path().canonicalize().unwrap().join("retry-config");
    fs::create_dir(&root).unwrap();
    let mut app = blank_app(false);
    app.store.state_path = Some(state.path().join("state.json"));
    app.open_folder_now(&root);
    app.show_agent_tab();
    app.move_aux_tab(crate::app::AuxTab::Agent, true);
    app.terminal.width = 490.0;
    app.relayout();
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "给默认配置加上重试次数。".into(),
    });
    observe_files(&mut app, || {
        fs::write(root.join("config.toml"), "retries = 3\n").unwrap();
    });
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: "默认重试次数设为 **3**。\n\n```toml\nretries = 3\n```".into(),
    });
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "再把这个默认值写进使用说明。".into(),
    });
    observe_files(&mut app, || {
        fs::write(root.join("guide.md"), "默认重试 3 次。\n").unwrap();
    });
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: "已在 `guide.md` 中补上重试说明。".into(),
    });
    app.open_path(&root.join("config.toml"));
    app.show_agent_tab();
    paint(&mut app);
    let button = app
        .hits
        .agent
        .history
        .iter()
        .find_map(|(rect, action)| matches!(action, HistoryAction::TurnChanges(1)).then_some(*rect))
        .unwrap();
    shoot_if_asked(&mut app, "agent-turn-files");
    click(
        &mut app,
        (button.x + button.w / 2.0, button.y + button.h / 2.0),
    );
    let review = app
        .editor
        .active()
        .unwrap()
        .text()
        .rope()
        .unwrap()
        .to_string();
    assert!(review.contains("retries = 3") && review.contains("config.toml"));
    assert!(!review.contains("guide.md"));
}

#[cfg(unix)]
#[test]
fn changed_parent_and_readonly_files_block_the_entire_selection() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let project = tempdir().unwrap();
    let state = tempdir().unwrap();
    let elsewhere = tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    fs::create_dir(root.join("d")).unwrap();
    fs::write(root.join("a"), "original").unwrap();
    fs::write(root.join("d/b"), "original").unwrap();
    let mut app = app_for(&root, state.path());
    observe_files(&mut app, || {
        fs::write(root.join("a"), "after").unwrap();
        fs::write(root.join("d/b"), "after").unwrap();
    });
    fs::rename(root.join("d"), root.join("saved")).unwrap();
    fs::write(elsewhere.path().join("b"), "after").unwrap();
    symlink(elsewhere.path(), root.join("d")).unwrap();
    assert!(app.undo_agent_turn(&["all"]).is_err());
    assert_eq!(fs::read_to_string(root.join("a")).unwrap(), "after");
    assert_eq!(
        fs::read_to_string(elsewhere.path().join("b")).unwrap(),
        "after"
    );
    fs::remove_file(root.join("d")).unwrap();
    fs::rename(root.join("saved"), root.join("d")).unwrap();
    fs::set_permissions(root.join("d/b"), fs::Permissions::from_mode(0o444)).unwrap();
    assert!(app.undo_agent_turn(&["all"]).is_err());
    assert_eq!(fs::read_to_string(root.join("a")).unwrap(), "after");
}

#[cfg(unix)]
#[test]
#[ignore = "requires the platform command sandbox and permission to listen on loopback"]
fn provider_file_tool_and_approved_shell_revert_together_after_reopening() {
    use std::io::{BufRead, BufReader};
    let project = tempdir().unwrap();
    let state = tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    fs::write(root.join("a"), "before A").unwrap();
    fs::write(root.join("b"), [0, 253]).unwrap();
    fs::write(root.join("c"), "before C").unwrap();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = Endpoint {
        provider_name: None,
        base_url: format!("http://{}/v1", server.local_addr().unwrap()),
        model: "fixture".into(),
        context_window: None,
        effort: None,
        protocol: winc_config::AiProtocol::ChatCompletions,
        timeout: 30,
        stream_idle_timeout: Some(120),
        api_key: None,
        verify_certificate: true,
        headers: Default::default(),
        thinking: None,
    };
    let fixture = std::thread::spawn(move || {
        for delta in [
            r#"{"tool_calls":[{"index":0,"id":"w","type":"function","function":{"name":"write_file","arguments":"{\"path\":\"a\",\"content\":\"after A\"}"}}]}"#,
            r#"{"tool_calls":[{"index":0,"id":"s","type":"function","function":{"name":"run_command","arguments":"{\"command\":\"printf change > b; printf second > a; exit 2\"}"}}]}"#,
            r#"{"content":"Finished"}"#,
        ] {
            let (mut conn, _) = server.accept().unwrap();
            let mut input = BufReader::new(&conn);
            let mut length = 0;
            loop {
                let mut line = String::new();
                assert!(input.read_line(&mut line).unwrap() != 0);
                if line.trim().is_empty() {
                    break;
                }
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            input.read_exact(&mut body).unwrap();
            let payload =
                format!("data: {{\"choices\":[{{\"delta\":{delta}}}]}}\n\ndata: [DONE]\n\n");
            write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}", payload.len()).unwrap();
        }
    });
    let mut app = app_for(&root, state.path());
    app.agent_local_command("/rename Mixed tools");
    let id = app.agent.chat.session_id().to_owned();
    let (turn, cancel) = app.agent.chat.begin();
    let (events, received) = std::sync::mpsc::channel();
    let (_, steering) = std::sync::mpsc::channel();
    let store = app.agent.chat.checkpoint_store().unwrap();
    let mut approved = Vec::new();
    let approvals = std::cell::RefCell::new(&mut approved);
    agent_job(
        job::Job {
            endpoint,
            history: vec![
                ChatMessage::new("system", "Use tools."),
                ChatMessage::new("user", "Edit the two files."),
            ],
            root: Some(root.clone()),
            buffers: Buffers::new(),
            store: Some(store),
            shell: Shell::default(),
            tools: tool_defs(),
            mcp: mcp::Plan::default(),
            scope: permissions::Scope::default(),
            receipts: Vec::new(),
            hooks: hooks::Plan::default(),
            goal: None,
            delegation: delegation::Context::default(),
            cancel,
            steering,
        },
        move |e| events.send(e).unwrap(),
        |r| {
            approvals.borrow_mut().push(r.tool);
            Decision::Allow
        },
    );
    for event in received {
        app.agent_update(turn, event);
    }
    fixture.join().unwrap();
    assert_eq!(approved, ["write_file", "run_command"]);
    assert_eq!(
        fs::read_to_string(root.join("a")).unwrap(),
        "second",
        "{:?}",
        app.agent.chat.messages
    );
    assert_eq!(app.agent.chat.changes.len(), 3);
    assert!(app.agent.chat.messages.iter().any(|m| matches!(&m.role, Role::Tool(t) if t.call.name == "run_command" && t.status == ToolStatus::Failed)));
    fs::write(root.join("c"), "personal edit").unwrap();
    drop(app);
    let mut app = app_for(&root, state.path());
    app.open_agent_chat(&id).unwrap();
    app.undo_agent_turn(&["all"]).unwrap();
    assert_eq!(fs::read_to_string(root.join("a")).unwrap(), "before A");
    assert_eq!(fs::read(root.join("b")).unwrap(), [0, 253]);
    assert_eq!(fs::read_to_string(root.join("c")).unwrap(), "personal edit");
}
