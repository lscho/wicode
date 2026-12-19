//! Context details shared by the chat popover and accessibility tree.
use super::*;
use crate::layout::agent::window_text;
use winc_config::ContextWindowSource;

pub(super) fn rows(app: &App, usage: ContextUsage) -> [(&'static str, String); 6] {
    let provider = app.agent_provider_name().unwrap_or_else(|| {
        if app.agent_model().is_some() {
            t!("settings-ai-provider-legacy")
        } else {
            t!("settings-ai-provider-none")
        }
    });
    let origin = match usage.source {
        Some(ContextWindowSource::Manual) => t!("agent-context-manual"),
        Some(ContextWindowSource::Provider) => t!("agent-context-catalog"),
        Some(ContextWindowSource::Model) => t!("agent-context-spec"),
        None => t!("agent-context-unknown"),
    };
    let limit = if usage.source.is_some() {
        t!("agent-context-limit")
    } else {
        t!("agent-context-input-budget")
    };
    let measured = app.agent.chat.usage.is_some()
        && app.agent.chat.input.text().is_empty()
        && app.agent.chat.draft_images.is_empty();
    let used = if measured {
        t!("agent-context-reported")
    } else {
        t!("agent-context-used")
    };
    let count = match usage.tokens {
        0..1000 => usage.tokens.to_string(),
        1000..10_000 => format!("{:.1}k", usage.tokens as f64 / 1000.0),
        10_000..1_000_000 => format!("{:.0}k", usage.tokens as f64 / 1000.0),
        _ => format!("{:.2}M", usage.tokens as f64 / 1_000_000.0),
    };
    [
        (t!("agent-context-provider"), provider.to_owned()),
        (
            t!("settings-ai-model"),
            app.agent_model().unwrap_or("—").to_owned(),
        ),
        (limit, window_text(usage.limit)),
        (t!("agent-context-origin"), origin.to_owned()),
        (used, count),
        (t!("agent-context-messages"), usage.messages.to_string()),
    ]
}

pub(super) fn draw(
    app: &mut App,
    frame: &mut Frame<'_>,
    p: &Palette,
    body: Rect,
    anchor: Rect,
    composer: Rect,
) {
    let usage = app.agent_context();
    let details = rows(app, usage);
    let small = app.fonts.ui_small;
    let width = 328.0_f32.min((body.w - 8.0).max(0.0));
    let row_h = (small + 9.0).max(21.0);
    let desired = 7.0 * row_h + 29.0;
    // On short panels the popup can cover the draft, leaving its toggle accessible.
    let bottom = (composer.y - 6.0).max((body.y + desired).min(anchor.y - 4.0));
    let height = desired.min((bottom - body.y).max(0.0));
    let x = anchor.x.min(body.right() - width - 4.0).max(body.x + 4.0);
    let card = Rect::new(x, bottom - height, width, height);
    app.hits.agent.popup = Some(card);
    super::draw_card(frame, p, card, RADIUS_POPUP, p.popup_bg);
    let content = card.inset(12.0, 8.0);
    let full = height >= 150.0;
    let count = if full {
        details.len()
    } else {
        details.len() - 1
    };
    let line_h = ((content.h - 13.0) / (count + 1) as f32).clamp(1.0, row_h);
    let mut line = Rect::new(content.x, content.y, content.w, line_h);
    let percent = format!("{}%", context_percent(usage));
    let fraction = (usage.tokens as f32 / usage.limit.max(1) as f32).clamp(0.0, 1.0);
    let title_row = (t!("agent-context"), percent);
    let header = std::iter::once(&title_row);
    for (index, (name, value)) in header.chain(&details[..count]).enumerate() {
        let title = index == 0;
        let font = if title { app.fonts.ui } else { small };
        let caption = super::ellipsize(frame, name, font, line.w * 0.48);
        let label_color = if title { p.text } else { p.text_muted };
        let end = super::label(
            frame,
            app,
            font,
            (line.x, line),
            &caption,
            label_color,
            line,
        );
        let value = super::ellipsize(frame, value, font, (line.right() - end - 10.0).max(0.0));
        let x = line.right() - frame.measure(Font::ui(font), &value);
        super::label(
            frame,
            app,
            font,
            (x, line),
            &value,
            if title { p.accent } else { p.text },
            line,
        );
        line.y += line_h;
        if title {
            let bar = Rect::new(line.x, line.y + 4.0, line.w, 3.0);
            frame.rounded(bar, 1.5, p.border);
            if fraction > 0.0 {
                frame.rounded(
                    Rect::new(bar.x, bar.y, bar.w * fraction, bar.h),
                    1.5,
                    p.accent,
                );
            }
            line.y += 13.0;
        }
    }
}
