use super::*;
use crate::app::agent::StepKind;
use crate::view::ellipsize;

pub(super) fn label(kind: StepKind, count: usize) -> String {
    match kind {
        StepKind::Read => t!("agent-history-reads", count = count),
        StepKind::List => t!("agent-history-listings", count = count),
        StepKind::Search => t!("agent-history-searches", count = count),
        StepKind::Edit => t!("agent-history-edits", count = count),
        StepKind::Command => t!("agent-history-commands", count = count),
        StepKind::Web => t!("agent-history-web-searches", count = count),
        StepKind::Mcp => t!("agent-history-mcp-calls", count = count),
        StepKind::Child => t!("agent-history-child-steps", count = count),
        StepKind::Other => t!("agent-history-tool-calls", count = count),
    }
}

pub(in crate::view::agent) fn title(group: ToolGroup) -> String {
    if let Some((done, count)) = group.child_progress {
        return t!("agent-child-progress", done = done, count = count);
    }
    group
        .steps()
        .map(|(kind, n)| label(kind, n))
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn checklist_summary(text: &str) -> String {
    let mut done = 0;
    let mut total = 0;
    for line in text.lines() {
        let line = line
            .trim_start()
            .trim_start_matches(['-', '*', '+'])
            .trim_start();
        if line.starts_with("[x]") || line.starts_with("[X]") {
            done += 1;
            total += 1;
        } else if line.starts_with("[ ]") {
            total += 1;
        }
    }
    if total == 0 {
        String::new()
    } else {
        format!("{done}/{total}")
    }
}

pub(super) fn compact_title(group: ToolGroup) -> String {
    // The zero variant is the short category name used in a mixed summary.
    group
        .steps()
        .map(|(kind, _)| label(kind, 0))
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn header(
    frame: &mut Frame<'_>,
    p: &Palette,
    (bar, clip): (Rect, Rect),
    small: f32,
    (title, open, total): (&str, bool, Option<usize>),
    mouse: (f32, f32),
) {
    let hovered = clip.contains(mouse.0, mouse.1);
    if hovered || open {
        frame.rect_clipped(bar, 6.0, if hovered { p.hover } else { p.group_bg }, clip);
    }
    let ink = if hovered || open {
        p.text
    } else {
        p.text_muted
    };
    let center = bar.y + bar.h * 0.5;
    icons::chevron(
        frame,
        (bar.x + 12.0, center),
        7.0,
        if open {
            Direction::Down
        } else {
            Direction::Right
        },
        ink,
        clip,
    );
    let left = bar.x + 24.0;
    let baseline = center + 4.0;
    let font = Font::ui(small);
    let mut room = (bar.right() - left - 10.0).max(0.0);
    if let Some(count) = total {
        let label = t!("agent-history-step-count", count = count);
        let width = frame.measure(font, &label);
        if room >= width + 12.0 + frame.measure(font, title) {
            frame.text(
                font,
                (bar.right() - width - 10.0, baseline),
                &label,
                p.text_muted,
                clip,
            );
            room -= width + 12.0;
        }
    }
    let title = ellipsize(frame, title, small, room);
    frame.text(font, (left, baseline), &title, ink, clip);
}
