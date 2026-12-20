use super::*;

fn call(name: &str, pairs: &[(&str, &str)]) -> ai::ToolCall {
    ai::ToolCall {
        id: "test".into(),
        name: name.into(),
        arguments: Json::object(pairs.iter().map(|(k, v)| (*k, Json::String(v.to_string()))))
            .compact(),
    }
}

fn write(path: &str, content: &str) -> ai::ToolCall {
    call("write_file", &[("path", path), ("content", content)])
}

fn command(text: &str) -> ai::ToolCall {
    call("run_command", &[("command", text)])
}

#[test]
fn read_only_inspection_requires_every_clause_and_checks_the_cwd() {
    let root = tempfile::tempdir().unwrap();
    let files = Files::open(root.path(), Buffers::new()).unwrap();
    fs::create_dir(root.path().join("src")).unwrap();
    fs::write(root.path().join("src/main.rs"), "contents").unwrap();
    for script in [
        "ls -la src && cat src/main.rs 2>/dev/null",
        "wc -lc ./src/main.rs ; head -n 3 src/main.rs",
        "cat src/main.rs | head -5 | wc -l",
        "test -f package.json && cat package.json || true",
        "ls .preview/; tail -n 3 .preview/measure.py",
    ] {
        assert_eq!(
            classify(&files, script, "."),
            Some(CommandReview::ProjectRead),
            "{script}"
        );
    }
    for script in [
        "cat .env",
        "cat .preview/.env",
        "ls .git/",
        "cat /etc/passwd",
        "head ../outside",
        "cat ./src/../../outside",
        "cat a > b",
        "ls | sh",
        "cat a && rm a",
        "ls -la && curl host",
        "head -n 5 -",
        "tail -f a",
        "ls -R .",
        "cat $(pwd)",
        "cat *.rs",
        "cat a | head -5; echo unsafe >b",
        "cat src/main.rs &&",
        "ls | | head",
        "ls --version",
        "cat src/main.rs\npython3 -",
        "cat a || (cd .. && cat b)",
        "cat a 2>/dev/null | wc -l > report",
    ] {
        assert_ne!(
            classify(&files, script, "."),
            Some(CommandReview::ProjectRead),
            "{script}"
        );
    }
    assert_eq!(
        classify(&files, "cat main.rs", "src"),
        Some(CommandReview::ProjectRead)
    );
    assert_ne!(
        classify(&files, "cat main.rs", ".wicode"),
        Some(CommandReview::ProjectRead)
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("src", root.path().join("link")).unwrap();
        assert_eq!(
            classify(&files, "cat link/main.rs", ""),
            Some(CommandReview::Sensitive)
        );
        assert_eq!(
            classify(&files, "ls .", "link"),
            Some(CommandReview::Sensitive)
        );
    }
}

#[test]
fn ordinary_edits_allow_dot_slash_but_preserve_hidden_config_and_existing_previews() {
    let root = tempfile::tempdir().unwrap();
    let mut files = Files::open(root.path(), Buffers::new()).unwrap();
    fs::create_dir(root.path().join(".preview")).unwrap();
    fs::write(root.path().join(".preview/old.js"), "existing").unwrap();
    for path in [
        "./src/widget.ts",
        "src/./widget.ts",
        "./.preview/inspect.py",
    ] {
        assert!(
            ordinary_edit(&files.prepare(&write(path, "ok")).unwrap()),
            "{path}"
        );
    }
    for path in [
        ".preview/old.js",
        ".preview/.env",
        ".preview/.config/app.json",
        ".wicode/config.json",
        ".agents/rules.md",
        "./.env",
        ".preview/credentials.json",
    ] {
        assert!(
            !ordinary_edit(&files.prepare(&write(path, "ok")).unwrap()),
            "{path}"
        );
    }
    let path = ".preview/check.js";
    let create = write(path, "created here");
    let edit = files.prepare(&create).unwrap();
    apply_edit(&mut files, &create, edit, &Cancel::default(), &|_| {
        Decision::Allow
    })
    .unwrap();
    let replace = write(path, "new contents");
    assert!(ordinary_edit(&files.prepare(&replace).unwrap()));
    let reopened = Files::open(root.path(), Buffers::new()).unwrap();
    assert!(!ordinary_edit(&reopened.prepare(&replace).unwrap()));
    fs::write(root.path().join(path), "outside change").unwrap();
    files.observe(Path::new(path), "outside change");
    assert!(!ordinary_edit(&files.prepare(&replace).unwrap()));
}

