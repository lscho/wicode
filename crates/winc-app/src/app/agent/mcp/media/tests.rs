use super::*;

#[cfg(unix)]
fn chart() -> Vec<u8> {
    let (w, h) = (480, 264);
    let mut pixels = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let bar = [
                (82, 111, 108),
                (163, 192, 72),
                (244, 273, 128),
                (325, 354, 55),
                (406, 435, 86),
            ]
            .iter()
            .enumerate()
            .find(|(_, (left, right, height))| {
                (*left..*right).contains(&x) && (218 - height..218).contains(&y)
            });
            let pixel = match bar {
                Some((1 | 3, _)) => [8, 133, 115, 255],
                Some(_) => [66, 89, 193, 255],
                None if (43..449).contains(&x)
                    && (y == 218 || ((41..218).contains(&y) && (x == 43 || y % 44 == 0))) =>
                {
                    [210, 217, 235, 255]
                }
                None => [243, 247, 255, 255],
            };
            pixels.extend_from_slice(&pixel);
        }
    }
    winc_editor::paste::encode_png(w, h, &pixels).unwrap()
}

fn wav() -> Vec<u8> {
    let samples = 8000u32;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples * 2).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&samples.to_le_bytes());
    wav.extend_from_slice(&(samples * 2).to_le_bytes());
    wav.extend_from_slice(b"\x02\0\x10\0data");
    wav.extend_from_slice(&(samples * 2).to_le_bytes());
    for sample in 0..samples {
        let phase = f32::from((sample % 40) as u16) * std::f32::consts::TAU / 40.0;
        wav.extend_from_slice(&((phase.sin() * 2500.0) as i16).to_le_bytes());
    }
    wav
}

fn inline(kind: &str, mime: &str, bytes: &[u8]) -> Json {
    Json::object([
        ("type", text(kind)),
        ("mimeType", text(mime)),
        ("data", text(&Base64::encode_string(bytes))),
    ])
}

#[test]
fn binary_results_are_bounded_validated_and_saved_by_content() {
    let dir = tempfile::tempdir().unwrap();
    let store = checkpoint::Store(dir.path().join("objects"));
    let audio = wav();
    let voice = inline("audio", "audio/wave", &audio);
    let fake = inline("image", "image/png", b"not a raster image");
    let unsupported = inline("image", "image/svg+xml", b"<svg/>");
    let wrong_kind = inline("image", "audio/wav", &audio);
    let mut secret = audio.clone();
    secret.extend_from_slice(b"redaction-fixture");
    let hidden = inline("audio", "audio/wav", &secret);
    let result = Json::object([(
        "content",
        Json::Array(vec![
            voice.clone(),
            voice,
            fake,
            unsupported,
            wrong_kind,
            hidden,
        ]),
    )]);
    let media = Media::capture(Some(&store), Payload::from_result(&result), |b| {
        b.windows(b"redaction-fixture".len())
            .any(|part| part == b"redaction-fixture")
    });
    assert!(media.omitted);
    assert_eq!(media.attachments.len(), 2);
    let entry = &media.attachments[0];
    assert_eq!(entry, &media.attachments[1]);
    assert_eq!(entry.read(&store.media_directory()).unwrap(), audio);
    assert_eq!(store.media_directory().read_dir().unwrap().count(), 1);
    assert_eq!(Media::decode(&media.encode()), media);
    assert!(
        !media
            .encode()
            .compact()
            .contains(&Base64::encode_string(&audio))
    );
    let mut forged = entry.encode();
    if let Json::Object(fields) = &mut forged {
        fields.insert("id".into(), text("../other.wav"));
    }
    assert!(Attachment::decode(&forged).is_none());
    assert!(
        Payload {
            mime: "audio/wav",
            image: false,
            encoded: Some(&Base64::encode_string(&audio)),
            resource: None,
        }
        .checked(audio.len() - 1, &|_| false)
        .is_none()
    );
    std::fs::write(
        entry.path(&store.media_directory()),
        &secret[..audio.len() - 1],
    )
    .unwrap();
    assert!(entry.read(&store.media_directory()).is_err());
}

