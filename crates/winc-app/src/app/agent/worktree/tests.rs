use super::*;
use crate::winc::Winc;
use std::fs;
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

struct Project {
    repo: PathBuf,
    folder: PathBuf,
    state: PathBuf,
    _temp: tempfile::TempDir,
}

impl Project {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let repo = base.join("project");
        let folder = repo.join("src");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("code.txt"), "original\n").unwrap();
        fs::write(folder.join("other.txt"), "original\n").unwrap();
        fs::write(repo.join("outside"), "original\n").unwrap();
        fs::write(repo.join(".gitignore"), "ignored\n").unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["add", "."]);
        git(
            &repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-qm",
                "start",
            ],
        );
        Self {
            repo,
            folder,
            state: base.join("state.json"),
            _temp: temp,
        }
    }

    fn open(&self) -> App {
        let mut app = App::for_test(Default::default(), Default::default());
        app.store.state_path = Some(self.state.clone());
        app.open_folder_now(&self.folder);
        app
    }
}

fn choose_handoff(app: &mut App, command: &str) {
    let index = app
        .agent_actions()
        .iter()
        .position(|(name, _)| *name == command)
        .unwrap();
    app.choose_agent_action(index);
}

#[test]
fn named_worktree_archives_and_restores_the_same_checkout_and_index() {
    let project = Project::new();
    let local = &project.folder;
    fs::write(local.join("code.txt"), "staged\n").unwrap();
    git(&project.repo, &["add", "src/code.txt"]);
    fs::write(local.join("code.txt"), "working\n").unwrap();
    fs::write(local.join("ignored"), "project settings\n").unwrap();
    fs::write(project.repo.join("ignored"), "outside project\n").unwrap();
    let staged = git(&project.repo, &["diff", "--cached", "--binary"]);

    let mut app = project.open();
    app.config.git_worktree_copy = vec!["ignored".into()];
    assert!(app.agent_local_command("/worktree new feature/整理"));
    let tree = app.agent.chat.active_worktree().cloned().unwrap();
    let id = app.agent.chat.session_id().to_owned();
    tree.validate(local).unwrap();
    assert_eq!(app.agent.chat.title(), "feature/整理");
    assert_eq!(
        git(&tree.cwd, &["branch", "--show-current"]).trim(),
        "feature/整理"
    );
    assert_eq!(git(&tree.cwd, &["diff", "--cached", "--binary"]), staged);
    assert_eq!(
        fs::read_to_string(tree.cwd.join("ignored")).unwrap(),
        "project settings\n"
    );
    assert!(!tree.checkout.join("ignored").exists());
    fs::write(tree.cwd.join("untracked"), "preserve me\n").unwrap();

    choose_handoff(&mut app, "/worktree archive");
    assert!(!tree.checkout.exists());
    assert!(tree.is_archived(local));
    assert_eq!(
        app.check_agent_worktree(),
        Err(t!("agent-worktree-restore-needed").to_owned())
    );
    drop(app);

    let mut app = project.open();
    assert_eq!(app.agent.chat.session_id(), id);
    assert_eq!(app.agent.chat.worktree.as_ref(), Some(&tree));
    // A new path at the original location must survive a failed restore.
    fs::create_dir(&tree.checkout).unwrap();
    fs::write(tree.checkout.join("other"), "leave in place").unwrap();
    assert!(app.agent_local_command("/worktree restore"));
    assert_eq!(
        fs::read_to_string(tree.checkout.join("other")).unwrap(),
        "leave in place"
    );
    assert!(tree.is_archived(local));
    fs::remove_file(tree.checkout.join("other")).unwrap();
    fs::remove_dir(&tree.checkout).unwrap();

    choose_handoff(&mut app, "/worktree restore");
    assert!(app.agent_local_command("/worktree restore"));
    tree.validate(local).unwrap();
    assert!(!tree.is_archived(local));
    assert_eq!(app.agent_root(), Some(tree.cwd.as_path()));
    assert_eq!(
        git(&tree.cwd, &["branch", "--show-current"]).trim(),
        "feature/整理"
    );
    assert_eq!(git(&tree.cwd, &["diff", "--cached", "--binary"]), staged);
    assert_eq!(
        git(&project.repo, &["diff", "--cached", "--binary"]),
        staged
    );
    for (name, expected) in [
        ("code.txt", "working\n"),
        ("ignored", "project settings\n"),
        ("untracked", "preserve me\n"),
    ] {
        assert_eq!(fs::read_to_string(tree.cwd.join(name)).unwrap(), expected);
    }
    app.open_path(&tree.cwd.join("code.txt"));
    assert_eq!(
        app.relocate_agent_worktree(true),
        Err(t!("agent-worktree-close-first").to_owned())
    );
}

