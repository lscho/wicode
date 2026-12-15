//! 用隔离的用户目录验证首次启动和后续写入，不访问真实配置或模型。

#![cfg(target_os = "macos")]

use std::fs;
use std::process::Command;

#[test]
fn desktop_startup_reads_only_its_own_config() {
    let home = tempfile::tempdir().unwrap();
    let support = home.path().join("Library/Application Support");
    let original = support.join("winc");
    let current = support.join("wicode");
    fs::create_dir_all(&original).unwrap();
    let settings = r#"{"wincOnlyMarker":true}"#;
    fs::write(original.join("config.json"), settings).unwrap();
    fs::write(original.join("state.json"), r#"{"recent":["/original"]}"#).unwrap();

    // 启动流程会先读取设置和状态，再校验差异文件。用缺失的文件在创建窗口前退出。
    let startup = || {
        let output = Command::new(env!("CARGO_BIN_EXE_wicode"))
            .env("HOME", home.path())
            .env_remove("WINC_BENCH")
            .current_dir(home.path())
            .args(["--new-instance", "--diff", "missing-left", "missing-right"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let errors = String::from_utf8(output.stderr).unwrap();
        assert!(errors.contains("missing-left"));
        assert!(!errors.contains("wincOnlyMarker"));
        errors
    };
    startup();
    assert!(!current.join("config.json").exists());
    assert!(!current.join("state.json").exists());
    fs::create_dir_all(&current).unwrap();
    fs::write(current.join("config.json"), r#"{"wicodeOnlyMarker":true}"#).unwrap();
    assert!(startup().contains("wicodeOnlyMarker"));
    assert_eq!(
        fs::read_to_string(original.join("config.json")).unwrap(),
        settings
    );
}

#[test]
fn first_launch_does_not_import_or_modify_winc() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("project");
    fs::create_dir(&project).unwrap();
    let support = home.path().join("Library/Application Support");
    let original = support.join("winc");
    let current = support.join("wicode");
    let run = |prompt: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_wicode"))
            .env("HOME", home.path())
            .current_dir(&project)
            .args(["--agent", "--json", prompt])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };

    // 先生成同一项目的有效记录，模拟过去两款应用使用相同存储格式的情况。
    assert!(run("/memory add original-marker").contains("original-marker"));
    assert!(!original.exists());
    fs::rename(&current, &original).unwrap();
    let settings = r#"{"editor":{"size":18}}"#;
    let recent = r#"{"recent":["/original-only"]}"#;
    fs::write(original.join("config.json"), settings).unwrap();
    fs::write(original.join("state.json"), recent).unwrap();

    run("--sessions");
    assert!(!run("/memory").contains("original-marker"));
    run("/memory add wicode-marker");
    assert!(run("/memory").contains("wicode-marker"));
    assert!(!current.join("config.json").exists());
    assert!(!current.join("state.json").exists());
    assert_eq!(
        fs::read_to_string(original.join("config.json")).unwrap(),
        settings
    );
    assert_eq!(
        fs::read_to_string(original.join("state.json")).unwrap(),
        recent
    );

    fs::rename(&current, support.join("saved-wicode")).unwrap();
    fs::rename(&original, &current).unwrap();
    let records = run("/memory");
    assert!(records.contains("original-marker"));
    assert!(!records.contains("wicode-marker"));
}
