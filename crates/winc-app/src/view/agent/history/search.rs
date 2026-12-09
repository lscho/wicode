//! Search controls and match geometry for the chat history.
use super::*;
use crate::view::{center, draw_button, ellipsize};
use winc_search::Matcher;

pub(super) enum FocusMatch {
    Nth(usize),
    Byte(usize),
}

/// Match the block's displayed text once, so a phrase can span styled runs or
/// wrapped lines. Insert each background just before its glyphs in draw order.
pub(super) fn highlight(
    matcher: &Matcher,
    text: &str,
    out: &mut Out,
    palette: &Palette,
    focus: Option<FocusMatch>,
) -> Option<(usize, Rect)> {
    let mut ranges = Vec::new();
    let (mut byte, mut chars) = (0, 0);
    let _ = matcher.find_all(text, |start, end| {
        let from = chars + text[byte..start].chars().count();
        chars = from + text[start..end].chars().count();
        byte = end;
        let active = match focus {
            Some(FocusMatch::Nth(n)) => n == ranges.len(),
            Some(FocusMatch::Byte(b)) => b == start,
            None => false,
        };
        ranges.push((from..chars, active));
        std::ops::ControlFlow::Continue(())
    });
    if ranges.is_empty() {
        return None;
    }
    let mut first = None;
    let mut painted = Vec::with_capacity(out.items.len() + ranges.len());
    let mut boundaries = Vec::new();
    let mut foreground = Vec::new();
    for item in out.items.drain(..) {
        if !out.scrolls.is_empty() {
            boundaries.push(painted.len() as u32);
        }
        if let Item::Text {
            x,
            baseline,
            font,
            color,
            text,
            span: Some(span),
        } = &item
        {
            let end = span.start + span.advances.len();
            let at = ranges.partition_point(|(r, _)| r.end <= span.start);
            for (r, active) in ranges[at..].iter().take_while(|(r, _)| r.start < end) {
                let from = r.start.saturating_sub(span.start);
                let to = r.end.min(end) - span.start;
                let left = x + span.advances[..from].iter().sum::<f32>();
                let width = span.advances[from..to].iter().sum();
                let (top, height) =
                    crate::app::preview::markdown::laid::line_box(*baseline, font.size);
                let rect = Rect::new(left, top, width, height);
                if *active {
                    first.get_or_insert((painted.len(), rect));
                }
                let fill = if *active {
                    palette.search_current
                } else {
                    palette.search_match
                };
                painted.push(Item::Fill {
                    rect,
                    color: fill,
                    radius: 2.0,
                });
                let background = crate::theme::mix(fill, palette.group_bg, fill.a);
                if crate::theme::contrast(*color, background) < 4.5 {
                    let byte = |n| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
                    foreground.push(Item::Text {
                        x: left,
                        baseline: *baseline,
                        font: *font,
                        text: text.subslice(byte(from)..byte(to)),
                        color: crate::theme::readable(palette.text, background, 4.5),
                        span: None,
                    });
                }
            }
        }
        painted.push(item);
        painted.append(&mut foreground);
    }
    if !out.scrolls.is_empty() {
        boundaries.push(painted.len() as u32);
        for table in &mut out.scrolls {
            table.items =
                boundaries[table.items.start as usize]..boundaries[table.items.end as usize];
        }
    }
    out.items = painted;
    first
}

pub(super) fn toolbar(app: &mut App, frame: &mut Frame<'_>, p: &Palette, list: Rect) -> Rect {
    let Some(search) = &app.agent.chat.layout.search else {
        return list;
    };
    if list.w < 88.0 || list.h < 55.0 {
        return list;
    }
    let bar = Rect::new(list.x, list.y, list.w, 26.0);
    frame.rect_clipped(bar, 6.0, p.group_bg, bar);
    let small = app.fonts.ui_small;
    let cell = 24.0;
    let left = bar.right() - 3.0 * cell - 2.0;
    let counter = if search.loading() {
        format!("{}/{}…", search.position, search.total())
    } else {
        format!("{}/{}", search.position, search.total())
    };
    let font = Font::ui(small);
    let count_x = left - 6.0 - frame.measure(font, &counter);
    if count_x >= bar.x + 3.0 {
        frame.text(font, (count_x, bar.y + 17.0), &counter, p.text_muted, bar);
    }
    if count_x > bar.x + 30.0 {
        icons::search(frame, (bar.x + 12.0, bar.y + 13.0), 0.8, p.text_muted, bar);
        let label = ellipsize(
            frame,
            &search.query,
            small,
            (count_x - bar.x - 30.0).max(0.0),
        );
        frame.text(font, (bar.x + 24.0, bar.y + 17.0), &label, p.text, bar);
    }
    let mouse = app.mouse();
    for (i, (action, direction)) in [
        (HistoryAction::PreviousMatch, Some(Direction::Up)),
        (HistoryAction::NextMatch, Some(Direction::Down)),
        (HistoryAction::CloseSearch, None),
    ]
    .into_iter()
    .enumerate()
    {
        let r = Rect::new(left + i as f32 * cell, bar.y + 1.0, cell, cell);
        draw_button(frame, p, r, bar, r.contains(mouse.0, mouse.1), false);
        if let Some(d) = direction {
            icons::chevron(frame, center(r), 7.0, d, p.text_muted, bar);
        } else {
            icons::close(frame, center(r), 6.5, p.text_muted, bar);
        }
        app.hits.agent.history.push((r, action));
    }
    Rect::new(list.x, bar.bottom() + 2.0, list.w, list.h - bar.h - 2.0)
}
