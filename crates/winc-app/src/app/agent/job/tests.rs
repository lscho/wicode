//! Deterministic, multi-request tasks through the real model transport and job loop.
use super::super::test_server::{answer, calls, send, serve_requests};
use super::*;
use std::{fs, net::TcpListener, sync::mpsc};

fn run_task(
    root: &Path,
    task: &str,
    script: Vec<Json>,
    approve: impl Fn(ApprovalRequest) -> Decision,
) -> (Vec<Json>, Vec<AgentEvent>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = winc_config::Config {
        ai_base_url: Some(format!("http://{}/v1", listener.local_addr().unwrap())),
        ai_model: Some("fixture".into()),
        ai_timeout: Some(10),
        ..Default::default()
    };
    let (stop, stop_rx) = mpsc::channel();
    let count = script.len();
    let model = std::thread::spawn(move || {
        let mut requests = Vec::new();
        serve_requests(listener, stop_rx, |conn, body| {
            send(conn, &script[requests.len()], 32, true);
            requests.push(Json::parse(&body).unwrap());
        });
        requests
    });
    let mut tools = tool_defs();
    visual::offer(&mut tools, None);
    let history = vec![
        ChatMessage::new("system", system_prompt(locale(), Some(root), None, &tools)),
        ChatMessage::new("user", task),
    ];
    let (tx, rx) = mpsc::channel();
    agent_job(
        Job {
            endpoint: Endpoint::from_config(&config).unwrap(),
            history,
            root: Some(root.to_path_buf()),
            buffers: Buffers::new(),
            store: None,
            shell: Shell::default(),
            tools,
            mcp: mcp::Plan::default(),
            scope: permissions::Scope::default(),
            receipts: vec![],
            hooks: hooks::Plan::default(),
            goal: None,
            delegation: delegation::Context::default(),
            cancel: Cancel::default(),
            steering: mpsc::channel().1,
        },
        move |event| tx.send(event).unwrap(),
        approve,
    );
    drop(stop);
    let requests = model.join().unwrap();
    let events = rx.try_iter().collect::<Vec<_>>();
    for event in &events {
        if let AgentEvent::Failed(err) = event {
            panic!("{err}");
        }
    }
    assert_eq!(requests.len(), count);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, AgentEvent::FinalAnswer(_)))
            .count(),
        1
    );
    (requests, events)
}

fn messages(body: &Json) -> &[Json] {
    body.get("messages").unwrap().as_array().unwrap()
}

#[test]
fn code_task_continues_after_an_announcement_pages_reads_edits_then_verifies() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    fs::write(root.join("main.txt"), "first\nsecond\nthird\n").unwrap();
    let (requests, events) = run_task(
        &root,
        "修改 main.txt 和说明文件",
        vec![
            answer("我先检查文件。"),
            calls(&[
                ("page", "read_file", r#"{"path":"main.txt","limit":1}"#),
                (
                    "find",
                    "search_files",
                    r#"{"query":"Th.rd","regex":true,"case_sensitive":false}"#,
                ),
            ]),
            calls(&[("tail", "read_file", r#"{"path":"main.txt","offset":1}"#)]),
            calls(&[
                (
                    "edit",
                    "edit_file",
                    r#"{"path":"main.txt","edits":[{"old_text":"first","new_text":"A"},{"old_text":"third","new_text":"C"}]}"#,
                ),
                (
                    "notes",
                    "write_file",
                    r#"{"path":"notes.txt","content":"documented"}"#,
                ),
                ("verify", "read_file", r#"{"path":"main.txt"}"#),
            ]),
            answer("已完成。"),
        ],
        |_| Decision::Allow,
    );
    assert_eq!(
        fs::read_to_string(root.join("main.txt")).unwrap(),
        "A\nsecond\nC\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("notes.txt")).unwrap(),
        "documented"
    );
    assert!(requests[1].compact().contains(completion::RESUME));
    let rows = messages(&requests[2]);
    let receipts = &rows[rows.len() - 2..];
    assert_eq!(
        receipts[0].get("tool_call_id").unwrap().as_str(),
        Some("page")
    );
    assert!(receipts[0].compact().contains("next_offset=1"));
    assert!(receipts[1].compact().contains("third"));
    assert!(
        messages(&requests[4])
            .last()
            .unwrap()
            .compact()
            .contains("3: C")
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, AgentEvent::Changed(_)))
            .count(),
        2
    );
}

#[test]
fn a_failed_batch_or_open_checklist_gets_one_completion_check() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let (requests, events) = run_task(
        &root,
        "Update the module",
        vec![
            calls(&[
                ("plan", "update_plan", r#"{"plan":"- [ ] update module"}"#),
                (
                    "edit",
                    "write_file",
                    r#"{"path":"notes","content":"sample"}"#,
                ),
                (
                    "missing",
                    "edit_file",
                    r#"{"path":"missing","old_text":"a","new_text":"b"}"#,
                ),
            ]),
            answer("已完成。"),
            calls(&[("fixed", "write_file", r#"{"path":"new","content":"fixed"}"#)]),
            answer("已完成其他修改。"),
        ],
        |approval| {
            assert_eq!(approval.call_id, "fixed");
            Decision::Allow
        },
    );
    assert!(!root.join("notes").exists());
    assert!(root.join("new").exists());
    assert!(requests[1].compact().contains("failed preflight"));
    assert!(
        messages(&requests[2])
            .last()
            .unwrap()
            .compact()
            .contains(completion::RECHECK)
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, AgentEvent::Rechecking(_)))
            .count(),
        1
    );
}

#[test]
fn visual_attachments_follow_all_receipts_and_only_approved_pixels_reach_the_model() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let picture = |r| winc_editor::paste::encode_png(8, 4, &[r, 20, 51, 255].repeat(32)).unwrap();
    fs::write(root.join("ok.png"), picture(2)).unwrap();
    fs::write(root.join("private.png"), picture(3)).unwrap();
    let (requests, events) = run_task(
        &root,
        "Inspect project images",
        vec![
            calls(&[
                ("a", "view_image", r#"{"path":"ok.png"}"#),
                ("b", "view_image", r#"{"path":"private.png"}"#),
                ("c", "list_files", "{}"),
            ]),
            answer("One screenshot checked."),
        ],
        |req| {
            if req.call_id == "a" {
                Decision::Allow
            } else {
                Decision::Deny
            }
        },
    );
    let rows = messages(&requests[1]);
    let tail = &rows[rows.len() - 4..];
    for (row, id) in tail.iter().zip(["a", "b", "c"]) {
        assert_eq!(row.get("tool_call_id").unwrap().as_str(), Some(id));
        assert!(!row.compact().contains("base64"));
    }
    let images = tail[3].compact();
    assert!(images.contains(&*ai::image_data(&picture(2)).unwrap()));
    assert!(!images.contains(&*ai::image_data(&picture(3)).unwrap()));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Result {
            status: ToolStatus::Denied,
            ..
        }
    )));
}