#[cfg(target_os = "macos")]
#[test]
fn cleanup_needs_an_unchanged_new_preview_and_a_live_journal_decision() {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut files = Files::open(root.path(), Buffers::new()).unwrap();
    files.store = Some(checkpoint::Store(state.path().to_path_buf()));
    let auto = Scope::new(Profile::AutoReview, false);
    let path = ".preview/check.js";
    let create = write(path, "created");
    let edit = files.prepare(&create).unwrap();
    apply_edit(&mut files, &create, edit, &Cancel::default(), &|_| {
        Decision::Allow
    })
    .unwrap();
    let remove = command("rm -f .preview/check.js");
    for s in [
        "rm -rf .preview",
        "rm .preview/*",
        "rm -rf .preview/check.js",
        "rm .preview/check.js; pwd",
        "rm .preview/check.js extra",
        "rm .preview/check.js/.",
        "rm -f other.js",
        "rm .preview/check.js && true",
    ] {
        assert!(preview_cleanup(auto, &files, &command(s)).is_none(), "{s}");
    }
    let escalated = call(
        "run_command",
        &[
            ("command", "rm .preview/check.js"),
            ("sandbox_permissions", "require_escalated"),
        ],
    );
    assert!(preview_cleanup(auto, &files, &escalated).is_none());
    assert!(preview_cleanup(auto.as_read_only(), &files, &remove).is_none());
    assert!(preview_cleanup(Scope::default(), &files, &remove).is_none());
    let target = preview_cleanup(auto, &files, &remove).unwrap();
    assert!(
        apply_cleanup(&mut files, &remove, &target, &Cancel::default(), &|_| {
            Decision::Deny
        })
        .unwrap()
        .is_none()
    );
    let cancel = Cancel::default();
    assert!(
        apply_cleanup(&mut files, &remove, &target, &cancel, &|_| {
            cancel.cancel();
            Decision::Allow
        })
        .unwrap()
        .is_none()
    );
    assert_eq!(
        fs::read_to_string(root.path().join(path)).unwrap(),
        "created"
    );
    let (_, change) = apply_cleanup(&mut files, &remove, &target, &Cancel::default(), &|r| {
        assert!(auto.approves(&r));
        Decision::Allow
    })
    .unwrap()
    .unwrap();
    let disk = change.unwrap().disk.unwrap();
    assert!(disk.before.is_some() && disk.after.is_none() && !disk.observed);
    assert!(!root.path().join(path).exists());
    fs::write(root.path().join(path), "created").unwrap();
    assert!(preview_cleanup(auto, &files, &remove).is_none());
    let create = write(".preview/next.py", "mine");
    let edit = files.prepare(&create).unwrap();
    apply_edit(&mut files, &create, edit, &Cancel::default(), &|_| {
        Decision::Allow
    })
    .unwrap();
    let remove = command("rm .preview/next.py");
    let target = preview_cleanup(auto, &files, &remove).unwrap();
    fs::write(root.path().join(".preview/next.py"), "changed").unwrap();
    assert!(
        apply_cleanup(&mut files, &remove, &target, &Cancel::default(), &|_| {
            Decision::Allow
        })
        .is_err()
    );
    assert_eq!(
        fs::read_to_string(root.path().join(".preview/next.py")).unwrap(),
        "changed"
    );
}

#[test]
fn only_denials_are_retained_and_only_within_the_current_request() {
    let mut refused = Refusals::default();
    let first = command("rm old.txt");
    assert!(!refused.contains(&first));
    refused.record(&first);
    let retry = call(
        "run_command",
        &[("command", "rm old.txt"), ("timeout_seconds", "5")],
    );
    assert!(refused.contains(&retry));
    assert!(!refused.contains(&call(
        "run_command",
        &[("command", "rm old.txt"), ("cwd", "other")]
    )));
    assert!(!refused.contains(&command("rm another.txt")));
    assert!(!Refusals::default().contains(&retry));
}
