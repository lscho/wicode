use super::*;
use crate::app::snapshot::{blank_app, paint_once};
use std::process::Command;
use std::time::Instant;

const FIXTURE: &str = "WINC_MEASURE_SAVED_BODIES";
const PAIRS: usize = 160;
const TAIL: usize = 48;

#[test]
#[ignore = "measures a release process restoring a transcript with large saved bodies"]
fn cold_process_restores_long_replies_and_tool_results() {
    if let Some(root) = std::env::var_os(FIXTURE).map(PathBuf::from) {
        let start = Instant::now();
        let mut app = blank_app(false);
        app.store.state_path = Some(root.join("state.json"));
        let open = Instant::now();
        app.open_folder_now(&root.join("project"));
        app.show_agent_tab();
        let opened = open.elapsed();
        assert_eq!(app.agent.chat.messages.len(), PAIRS * 2 + TAIL);
        let resident = app
            .agent
            .chat
            .messages
            .iter()
            .map(|m| m.text.preview().len())
            .sum::<usize>();
        paint_once(&mut app);
        let first = start.elapsed();
        let rendered = app.agent.chat.layout.cached_rows();
        assert!((1..100).contains(&rendered));
        let search = Instant::now();
        app.find_agent_message("saved match 037");
        let searched = search.elapsed();
        let hit = app.agent.chat.layout.search.as_ref().unwrap();
        assert_eq!(hit.total(), 1);
        assert_eq!(hit.active.unwrap().row, 37 * 2 + 1);
        eprintln!(
            "bodies: open={opened:?}, first={first:?}, search={searched:?}, resident={resident}, rows={rendered}"
        );
        return;
    }

    let scratch = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    let test_thread = std::thread::current();
    let png = winc_editor::paste::encode_png(36, 24, &[92, 120, 154, 255].repeat(36 * 24)).unwrap();
    for inline in [true, false] {
        let variant = if inline { "inline" } else { "archived" };
        let root = scratch.path().join(variant);
        let project = root.join("project");
        fs::create_dir_all(project.join("captures")).unwrap();
        for i in 0..12 {
            fs::write(
                project.join("captures").join(format!("result-{i}.png")),
                &png,
            )
            .unwrap();
        }
        let mut app = App::for_test(Default::default(), Default::default());
        app.store.state_path = Some(root.join("state.json"));
        app.open_folder_now(&project);
        let chat = &mut app.agent.chat;
        for i in 0..PAIRS {
            let content: String = (0..750)
                .map(|line| {
                    format!("pub const ENTRY_{i}_{line}: &str = \"configuration path {line}\";\n")
                })
                .collect();
            let output = format!("{content}// provider read result {}\n", i);
            chat.messages.push(Message {
                role: Role::Tool(Activity {
                    call: ai::ToolCall {
                        id: format!("file-{i}"),
                        name: "read_file".into(),
                        arguments: r#"{"path":"src/config.rs"}"#.into(),
                    },
                    status: ToolStatus::Done,
                    expanded: false,
                    history: Default::default(),
                }),
                text: output.into(),
            });
            let capture = i % 12;
            let markdown = format!(
                "## 配置记录 {i}\n\n![配置预览](captures/result-{capture}.png)\n\n~~~rust\n{content}// saved match {i:03}\n~~~"
            );
            chat.messages.push(Message {
                role: Role::Assistant,
                text: markdown.into(),
            });
        }
        for i in 0..TAIL {
            let capture = i % 12;
            chat.messages.push(Message {
                role: Role::Assistant,
                text: format!("近期答复 {i}。 ![预览](captures/result-{capture}.png)").into(),
            });
        }
        chat.save(true).unwrap();
        if inline {
            // Write the former manifest with the same immutable visible blocks
            // and full inline text. The current reader continues to accept it.
            let dir = chat.sessions.directory.as_ref().unwrap();
            let saved = dir.join(format!("{}.jsonl", chat.sessions.id));
            let record = fs::read_to_string(&saved).unwrap();
            let (header, manifest) = record.split_once('\n').unwrap();
            let Json::Object(mut fields) = Json::parse(manifest).unwrap() else {
                unreachable!()
            };
            let (ids, tail) = Blocks::default()
                .save(
                    dir,
                    &chat.messages,
                    chat.messages.len(),
                    blocks::visible_bytes,
                    write_message,
                )
                .unwrap();
            fields.insert("version".into(), Json::Number(2.0));
            fields.insert("history_blocks".into(), ids);
            fields.insert("messages".into(), tail);
            fs::write(
                saved,
                format!("{header}\n{}", Json::Object(fields).compact()),
            )
            .unwrap();
        }
        drop(app);
        for _ in 0..3 {
            let mut child = if cfg!(target_os = "macos") {
                let mut command = Command::new("/usr/bin/time");
                command.arg("-l").arg(&exe);
                command
            } else {
                Command::new(&exe)
            };
            let out = child
                .args([
                    "--exact",
                    test_thread.name().unwrap(),
                    "--ignored",
                    "--nocapture",
                ])
                .env(FIXTURE, &root)
                .output()
                .unwrap();
            let metrics = String::from_utf8_lossy(&out.stderr);
            assert!(
                out.status.success() && metrics.contains("bodies:"),
                "{metrics}"
            );
            for line in metrics.lines().filter(|line| {
                line.contains("bodies:") || line.contains("maximum resident set size")
            }) {
                eprintln!("{variant}: {line}");
            }
        }
    }
}