#[test]
fn handoff_round_trip_keeps_chat_draft_model_history_and_both_indexes() {
    let project = Project::new();
    let local = &project.folder;
    fs::write(local.join("code.txt"), "staged\n").unwrap();
    git(&project.repo, &["add", "src/code.txt"]);
    fs::write(local.join("code.txt"), "working\n").unwrap();
    fs::write(local.join("new"), "untracked\n").unwrap();
    fs::write(local.join("ignored"), "local only\n").unwrap();
    fs::write(project.repo.join("outside"), "out of scope\n").unwrap();
    let index = git(&project.repo, &["diff", "--cached", "--binary"]);
    let head = git(&project.repo, &["rev-parse", "HEAD"]);
    let mut app = project.open();
    app.agent
        .chat
        .wire
        .push(ChatMessage::new("user", "keep this question"));
    app.agent.chat.messages.push(Message {
        role: Role::User,
        text: "keep this question".into(),
    });
    app.agent.chat.messages.push(Message {
        role: Role::Assistant,
        text: "```rs\nfn main() {}\n```".into(),
    });
    app.agent.chat.folded_code.insert(1, BTreeSet::from([0]));
    app.agent.chat.input.set_text("草稿");
    let id = app.agent.chat.session_id().to_owned();
    choose_handoff(&mut app, "/handoff worktree");
    let tree = app
        .agent
        .chat
        .active_worktree()
        .cloned()
        .unwrap_or_else(|| {
            panic!(
                "handoff should create a worktree: {:?}",
                app.agent.chat.messages
            )
        });
    assert_eq!(app.agent_root(), Some(tree.cwd.as_path()));
    assert_eq!(
        git(&tree.checkout, &["diff", "--cached", "--binary"]),
        index
    );
    assert_eq!(
        git(&tree.cwd, &["status", "--porcelain", "--", "."]),
        git(local, &["status", "--porcelain", "--", "."])
    );
    assert!(!tree.cwd.join("ignored").exists());
    assert_eq!(
        fs::read_to_string(tree.checkout.join("outside")).unwrap(),
        "original\n"
    );
    fs::write(tree.cwd.join("code.txt"), "from tree\n").unwrap();
    fs::write(tree.cwd.join("binary"), [0, 255, 8]).unwrap();
    // One of several reviewed files has already reached the destination.
    fs::write(local.join("binary"), [0, 255, 8]).unwrap();
    fs::write(local.join("other.txt"), "edited locally while away\n").unwrap();
    choose_handoff(&mut app, "/handoff local");
    assert_eq!(
        app.agent_root(),
        Some(local.as_path()),
        "handoff history: {:?}",
        app.agent.chat.messages
    );
    assert_eq!(
        fs::read_to_string(local.join("code.txt")).unwrap(),
        "from tree\n"
    );
    assert_eq!(fs::read(local.join("binary")).unwrap(), [0, 255, 8]);
    drop(app);
    let mut app = project.open();
    assert_eq!(app.agent_root(), Some(local.as_path()));
    assert_eq!(app.agent.chat.worktree.as_ref(), Some(&tree));
    fs::write(local.join("code.txt"), "back to the tree\n").unwrap();
    fs::remove_file(local.join("new")).unwrap();
    choose_handoff(&mut app, "/handoff worktree");
    assert_eq!(app.agent_root(), Some(tree.cwd.as_path()));
    assert_eq!(
        fs::read_to_string(tree.cwd.join("code.txt")).unwrap(),
        "back to the tree\n"
    );
    assert_eq!(
        fs::read_to_string(tree.cwd.join("other.txt")).unwrap(),
        "edited locally while away\n"
    );
    assert!(!tree.cwd.join("new").exists());
    assert_eq!(
        git(&tree.checkout, &["diff", "--cached", "--binary"]),
        index
    );
    assert_eq!(git(&project.repo, &["diff", "--cached", "--binary"]), index);
    assert_eq!(git(&project.repo, &["rev-parse", "HEAD"]), head);
    drop(app);
    let mut app = project.open();
    assert_eq!(app.agent_root(), Some(tree.cwd.as_path()));
    assert_eq!(app.agent.chat.session_id(), id);
    assert_eq!(app.agent.chat.messages[0].text, "keep this question");
    assert_eq!(
        app.agent.chat.folded_code.get(&1),
        Some(&BTreeSet::from([0]))
    );
    assert_eq!(app.agent.chat.input.text(), "草稿");
    let chat = &mut app.agent.chat;
    if let Some(saved) = chat.deferred_wire() {
        chat.install_model_history(saved.read(None).unwrap());
    }
    assert_eq!(chat.wire[0].content, "keep this question");
}

