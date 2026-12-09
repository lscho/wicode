use super::*;
use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
use crate::layout::agent::HistoryAction;
use std::fs;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use winc_preview::image::Source;

#[test]
fn builtin_submission_keeps_two_versions_of_the_same_attachment() {
    check_submission(false);
}

#[test]
#[ignore = "requires installed Codex CLI and a loopback listener"]
fn native_submission_keeps_two_versions_of_the_same_attachment() {
    check_submission(true);
}

fn model_reply(conn: &mut TcpStream, native: bool) {
    let item = r#"{"type":"message","id":"response_message","role":"assistant","content":[{"type":"output_text","text":"已核对截图。","annotations":[]}],"status":"completed"}"#;
    let payload = if native {
        format!(
            "event: response.output_item.done\ndata: {{\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{item}}}\n\nevent: response.completed\ndata: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"fixture\",\"status\":\"completed\",\"output\":[{item}],\"usage\":{{\"input_tokens\":12,\"output_tokens\":5,\"total_tokens\":17}}}}}}\n\n"
        )
    } else {
        "data: {\"choices\":[{\"delta\":{\"content\":\"已核对截图。\"}}]}\n\ndata: [DONE]\n\n"
            .to_owned()
    };
    write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len()).unwrap();
}

fn tap(app: &mut App, action: &HistoryAction) {
    paint(app);
    let rect = app
        .hits
        .agent
        .history
        .iter()
        .filter(|(rect, hit)| hit == action && rect.w > 1.0 && rect.h > 1.0)
        .max_by(|(left, _), (right, _)| (left.w * left.h).total_cmp(&(right.w * right.h)))
        .unwrap_or_else(|| panic!("missing {action:?}"))
        .0;
    click(app, (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0));
}

fn snapshot_path(app: &App, row: usize) -> PathBuf {
    let saved = &app.agent.chat.messages[row].sent_images()[0];
    saved.path(&app.agent.chat.attachment_directory().unwrap())
}

fn rgba(picture: &Picture) -> &[u8] {
    match &picture.source {
        Source::Raster(pixels) => &pixels.rgba,
        _ => panic!("expected a raster"),
    }
}

