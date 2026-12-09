use super::*;
use crate::app::snapshot::{blank_app, paint};
use std::process::Command;
use std::time::Instant;

const COUNT: usize = 128;
const FIXTURE: &str = "WINC_COMMAND_HISTORY_MEASURE_FIXTURE";

#[test]
#[ignore = "measures a fresh release process restoring an archived command history"]
fn cold_process_restores_large_command_history() {
    if let Some(fixture) = std::env::var_os(FIXTURE) {
        let fixture = PathBuf::from(fixture);
        let start = Instant::now();
        let mut app = blank_app(false);
        app.store.state_path = Some(fixture.join("state.json"));
        let project = start.elapsed();
        app.open_folder_now(&fixture.join("workspace"));
        let restored = start.elapsed() - project;
        assert_eq!(app.agent.chat.messages.len(), COUNT + 1);
        let visible = app
            .agent
            .chat
            .messages
            .iter()
            .map(|m| m.text.len())
            .sum::<usize>();
        app.show_agent_tab();
        paint(&mut app);
        let first = start.elapsed();
        eprintln!(
            "project and chat {restored:?}, first frame {first:?}, {} rows typeset, visible text {visible} B",
            app.agent.chat.layout.cached_rows()
        );
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let text = sample_output();
    let executable = std::env::current_exe().unwrap();
    for archive in [false, true] {
        let name = if archive { "archived" } else { "inline" };
        let fixture = tmp.path().join(name);
        let project = fixture.join("workspace");
        fs::create_dir_all(&project).unwrap();
        let mut app = App::for_test(Default::default(), Default::default());
        app.store.state_path = Some(fixture.join("state.json"));
        app.open_folder_now(&project);
        let chat = &mut app.agent.chat;
        chat.codex = Some(codex::Session::default());
        chat.messages.push(Message {
            role: Role::User,
            text: "Check the project".into(),
        });
        chat.begin();
        let store = chat.checkpoint_store().unwrap();
        let mut total = 0;
        for i in 0..COUNT {
            let id = format!("build-{i}");
            let text = format!("Run {i}\n{text}exit 1");
            total += text.len();
            chat.update(AgentEvent::Started(ai::ToolCall {
                id: id.clone(),
                name: "run_command".into(),
                arguments: r#"{"command":"cargo test"}"#.into(),
            }));
            let output = if archive {
                let (preview, record) = snapshot(Some(&store), text).unwrap();
                chat.update(AgentEvent::CommandOutput {
                    id: id.clone(),
                    preview,
                    record: Some(record),
                });
                String::new()
            } else {
                truncate(&text)
            };
            chat.update(AgentEvent::Result {
                id,
                status: ToolStatus::Failed,
                wire: ChatMessage::new("assistant", ""),
                output,
            });
        }
        chat.update(AgentEvent::Done);
        app.write_agent_chat().unwrap();
        let compressed: u64 = fs::read_dir(directory(&store))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.metadata().unwrap().len())
            .sum();
        eprintln!("{name}: {COUNT} commands, {total} B received, {compressed} B archived");
        drop(app);

        for _ in 0..3 {
            let mut child = if cfg!(target_os = "macos") {
                let mut cmd = Command::new("/usr/bin/time");
                cmd.arg("-l").arg(&executable);
                cmd
            } else {
                Command::new(&executable)
            };
            let result = child
                .args([
                    "--exact",
                    "app::agent::logs::tests::timings::cold_process_restores_large_command_history",
                    "--ignored",
                    "--nocapture",
                ])
                .env(FIXTURE, &fixture)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let metrics = String::from_utf8_lossy(&result.stderr);
            assert!(metrics.contains("rows typeset"), "{metrics}");
            for line in metrics.lines().filter(|line| {
                line.contains("rows typeset") || line.contains("maximum resident set size")
            }) {
                eprintln!("{name}: {line}");
            }
        }
    }
}
