use super::*;
use winc_config::{Config, State};

#[test]
fn the_import_copies_settings_and_sessions_without_sharing_files() {
    let profile = tempfile::tempdir().unwrap();
    let legacy = profile.path().join("winc");
    let current = profile.path().join("wicode");
    let legacy_config = legacy.join("config.json");
    let shared = profile.path().join("linked-settings.json");
    let original = Config {
        tab_width: Some(4),
        ..Default::default()
    };
    fs::create_dir(&legacy).unwrap();
    fs::write(&shared, original.to_json()).unwrap();
    std::os::unix::fs::symlink(&shared, &legacy_config).unwrap();
    let old_project = profile.path().join("old project");
    fs::create_dir(&old_project).unwrap();
    let mut original_state = State::default();
    original_state.last = Some(old_project.clone());
    original_state.save_to(&legacy.join("state.json")).unwrap();
    for (name, contents) in [
        ("themes/custom.json", "theme"),
        ("backups/old/draft", "unsaved text"),
        ("terminals/old/stdout", "saved terminal output"),
        ("agent-chats/project/turn.jsonl", "saved session"),
        ("agent-chats/project/.lock", "runtime"),
        ("agent-chats/project/cli/.turn.lease", "runtime"),
        ("winc-app.sock", "runtime"),
    ] {
        let file = legacy.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, contents).unwrap();
    }

    assert!(import_profile(&current).unwrap());
    assert_eq!(
        fs::metadata(&current).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let config = current.join("config.json");
    assert!(!fs::symlink_metadata(&config).unwrap().is_symlink());
    let (base, problems) = Config::load_from(&config);
    assert!(problems.is_empty());
    assert_eq!(base.tab_width, Some(4));
    let changed = Config {
        tab_width: Some(2),
        ..base.clone()
    };
    changed.save_to(&config, &base).unwrap();
    assert_eq!(Config::load_from(&legacy_config).0.tab_width, Some(4));
    assert_eq!(fs::read_to_string(&shared).unwrap(), original.to_json());

    let state = current.join("state.json");
    let mut changed = State::load_from(&state);
    assert_eq!(changed.last.as_deref(), Some(old_project.as_path()));
    changed.last = None;
    changed.save_to(&state).unwrap();
    assert_eq!(
        State::load_from(&legacy.join("state.json")).last,
        original_state.last
    );
    assert_eq!(
        fs::read_to_string(current.join("themes/custom.json")).unwrap(),
        "theme"
    );
    assert_eq!(
        fs::read_to_string(current.join("backups/old/draft")).unwrap(),
        "unsaved text"
    );
    assert_eq!(
        fs::read_to_string(current.join("terminals/old/stdout")).unwrap(),
        "saved terminal output"
    );
    let chat = "agent-chats/project/turn.jsonl";
    assert_eq!(
        fs::read_to_string(current.join(chat)).unwrap(),
        "saved session"
    );
    fs::write(current.join(chat), "continued in WiCode").unwrap();
    assert_eq!(
        fs::read_to_string(legacy.join(chat)).unwrap(),
        "saved session"
    );
    for name in [
        "agent-chats/project/.lock",
        "agent-chats/project/cli/.turn.lease",
        "winc-app.sock",
    ] {
        assert!(!current.join(name).exists(), "{name}");
    }

    let later = Config {
        tab_width: Some(8),
        ..original
    };
    later.save_to(&legacy_config, &base).unwrap();
    assert!(!import_profile(&current).unwrap());
    assert_eq!(Config::load_from(&config).0.tab_width, Some(2));
    assert_eq!(Config::load_from(&legacy_config).0.tab_width, Some(8));
}

#[test]
fn simultaneous_imports_publish_one_complete_profile() {
    use std::sync::Barrier;

    let profile = tempfile::tempdir().unwrap();
    let legacy = profile.path().join("winc");
    let current = profile.path().join("wicode");
    assert!(!import_profile(&current).unwrap());
    fs::create_dir(&legacy).unwrap();
    fs::write(legacy.join("config.json"), "settings").unwrap();
    fs::write(legacy.join("state.json"), "state").unwrap();
    let ready = Barrier::new(4);
    let published = std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    ready.wait();
                    import_profile(&current).unwrap()
                })
            })
            .collect();
        jobs.into_iter()
            .map(|job| usize::from(job.join().unwrap()))
            .sum::<usize>()
    });
    assert_eq!(published, 1);
    assert_eq!(
        fs::read_to_string(current.join("config.json")).unwrap(),
        "settings"
    );
    assert_eq!(
        fs::read_to_string(current.join("state.json")).unwrap(),
        "state"
    );
    assert_eq!(fs::read_dir(profile.path()).unwrap().count(), 2);
}
