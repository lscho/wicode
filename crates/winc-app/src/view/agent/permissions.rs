use super::*;

pub(super) fn chip(
    app: &mut App,
    frame: &mut Frame<'_>,
    p: &Palette,
    rect: Rect,
    profile: AgentPermission,
) {
    let kind = AgentMenuKind::ApprovalModes;
    let open = app.agent.menu.is_some_and(|menu| menu.kind == kind);
    let hovered = app.pointer.hover == Hover::AgentPicker(kind);
    draw_button(frame, p, rect, rect, hovered, open);
    let full = profile == AgentPermission::FullAccess;
    let color = if full { p.warning } else { p.text_muted };
    let center = (rect.x + 12.0, rect.y + rect.h / 2.0);
    if full {
        icons::warning(frame, center, color, rect);
    } else if profile == AgentPermission::AutoReview {
        icons::done(frame, center, color, rect);
    } else {
        icons::info(frame, center, color, rect);
    }
    if rect.w > 30.0 {
        let text = ellipsize(frame, profile.label(), app.fonts.ui_small, rect.w - 34.0);
        label(
            frame,
            app,
            app.fonts.ui_small,
            (rect.x + 23.0, rect),
            &text,
            color,
            rect,
        );
        icons::chevron(
            frame,
            (rect.right() - 9.0, center.1),
            6.0,
            icons::Direction::Down,
            color,
            rect,
        );
    }
    app.hits.agent.pickers.push((rect, kind));
}

pub(super) fn menu(
    app: &mut App,
    frame: &mut Frame<'_>,
    p: &Palette,
    body: Rect,
    button: Rect,
    kind: AgentMenuKind,
) {
    let below = kind == AgentMenuKind::Permissions;
    let profiles = if below {
        &AgentPermission::ALL[..]
    } else {
        &AgentPermission::MODES[..]
    };
    let width = body.w.min(400.0);
    let row_h = 52.0_f32.min(((body.h - 8.0) / profiles.len() as f32).max(0.0));
    if row_h < 12.0 {
        return;
    }
    let height = row_h * profiles.len() as f32 + 8.0;
    let x = button.x.clamp(body.x, body.right() - width);
    let edge = if below {
        button.bottom() + 2.0
    } else {
        button.y - height - 4.0
    };
    let y = edge.clamp(body.y, (body.bottom() - height).max(body.y));
    let card = Rect::new(x, y, width, height);
    app.hits.agent.popup = Some(card);
    draw_card(frame, p, card, RADIUS_POPUP, p.popup_bg);
    let current = app.agent_permission().ok();
    let small = app.fonts.ui_small;
    let details = row_h >= 38.0;
    let mut hits = Vec::new();
    for (index, &profile) in profiles.iter().enumerate() {
        let row = Rect::new(x + 4.0, y + 4.0 + index as f32 * row_h, width - 8.0, row_h);
        let selected = current == Some(profile);
        let hovered = app.pointer.hover == Hover::AgentMenuRow(kind, index);
        if hovered || selected {
            frame.rounded(row, 6.0, p.hover);
        }
        let color = if profile == AgentPermission::FullAccess {
            p.warning
        } else if selected {
            p.accent
        } else {
            p.text
        };
        let title_rect = Rect::new(
            row.x,
            row.y + if details { 3.0 } else { 0.0 },
            row.w,
            if details { 19.0 } else { row.h },
        );
        let title = ellipsize(frame, profile.label(), small, row.w - 32.0);
        label(
            frame,
            app,
            small,
            (row.x + 10.0, title_rect),
            &title,
            color,
            row,
        );
        if selected {
            icons::check(
                frame,
                (row.right() - 12.0, title_rect.y + title_rect.h / 2.0),
                9.0,
                color,
                row,
            );
        }
        if details {
            for (line, text) in wrap(
                profile.description(),
                (row.w - 22.0).max(1.0),
                frame,
                Font::ui(small),
            )
            .into_iter()
            .take(if row_h >= 49.0 { 2 } else { 1 })
            .enumerate()
            {
                let lane = Rect::new(row.x, row.y + 21.0 + line as f32 * 13.0, row.w, 14.0);
                label(
                    frame,
                    app,
                    small,
                    (row.x + 10.0, lane),
                    &text,
                    p.text_muted,
                    row,
                );
            }
        }
        hits.push((row, (kind, index)));
    }
    app.hits.agent.menu = hits;
}