#[test]
fn handoff_conflict_and_unsaved_edits_leave_the_chat_and_files_at_source() {
    let project = Project::new();
    let mut app = project.open();
    app.open_path(&project.folder.join("code.txt"));
    app.run(winc_editor::Command::Insert("unsaved".into()));
    assert!(
        app.handoff_agent_chat(ChatCheckout::Worktree)
            .unwrap_err()
            .contains("code.txt")
    );
    assert!(app.agent.chat.worktree.is_none());
    assert!(app.editor.active().unwrap().is_dirty());
    drop(app);
    let mut app = project.open();
    choose_handoff(&mut app, "/handoff worktree");
    let tree = app.agent.chat.active_worktree().cloned().unwrap();
    fs::write(tree.cwd.join("code.txt"), "tree\n").unwrap();
    fs::write(tree.cwd.join("additional"), "tree only\n").unwrap();
    fs::write(project.folder.join("code.txt"), "local\n").unwrap();
    choose_handoff(&mut app, "/handoff local");
    let row = app.agent.chat.messages.last().unwrap();
    assert!(matches!(&row.role, Role::Tool(t) if t.status == ToolStatus::Failed));
    assert!(
        row.text.contains("code.txt"),
        "handoff failed before checking the conflicting file: {}",
        row.text.preview()
    );
    assert_eq!(app.agent_root(), Some(tree.cwd.as_path()));
    assert!(!project.folder.join("additional").exists());
    assert_eq!(
        fs::read_to_string(project.folder.join("code.txt")).unwrap(),
        "local\n"
    );
    fs::write(project.folder.join("code.txt"), "original\n").unwrap();
    app.open_path(&project.folder.join("code.txt"));
    app.run(winc_editor::Command::Insert("draft".into()));
    choose_handoff(&mut app, "/handoff local");
    assert_eq!(app.agent_root(), Some(tree.cwd.as_path()));
    assert!(app.editor.active().unwrap().is_dirty());
    assert!(!project.folder.join("additional").exists());
    assert_eq!(
        fs::read_to_string(project.folder.join("code.txt")).unwrap(),
        "original\n"
    );
    drop(app);
    let mut app = project.open();
    choose_handoff(&mut app, "/handoff local");
    assert_eq!(app.agent_root(), Some(project.folder.as_path()));
    fs::write(project.folder.join("code.txt"), "local again\n").unwrap();
    fs::write(tree.cwd.join("code.txt"), "independent tree edit\n").unwrap();
    choose_handoff(&mut app, "/handoff worktree");
    assert_eq!(app.agent_root(), Some(project.folder.as_path()));
    assert_eq!(
        fs::read_to_string(tree.cwd.join("code.txt")).unwrap(),
        "independent tree edit\n"
    );
}

#[test]
fn source_edits_in_another_window_are_included_in_the_handoff_check() {
    let project = Project::new();
    let mut winc = Winc::new(None, None);
    let owner = winc.add_detached(project.open());
    let other = winc.add_detached(App::for_test(Default::default(), Default::default()));
    winc.app(other).open_path(&project.folder.join("code.txt"));
    winc.app(other)
        .run(winc_editor::Command::Insert("unsaved".into()));
    winc.settle_for_test();
    let app = winc.app(owner);
    assert!(
        app.handoff_agent_chat(ChatCheckout::Worktree)
            .unwrap_err()
            .contains("code.txt")
    );
    assert!(app.agent.chat.worktree.is_none());
    assert!(winc.app(other).editor.active().unwrap().is_dirty());
}

#[test]
fn interrupted_first_handoff_finds_the_owned_checkout_and_rechecks_the_source() {
    let project = Project::new();
    let mut app = project.open();
    app.agent.chat.input.set_text("saved before handoff");
    app.write_agent_chat().unwrap();
    let tree = app
        .chat_checkout_path(&project.folder, app.agent.chat.session_id())
        .unwrap();
    let git = Git::find(app.format.formatter.shell()).unwrap();
    git.create_chat_worktree(&project.folder, &tree, None, None, None, &Cancel::default())
        .unwrap();
    drop(app);
    fs::write(project.folder.join("code.txt"), "after interruption\n").unwrap();
    let mut app = project.open();
    assert_eq!(app.agent_root(), Some(project.folder.as_path()));
    choose_handoff(&mut app, "/handoff worktree");
    assert_eq!(app.agent.chat.active_worktree(), Some(&tree));
    assert_eq!(
        fs::read_to_string(tree.cwd.join("code.txt")).unwrap(),
        "after interruption\n"
    );
    fs::write(tree.cwd.join("code.txt"), "waiting for handoff\n").unwrap();
    let diff = git
        .chat_worktree_patch(&project.folder, &tree, &Cancel::default())
        .unwrap();
    let (turn, _) = app.agent.chat.begin();
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(Ok(Outcome::Patch(
        project.folder.clone(),
        tree.clone(),
        diff,
        Transfer::Handoff(ChatCheckout::Local),
    )))
    .unwrap();
    app.agent.chat.worktree_result = Some(rx);
    app.end_agent_session();
    app.agent_worktree_ready(turn);
    assert_eq!(app.agent.chat.active_worktree(), Some(&tree));
    assert_eq!(
        fs::read_to_string(project.folder.join("code.txt")).unwrap(),
        "after interruption\n"
    );
    choose_handoff(&mut app, "/handoff local");
    assert_eq!(
        fs::read_to_string(project.folder.join("code.txt")).unwrap(),
        "waiting for handoff\n"
    );
}

