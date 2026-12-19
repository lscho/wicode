//! Ordinary chat messages are distinguished by placement. Their action buttons
//! stay outside the text, with the same hit targets for pointer and keyboard.
use super::*;

const BUBBLE_Y: f32 = 7.0;
const BUTTON: f32 = 24.0;
const ACTIONS: f32 = BUTTON + 2.0;

pub(super) fn start(role: &Role, width: f32) -> (f32, f32) {
    match role {
        Role::User | Role::UserWithImages(_) => {
            // Leave about a quarter of a wide transcript free. Keep most of
            // the line available for attachments and code in a narrow sidebar.
            let margin = ((width - 200.0) * 0.3).round().max(24.0).min(width * 0.25);
            (width - margin, BUBBLE_Y)
        }
        Role::Assistant => (width, 0.0),
        _ => (width, HEADER),
    }
}

/// Keep the typesetter's wrapping. Shrink the background to the longest line
/// after shaping so that links, mixed fonts and emoji use their actual widths.
pub(super) fn inset(width: f32, limit: f32, sections: &[Section]) -> f32 {
    if limit == width {
        return 0.0;
    }
    let mut right = 16.0_f32;
    for section in sections {
        if !section.codes.is_empty() || !section.tables.is_empty() {
            return width - limit;
        }
        for item in &section.items {
            right = right.max(item.span_x().1);
        }
    }
    width - (right.ceil() + PAD * 2.0).min(limit)
}

pub(super) fn height(role: &Role, end: f32, empty: bool) -> f32 {
    match role {
        Role::Assistant | Role::Partial if empty => 0.0,
        // The last block already includes six pixels of paragraph spacing.
        Role::User | Role::UserWithImages(_) => end - 6.0 + BUBBLE_Y + ACTIONS,
        Role::Assistant => end + ACTIONS,
        _ => end + 4.0,
    }
}

pub(in crate::view::agent) fn icon(
    frame: &mut Frame<'_>,
    action: &HistoryAction,
    rect: Rect,
    color: cpui_render::Color,
    clip: Rect,
) {
    let center = (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
    match action {
        HistoryAction::EditPrompt(_) => icons::branch_small(frame, center, color, clip),
        HistoryAction::CopyMessage(_) => icons::copy(frame, center, color, clip),
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    frame: &mut Frame<'_>,
    p: &Palette,
    (area, clip): (Rect, Rect),
    mouse: (f32, f32),
    small: f32,
    index: usize,
    inset: f32,
    changed: Option<usize>,
    hits: &mut Vec<(Rect, HistoryAction)>,
) -> Rect {
    let body = Rect::new(area.x + inset, area.y, area.w - inset, area.h - ACTIONS);
    if changed.is_some() {
        frame.rect_clipped(
            body,
            14.0,
            p.accent.alpha(if p.dark { 0.13 } else { 0.08 }),
            clip,
        );
    }

    let y = area.bottom() - BUTTON;
    if y >= clip.bottom() {
        return body;
    }
    let hovered = clip.contains(mouse.0, mouse.1);
    let mut button = |x, action| {
        let rect = Rect::new(x, y, BUTTON, BUTTON);
        let visible = rect.intersect(clip);
        if visible.w <= 0.0 || visible.h <= 0.0 {
            return;
        }
        if hovered {
            let active = visible.contains(mouse.0, mouse.1);
            if active {
                frame.rect_clipped(rect, 6.0, p.hover, clip);
            }
            icon(
                frame,
                &action,
                rect,
                if active { p.text } else { p.text_muted },
                visible,
            );
        }
        hits.push((visible, action));
    };
    let Some(files) = changed else {
        button(area.x + PAD - 5.0, HistoryAction::CopyMessage(index));
        return body;
    };
    let edit_x = area.right() - 2.0 * BUTTON;
    button(edit_x, HistoryAction::EditPrompt(index));
    button(edit_x + BUTTON, HistoryAction::CopyMessage(index));
    if files != 0 {
        let label = t!("agent-checkpoint-files", count = files);
        let font = Font::ui(small);
        let w = frame.measure(font, &label) + 19.0;
        if edit_x - w >= area.x {
            let action = Rect::new(edit_x - w, y, w, BUTTON).intersect(clip);
            frame.text(font, (edit_x - w + 3.0, y + 16.0), &label, p.accent, action);
            icons::chevron(
                frame,
                (edit_x - 8.0, y + 12.0),
                6.0,
                Direction::Right,
                p.accent,
                action,
            );
            hits.push((action, HistoryAction::TurnChanges(index + 1)));
        }
    }
    body
}