fn check_submission(native: bool) {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let file = root.join("构建 100%.png");
    let colors = [[60, 111, 193, 255], [58, 149, 100, 255]];
    let original =
        colors.map(|rgba| winc_editor::paste::encode_png(250, 92, &rgba.repeat(250 * 92)).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, wait) = mpsc::channel();
    let backend = std::thread::spawn(move || {
        let mut requests = Vec::new();
        test_server::serve_requests(listener, wait, |conn, body| {
            requests.push(body);
            model_reply(conn, native);
        });
        requests
    });
    if native {
        fs::write(state.path().join("config.toml"), format!(
            "model = \"gpt-5.4\"\nmodel_provider = \"fixture\"\n[model_providers.fixture]\nname = \"Loopback\"\nbase_url = \"http://{address}/v1\"\nwire_api = \"responses\"\nsupports_websockets = false\nrequest_max_retries = 0\nstream_max_retries = 0\n[analytics]\nenabled = false\n"
        )).unwrap();
    }
    let open = || {
        let mut app = blank_app(true);
        app.store.state_path = Some(state.path().join("state.json"));
        app.open_folder_now(&root);
        app.config.ai_model = Some("fixture".into());
        app.config.ai_base_url = Some(format!("http://{address}/v1"));
        app.config.ai_timeout = Some(10);
        app.format.formatter = winc_editor::format::Formatter::with_vars(vec![
            ("PATH".into(), std::env::var_os("PATH").unwrap()),
            ("HOME".into(), state.path().as_os_str().to_owned()),
            ("CODEX_HOME".into(), state.path().as_os_str().to_owned()),
            ("HTTP_PROXY".into(), "http://127.0.0.1:1".into()),
            ("HTTPS_PROXY".into(), "http://127.0.0.1:1".into()),
            ("NO_PROXY".into(), "localhost,127.0.0.1".into()),
        ]);
        app.show_agent_editor();
        app
    };
    let mut app = open();
    if native {
        app.new_codex_chat();
    }
    let session = app.agent.chat.session_id().to_owned();
    let mut rows = Vec::new();
    for (version, bytes) in original.iter().enumerate() {
        fs::write(&file, bytes).unwrap();
        let row = app.agent.chat.messages.len();
        let prompt = format!("核对第 {} 次构建的截图 @\"构建 100%.png\"", version + 1);
        app.agent.chat.input.set_text(&prompt);
        app.submit_agent();
        assert_eq!(app.agent.chat.messages[row].text, prompt);
        assert_eq!(
            app.agent.chat.messages[row].sent_images()[0].source,
            "构建 100%.png"
        );
        assert_eq!(fs::read(snapshot_path(&app, row)).unwrap(), *bytes);
        assert!(
            app.agent.chat.messages[row + 1..]
                .iter()
                .any(|m| m.text == "已核对截图。"),
            "{:?}",
            app.agent.chat.messages
        );
        rows.push(row);
    }
    let saved = [snapshot_path(&app, rows[0]), snapshot_path(&app, rows[1])];
    assert_ne!(saved[0], saved[1]);
    drop(stop);
    let requests = backend.join().unwrap();
    assert_eq!(requests.len(), 2);
    for (version, body) in requests.iter().enumerate() {
        let offset = body.rfind("data:image/").expect("model received the image");
        let last = body[offset..].split('"').next().unwrap();
        use base64ct::{Base64, Encoding};
        let bytes = Base64::decode_vec(last.split_once(',').unwrap().1).unwrap();
        if !native {
            assert_eq!(bytes, original[version]);
        }
        let picture = image::load_bytes(&bytes).unwrap();
        assert_eq!(&rgba(&picture)[..4], &colors[version]);
    }

    // The thumbnail and its companion link take different paths.
    paint(&mut app);
    paint(&mut app);
    assert_eq!(app.agent.images.size(&saved[0]), Some((250, 92)));
    assert_eq!(app.agent.images.size(&saved[1]), Some((250, 92)));
    for (version, path) in saved.iter().enumerate() {
        assert_eq!(
            &app.agent.images.pixels(path).unwrap().rgba[..4],
            &colors[version]
        );
    }
    if !native {
        shoot_if_asked(&mut app, "agent-history-sent-images");
    }
    tap(&mut app, &HistoryAction::SentImageSource(rows[0], 0));
    assert_eq!(
        app.editor.active().unwrap().path.as_deref(),
        Some(file.as_path())
    );
    app.wait_for_images();
    assert_eq!(
        &rgba(app.editor.active().unwrap().picture().unwrap())[..4],
        &colors[1]
    );
    app.show_agent_editor();
    tap(&mut app, &HistoryAction::SentImage(rows[0], 0));
    app.wait_for_images();
    let doc = app.editor.active().unwrap();
    assert!(doc.path.is_none() && doc.readonly_reason().is_some());
    assert_eq!(doc.image_snapshot(), Some(saved[0].as_path()));
    assert_eq!(&rgba(doc.picture().unwrap())[..4], &colors[0]);

    fs::remove_file(&file).unwrap();
    app.save_agent_chat();
    drop(app);
    let mut app = open();
    assert_eq!(app.agent.chat.session_id(), session);
    assert_eq!(snapshot_path(&app, rows[0]), saved[0]);
    assert_eq!(snapshot_path(&app, rows[1]), saved[1]);
    assert!(app.agent_local_command("/fork 2"));
    let branch = app.agent.chat.session_id().to_owned();
    assert_ne!(branch, session);
    assert_eq!(
        app.agent
            .chat
            .messages
            .iter()
            .filter(|m| m.is_user())
            .count(),
        1
    );
    assert_eq!(snapshot_path(&app, rows[0]), saved[0]);
    drop(app);
    let mut app = open();
    assert_eq!(app.agent.chat.session_id(), branch);
    paint(&mut app);
    paint(&mut app);
    assert_eq!(
        &app.agent.images.pixels(&saved[0]).unwrap().rgba[..4],
        &colors[0]
    );
    tap(&mut app, &HistoryAction::SentImage(rows[0], 0));
    app.wait_for_images();
    assert_eq!(
        &rgba(app.editor.active().unwrap().picture().unwrap())[..4],
        &colors[0]
    );

    // A changed saved file is never used as the sent image, even if its format is valid.
    let id = app.editor.active().unwrap().id;
    app.close_tabs(vec![id]);
    fs::write(&saved[0], &original[1]).unwrap();
    app.invalidate_agent_pane_images(false, &[saved[0].clone()]);
    paint(&mut app);
    paint(&mut app);
    assert!(app.agent.images.pixels(&saved[0]).is_none());
    tap(&mut app, &HistoryAction::SentImage(rows[0], 0));
    app.wait_for_images();
    assert!(matches!(
        app.editor.active().unwrap().picture,
        Some(winc_editor::PictureState::Failed(_))
    ));
}