#[test]
#[cfg(unix)]
#[ignore = "requires the platform command sandbox"]
fn built_in_shell_handoff_runs_in_each_directory() {
    let project = Project::new();
    let mut app = project.open();
    app.format.formatter = winc_editor::format::Formatter::with_vars(vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap()),
        (
            "HOME".into(),
            project.repo.parent().unwrap().as_os_str().to_owned(),
        ),
    ]);
    let check = |app: &App| {
        let root = app.agent_root().unwrap();
        let mut files = Files::open(root, app.agent_buffers()).unwrap();
        let call = ai::ToolCall {
            id: "where".into(),
            name: "run_command".into(),
            arguments: r#"{"command":"pwd -P"}"#.into(),
        };
        let (result, _) = execute(
            &mut files,
            app.format.formatter.shell(),
            &call,
            &Cancel::default(),
            AgentCommandPolicy::Default,
            &|_| Decision::Allow,
            Arc::new(|_| {}),
            &|_| {},
        )
        .unwrap()
        .unwrap();
        assert_eq!(result.lines().next(), root.to_str());
    };
    check(&app);
    choose_handoff(&mut app, "/handoff worktree");
    assert!(app.agent.chat.active_worktree().is_some());
    check(&app);
    choose_handoff(&mut app, "/handoff local");
    assert_eq!(app.agent_root(), Some(project.folder.as_path()));
    check(&app);
}

#[test]
fn background_handoff_checks_the_original_window_and_writes_only_the_reviewed_checkout() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let a = base.join("project");
    let b = base.join("other");
    for dir in [&a, &b] {
        fs::create_dir(dir).unwrap();
        fs::write(dir.join("same.txt"), "original\n").unwrap();
    }
    for args in [
        vec!["init", "-q"],
        vec!["add", "same.txt"],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "start",
        ],
    ] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&a)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let window = || App::for_test(winc_editor::Editor::default(), Default::default());
    let mut winc = Winc::new(None, None);
    let other = winc.add_detached(window());
    winc.app(other).open_folder_now(&b);
    winc.app(other).editor.set_all_locked(true);
    let mut create = true;
    for locked in [true, false] {
        let owner = winc.add_detached(window());
        let app = winc.app(owner);
        app.open_folder_now(&a);
        if create {
            app.create_agent_worktree(Some("HEAD"), false, None)
                .unwrap();
            create = false;
        }
        let tree = app.agent.chat.worktree.clone().unwrap();
        fs::write(tree.cwd.join("same.txt"), "from agent\n").unwrap();
        let git = Git::find(app.format.formatter.shell()).unwrap();
        let diff = git
            .chat_worktree_patch(&a, &tree, &Cancel::default())
            .unwrap();
        assert_eq!(diff.paths, [PathBuf::from("same.txt")]);
        // The worker has read the patch, but its completion event is still in the queue.
        let (turn, _) = app.agent.chat.begin();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(Outcome::Patch(a.clone(), tree, diff, Transfer::Apply)))
            .unwrap();
        app.agent.chat.worktree_result = Some(rx);
        app.agent.chat.handoff_guard = Some(HandoffGuard::default());
        app.editor.set_all_locked(locked);
        app.request_close_window();
        winc.settle_for_test();
        assert_eq!(winc.keys(), [other]);
        winc.route_agent_event(UserEvent::AgentWorktreeReady(turn));
        let expected = if locked { "original\n" } else { "from agent\n" };
        assert_eq!(fs::read_to_string(a.join("same.txt")).unwrap(), expected);
        assert_eq!(
            fs::read_to_string(b.join("same.txt")).unwrap(),
            "original\n"
        );
        assert!(winc.app(other).editor.all_locked());
    }
}
