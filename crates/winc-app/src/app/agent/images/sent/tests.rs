use super::*;
use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
use crate::layout::agent::HistoryAction;
use std::fs;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use winc_preview::image::Source;

#[test]
fn chat_completions_submission_keeps_two_versions_of_an_attachment() {
    check_submission(winc_config::AiProtocol::ChatCompletions);
}

#[test]
fn responses_submission_keeps_two_versions_of_an_attachment() {
    check_submission(winc_config::AiProtocol::Responses);
}

fn model_reply(conn: &mut TcpStream, responses: bool) {
    let item = r#"{"type":"message","id":"response_message","role":"assistant","content":[{"type":"output_text","text":"已核对截图。","annotations":[]}],"status":"completed"}"#;
    let payload = if responses {
        format!(
            "event: response.output_text.delta\ndata: {{\"type\":\"response.output_text.delta\",\"delta\":\"已核对截图。\"}}\n\nevent: response.output_item.done\ndata: {{\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{item}}}\n\nevent: response.completed\ndata: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"fixture\",\"status\":\"completed\",\"output\":[{item}],\"usage\":{{\"input_tokens\":12,\"output_tokens\":5,\"total_tokens\":17}}}}}}\n\n"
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

fn check_submission(protocol: winc_config::AiProtocol) {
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
            model_reply(conn, protocol == winc_config::AiProtocol::Responses);
        });
        requests
    });
    let open = || {
        let mut app = blank_app(true);
        app.store.state_path = Some(state.path().join("state.json"));
        app.open_folder_now(&root);
        app.config.ai_model = Some("fixture".into());
        app.config.ai_protocol = Some(protocol);
        app.config.ai_base_url = Some(format!("http://{address}/v1"));
        app.config.ai_timeout = Some(10);
        app.format.formatter = winc_editor::format::Formatter::with_vars(vec![
            ("PATH".into(), std::env::var_os("PATH").unwrap()),
            ("HOME".into(), state.path().as_os_str().to_owned()),
            ("HTTP_PROXY".into(), "http://127.0.0.1:1".into()),
            ("HTTPS_PROXY".into(), "http://127.0.0.1:1".into()),
            ("NO_PROXY".into(), "localhost,127.0.0.1".into()),
        ]);
        app.show_agent_editor();
        app
    };
    let mut app = open();
    let session = app.agent.chat.session_id().to_owned();
    let mut rows = Vec::new();
    for (version, bytes) in original.iter().enumerate() {
        fs::write(&file, bytes).unwrap();
        let row = app.agent.chat.messages.len();
        let prompt = format!("核对第 {} 次构建的截图 @\"构建 100%.png\"", version + 1);
        app.agent.chat.input.set_text(&prompt);
        app.submit_agent();
        assert_eq!(app.agent.chat.messages[row].text.preview(), prompt);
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
        assert_eq!(bytes, original[version]);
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
    if protocol == winc_config::AiProtocol::ChatCompletions {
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

#[test]
fn dropped_and_pasted_images_survive_drafts_and_continue_on_the_wire() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let file = state.path().join("outside.png");
    let image =
        |color: [u8; 4]| winc_editor::paste::encode_png(98, 62, &color.repeat(98 * 62)).unwrap();
    let bytes = image([25, 140, 174, 255]);
    fs::write(&file, &bytes).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, wait) = mpsc::channel();
    let backend = std::thread::spawn(move || {
        let mut requests = Vec::new();
        test_server::serve_requests(listener, wait, |conn, body| {
            requests.push(body);
            model_reply(conn, false);
        });
        requests
    });
    let open = || {
        let mut app = blank_app(true);
        app.store.state_path = Some(state.path().join("state.json"));
        app.open_folder_now(&root);
        let mut provider = winc_config::AiProvider::new(
            "local".into(),
            winc_config::AiProtocol::ChatCompletions,
            format!("http://{address}/v1"),
        );
        provider.model = Some("fixture".into());
        app.config.ai_provider = Some("local".into());
        app.config.ai_providers = vec![provider];
        app.config.ai_timeout = Some(10);
        app.show_agent_editor();
        app
    };
    let mut app = open();
    paint(&mut app);
    let field = app.hits.agent.field;
    app.drop_file_at(&file, field.x + 1., field.y + 2.);
    assert_eq!(app.agent.chat.draft_images.len(), 1);
    assert!(app.agent.chat.draft_images[0].detached);
    fs::remove_file(&file).unwrap();
    app.clipboard.copied_image = Some(image([250, 139, 85, 255]));
    app.paste();
    app.paste();
    assert_eq!(app.agent.chat.draft_images.len(), 3);
    tap(&mut app, &HistoryAction::RemoveDraftImage(2));
    assert_eq!(app.agent.chat.draft_images.len(), 2);
    paint(&mut app);
    paint(&mut app);
    shoot_if_asked(&mut app, "agent-draft-images");
    drop(app);
    let mut app = open();
    assert_eq!(app.agent.chat.draft_images.len(), 2);
    app.config.ai_providers[0]
        .reported_vision
        .insert("fixture".into(), false);
    app.submit_agent();
    assert!(app.agent.chat.messages.is_empty());
    assert_eq!(app.agent.chat.draft_images.len(), 2);
    app.config.ai_providers[0].reported_vision.clear();
    app.submit_agent();
    assert!(app.agent.chat.draft_images.is_empty());
    assert_eq!(app.agent.chat.messages[0].sent_images().len(), 2);
    assert_eq!(fs::read(snapshot_path(&app, 0)).unwrap(), bytes);
    assert!(
        app.agent
            .chat
            .messages
            .iter()
            .any(|m| m.text == "已核对截图。")
    );
    app.save_agent_chat();
    drop(app);
    let mut app = open();
    app.agent.chat.input.set_text("继续");
    app.config.ai_providers[0]
        .reported_vision
        .insert("fixture".into(), false);
    app.submit_agent();
    assert_eq!(app.agent.chat.input.text(), "继续");
    assert_eq!(app.agent.chat.messages.len(), 2);
    app.config.ai_providers[0]
        .reported_vision
        .insert("fixture".into(), true);
    app.submit_agent();
    paint(&mut app);
    paint(&mut app);
    assert!(
        !app.hits
            .agent
            .history
            .iter()
            .any(|(_, a)| matches!(a, HistoryAction::SentImageSource(..)))
    );
    shoot_if_asked(&mut app, "agent-continued-images");
    app.edit_agent_prompt(0).unwrap();
    assert!(app.agent.chat.messages.is_empty());
    assert_eq!(app.agent.chat.draft_images.len(), 2);
    let (encoded, _) = app.agent.chat.prepare_message_images(vec![], true).unwrap();
    assert_eq!(encoded[0], ai::image_data(&bytes).unwrap());
    drop(stop);
    let requests = backend.join().unwrap();
    assert_eq!(requests.len(), 2);
    for body in requests {
        assert_eq!(body.matches("data:image/png;base64,").count(), 2);
        assert!(body.contains(&*ai::image_data(&bytes).unwrap()));
        assert!(!body.contains("outside.png"));
    }
}

