use super::*;
use crate::layout::agent::HistoryAction;

#[test]
fn image_mentions_and_markdown_share_a_thumbnail_and_open_the_original() {
    let dir = sample_folder("agent-history-image");
    let mut app = app_with(&dir, true);
    app.open_path(&dir.join("src/main.rs"));
    paint(&mut app);
    // Use an actual editor screenshot as the attachment, including its tab and code.
    let screenshot = app.frame.renderer.as_ref().unwrap().snapshot().unwrap();
    let scale = screenshot.width as f32 / app.layout.window.w;
    let left = (app.layout.editor.x * scale) as usize;
    let top = (app.layout.tabs.y * scale) as usize;
    let (w, h) = (620, 200);
    let mut rgba = Vec::with_capacity(w * h * 4);
    for row in screenshot
        .pixels
        .chunks_exact(screenshot.width as usize)
        .skip(top)
        .take(h)
    {
        for &p in &row[left..left + w] {
            rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]);
        }
    }
    let path = dir.join("编辑器 100%.png");
    std::fs::write(&path, winc_editor::paste::encode_png(w, h, &rgba).unwrap()).unwrap();
    app.toggle_agent();
    app.agent.chat.messages = vec![
        Message { role: Role::User, text: "请看看这张截图。 @\"编辑器 100%.png\"".into() },
        Message { role: Role::Assistant, text: "### 入口函数\n\n`main` 会将 **hello** 写到标准输出。\n\n![入口函数](<编辑器 100%25.png>)".into() },
    ];
    paint(&mut app);
    paint(&mut app);
    let hits: Vec<_> = app
        .hits
        .agent
        .history
        .iter()
        .filter_map(|(rect, action)| {
            matches!(action, HistoryAction::Image(p) if p == &path).then_some(*rect)
        })
        .collect();
    assert_eq!(hits.len(), 2);
    assert!(
        hits.iter()
            .all(|r| r.w > 120.0 && r.w <= 320.0 && r.h <= 200.0)
    );
    assert!(app.agent.images.pixels(&path).is_some());
    assert_eq!(app.agent.images.slots.len(), 1);
    shoot_if_asked(&mut app, "agent-inline-image");
    let r = hits[0];
    click(&mut app, (r.x + r.w / 2.0, r.y + r.h / 2.0));
    assert_eq!(
        app.editor.active().unwrap().path.as_deref(),
        Some(path.as_path())
    );

    // The watcher should update both references to the new size, then show alt text after deletion.
    std::fs::write(
        &path,
        winc_editor::paste::encode_png(8, 4, &[64; 8 * 4 * 4]).unwrap(),
    )
    .unwrap();
    let changed = || winc_editor::Changes {
        paths: vec![path.clone()],
        ..Default::default()
    };
    app.apply_changes(changed());
    paint(&mut app);
    paint(&mut app);
    assert_eq!(app.agent.images.size(&path), Some((8, 4)));
    std::fs::remove_file(&path).unwrap();
    app.apply_changes(changed());
    paint(&mut app);
    paint(&mut app);
    assert!(app.agent.images.size(&path).is_none());
    assert_eq!(
        app.agent.chat.layout.rows[&1].sections.last().unwrap().text,
        "入口函数"
    );
    assert!(
        !app.hits
            .agent
            .history
            .iter()
            .any(|(_, a)| matches!(a, HistoryAction::Image(_)))
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn history_images_stay_inside_the_current_project_and_release_offscreen_pixels() {
    let dir = sample_folder("agent-history-image-scope");
    let path = dir.join("picture.png");
    let png = winc_editor::paste::encode_png(16, 16, &[85; 16 * 16 * 4]).unwrap();
    std::fs::write(&path, &png).unwrap();
    #[cfg(unix)]
    let _external = {
        let external = tempfile::tempdir().unwrap();
        let file = external.path().join("external.png");
        std::fs::write(&file, &png).unwrap();
        std::os::unix::fs::symlink(file, dir.join("alias.png")).unwrap();
        external
    };
    let mut app = app_with(&dir, false);
    app.toggle_agent();
    app.agent.chat.messages.push(Message { role: Role::Assistant,
        text: "![project](picture.png) ![parent](../outside.png) ![web](https://example.invalid/photo.png) ![alias](alias.png)".into() });
    paint(&mut app);
    paint(&mut app);
    let row = &app.agent.chat.layout.rows[&0];
    assert!(row.sections[0].text.contains("parent"));
    assert!(row.sections[0].text.contains("web"));
    assert!(row.sections[0].text.contains("alias"));
    assert_eq!(app.agent.images.slots.len(), 2);
    assert!(app.agent.images.pixels(&path).is_some());
    assert!(app.agent.images.pixels(&dir.join("alias.png")).is_none());
    for _ in 0..160 {
        app.agent.chat.messages.push(Message {
            role: Role::Assistant,
            text: "later".into(),
        });
    }
    paint(&mut app);
    assert!(app.agent.images.pixels(&path).is_none());
    app.find_agent_message("project");
    paint(&mut app);
    paint(&mut app);
    assert!(app.agent.images.pixels(&path).is_some());
    let _ = std::fs::remove_dir_all(dir);
}
