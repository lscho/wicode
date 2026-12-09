//! Tasks from every open project, with the project visible before opening an approval.
use super::*;
use crate::app::agent::AgentMenuKind;

pub(super) fn draw(app: &mut App, frame: &mut Frame<'_>, p: &Palette, body: Rect, anchor: Rect) {
    app.agent.tasks.fit(((body.h - 8.0) / 32.0) as usize);
    let tasks = app.agent.tasks.visible();
    let more = app.agent.tasks.more();
    let n = (tasks.len() + usize::from(more)).max(1);
    let row_h = ((body.h - 8.0) / n as f32).clamp(1.0, 42.0);
    let width = body.w.min(352.0);
    let height = (row_h * n as f32 + 8.0).min(body.h);
    let x = (anchor.right() - width).clamp(body.x, (body.right() - width).max(body.x));
    let card = Rect::new(
        x,
        (anchor.bottom() + 2.0)
            .min(body.bottom() - height)
            .max(body.y),
        width,
        height,
    );
    app.hits.agent.popup = Some(card);
    crate::view::draw_card(frame, p, card, RADIUS_POPUP, p.popup_bg);
    let small = app.fonts.ui_small;
    for i in 0..n {
        let row = Rect::new(
            card.x + 4.0,
            card.y + 4.0 + row_h * i as f32,
            (card.w - 8.0).max(0.0),
            row_h,
        )
        .intersect(card);
        let hovered = app.pointer.hover == Hover::AgentMenuRow(AgentMenuKind::Tasks, i);
        if hovered && !tasks.is_empty() {
            frame.rect_clipped(row, 4.0, p.hover, card);
        }
        if let Some(task) = tasks.get(i) {
            let status = if task.needs_reply {
                t!("agent-question-waiting")
            } else if task.waiting {
                t!("agent-tool-waiting")
            } else {
                t!("agent-tool-running")
            };
            let project = task
                .target
                .project
                .as_deref()
                .map(winc_editor::display_name)
                .unwrap_or_else(|| t!("agent-task-no-project").into());
            let color = if task.waiting { p.warning } else { p.accent };
            let detail = format!("{status} · {project}");
            let text_width = (row.w - 30.0).max(0.0);
            let stacked = row.h >= 32.0;
            let label_width = if stacked {
                text_width
            } else {
                text_width * 0.55
            };
            let label = crate::view::ellipsize(frame, &task.title, small, label_width);
            frame.rect_clipped(
                Rect::new(row.x + 8.0, row.y + (row.h - 6.0) * 0.5, 6.0, 6.0),
                3.0,
                color,
                row,
            );
            let selected = app.agent.chat.owns_turn(task.target.turn);
            let baseline = if stacked {
                row.y + row.h * 0.40
            } else {
                row.y + row.h * 0.5 + 4.0
            };
            frame.text(
                Font::ui(small).bold(),
                (row.x + 21.0, baseline),
                &label,
                if selected { p.accent } else { p.text },
                row,
            );
            let (dx, dy, width) = if stacked {
                (0.0, row.y + row.h * 0.81, text_width)
            } else {
                (
                    label_width + 4.0,
                    baseline,
                    (text_width - label_width - 4.0).max(0.0),
                )
            };
            let detail = crate::view::ellipsize(frame, &detail, small, width);
            frame.text(
                Font::ui(small),
                (row.x + 21.0 + dx, dy),
                &detail,
                p.text_muted,
                row,
            );
            app.hits.agent.task_targets.push(task.target.clone());
        } else {
            let label = if more {
                t!("agent-more-chats")
            } else {
                t!("agent-no-tasks")
            };
            crate::view::label(
                frame,
                app,
                small,
                (row.x + 10.0, row),
                label,
                p.text_muted,
                row,
            );
        }
        if !tasks.is_empty() {
            app.hits.agent.menu.push((row, (AgentMenuKind::Tasks, i)));
        }
    }
}