#[test]
fn sidebar_image_files_obey_the_shared_limit_and_can_be_removed_before_reopening() {
    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let open = || {
        let mut app = blank_app(true);
        app.store.state_path = Some(state.path().join("state.json"));
        app.open_folder_now(&root);
        app.show_agent_tab();
        app.terminal.width = 330.;
        app
    };
    let mut app = open();
    paint(&mut app);
    let paths: Vec<_> = (0..4)
        .map(|i| {
            let file = root.join(format!("截图 {i}.png"));
            let bytes =
                winc_editor::paste::encode_png(40, 50, &[30 + i * 55, 100, 137, 255].repeat(2000))
                    .unwrap();
            fs::write(&file, bytes).unwrap();
            file
        })
        .collect();
    let field = app.hits.agent.field;
    app.drop_file_at(&paths[0], field.x + 2., field.y + 2.);
    assert_eq!(app.agent.chat.draft_images.len(), 1);
    assert!(app.clipboard.set_files(&paths[1..]));
    app.paste();
    assert_eq!(app.agent.chat.draft_images.len(), 4);
    for _ in 0..4 {
        paint(&mut app);
    }
    shoot_if_asked(&mut app, "agent-sidebar-images");
    app.paste();
    assert_eq!(app.agent.chat.draft_images.len(), 4);
    let extra = fs::read(&paths[0]).unwrap();
    assert!(
        app.agent
            .chat
            .prepare_message_images(vec![("duplicate.png".into(), extra)], true)
            .is_err()
    );
    for index in (0..4).rev() {
        tap(&mut app, &HistoryAction::RemoveDraftImage(index));
        assert_eq!(app.agent.chat.draft_images.len(), index);
    }
    drop(app);
    assert!(open().agent.chat.draft_images.is_empty());
}