#[cfg(unix)]
#[test]
fn mcp_resource_media_can_be_opened_from_a_narrow_sidebar_after_a_fork() {
    use crate::app::snapshot::{blank_app, click, paint, shoot_if_asked};
    use crate::layout::agent::HistoryAction;
    use winc_config::McpTransport;

    let project = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let png = chart();
    let audio = wav();
    let png_data = Base64::encode_string(&png);
    let contents = Json::Array(vec![
        Json::object([
            ("uri", text("demo://report/timing.png")),
            ("mimeType", text("image/png")),
            ("blob", text(&png_data)),
        ]),
        Json::object([
            ("uri", text("demo://report/status.wav")),
            ("mimeType", text("audio/wav")),
            ("blob", text(&Base64::encode_string(&audio))),
        ]),
    ]);
    let reply = rpc([
        ("id", Json::Number(2.0)),
        ("result", Json::object([("contents", contents)])),
    ])
    .compact();
    std::fs::write(project.path().join("reply.json"), format!("{reply}\n")).unwrap();
    let service = r#"
        while IFS= read -r request; do
            case "$request" in
                *'"method":"initialize"'*)
                    printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"resources":{}}}}' ;;
                *'"method":"resources/read"'*) cat reply.json ;;
            esac
        done
    "#;
    let open = || {
        let mut app = blank_app(true);
        app.store.state_path = Some(state.path().join("state.json"));
        app.config.ai_mcp_servers = BTreeMap::from([(
            "report".into(),
            McpServer {
                enabled: true,
                projects: None,
                timeout: 5,
                transport: McpTransport::Stdio {
                    command: "/bin/sh".into(),
                    args: vec!["-c".into(), service.into()],
                    env_vars: Vec::new(),
                },
            },
        )]);
        app.open_folder_now(&root);
        app.show_agent_tab();
        app.terminal.width = 330.0;
        app.relayout();
        app
    };
    let mut app = open();
    app.start_agent_action("/mcp read report demo://report/timing.png");
    let row = app
        .agent
        .chat
        .messages
        .iter()
        .position(|row| !row.media_attachments().is_empty())
        .expect("resource returned attachments");
    let message = &app.agent.chat.messages[row];
    assert!(!message.text.contains(&png_data));
    assert!(
        matches!(&message.role, Role::Tool(tool) if tool.status == ToolStatus::Done && !tool.expanded)
    );
    let directory = app.agent.chat.media_directory().unwrap();
    assert!(!directory.starts_with(&root));
    let image = message.media_attachments()[0].path(&directory);
    assert_eq!(std::fs::read(&image).unwrap(), png);
    assert_eq!(
        message.media_attachments()[1].read(&directory).unwrap(),
        audio
    );
    paint(&mut app);
    assert!(
        app.hits
            .agent
            .history
            .iter()
            .all(|(_, action)| !matches!(action, HistoryAction::Media(..)))
    );
    let toggle = app
        .hits
        .agent
        .history
        .iter()
        .find(|(_, action)| *action == HistoryAction::Toggle(row))
        .unwrap()
        .0;
    click(&mut app, (toggle.x + 8.0, toggle.y + 8.0));
    paint(&mut app);
    paint(&mut app);
    assert!(app.agent.images.pixels(&image).is_some());
    assert!(
        app.hits
            .agent
            .history
            .iter()
            .any(|(r, action)| *action == HistoryAction::Media(row, 1) && r.w > 10.0)
    );
    shoot_if_asked(&mut app, "agent-mcp-media");

    let mut fork = app.agent.chat.fork();
    let id = fork.session_id().to_owned();
    fork.save(false).unwrap();
    drop(app);
    std::fs::remove_file(project.path().join("reply.json")).unwrap();
    let mut reopened = open();
    reopened.open_agent_chat(&id).unwrap();
    paint(&mut reopened);
    paint(&mut reopened);
    let preview = reopened
        .hits
        .agent
        .history
        .iter()
        .find(|(r, action)| *action == HistoryAction::Media(row, 0) && r.h > 40.0)
        .unwrap()
        .0;
    let image = image.canonicalize().unwrap();
    click(&mut reopened, (preview.x + 8.0, preview.y + 8.0));
    assert_eq!(
        reopened.editor.active().unwrap().path.as_deref(),
        Some(image.as_path())
    );
}
