use super::*;
use crate::app::agent::{Approval, elicitation::Request};

const ROW: f32 = 20.0;
const OPTION: f32 = 26.0;
const BUTTON: f32 = 24.0;
const BUTTON_GAP: f32 = 5.0;

pub(super) fn draw(
    app: &mut App,
    frame: &mut Frame<'_>,
    p: &Palette,
    (body, composer): (Rect, Rect),
    approval: &Approval,
    request: &Request,
) {
    let width = (body.w - 2.0 * PAD).max(0.0);
    let small = app.fonts.ui_small;
    let inner = (width - 24.0).max(1.0);
    let message: Vec<_> = approval
        .detail
        .lines()
        .flat_map(|line| {
            crate::layout::wrap_text(line, inner, |s| frame.measure(Font::ui(small), s))
        })
        .take(2)
        .collect();
    let form = request.form();
    let takes_text = request.takes_text();
    let browser = request.browser();
    let options = form.map_or_else(Vec::new, |form| form.options());
    let address: Vec<_> = browser.map_or_else(Vec::new, |browser| {
        crate::layout::wrap_text(browser.address(), inner, |s| {
            frame.measure(Font::ui(small), s)
        })
    });
    let selected = form.and_then(|f| f.field());
    let form_rows = selected.map_or(1, |field| if field.description.is_empty() { 2 } else { 3 });
    let wanted = 24.0
        + ROW * (1 + message.len()) as f32
        + BUTTON
        + if takes_text {
            ROW * form_rows as f32 + OPTION * options.len() as f32 + BUTTON
        } else {
            ROW * (1 + address.len().min(4)) as f32
        };
    let room = (composer.y - body.y - 10.0).max(0.0);
    let height = wanted.min(room);
    if width < 100.0 || height < 80.0 {
        return;
    }
    let card = Rect::new(body.x + PAD, composer.y - 10.0 - height, width, height);
    super::super::draw_card(frame, p, card, RADIUS_POPUP, p.popup_bg);
    let row = card.inset(12.0, 8.0);
    let bottom = row.bottom() - BUTTON;
    let secondary = if takes_text {
        bottom - BUTTON - 3.0
    } else {
        bottom
    };
    let content = Rect::new(row.x, row.y, row.w, (secondary - row.y - 3.0).max(0.0));
    let mut y = content.y;
    let label = if takes_text {
        t!("agent-form-label")
    } else {
        t!("agent-form-browser-label")
    };
    let title = format!("{label} · {}", approval.title);
    line(app, frame, content, &mut y, &title, p.text, app.fonts.ui);
    for text in message {
        line(app, frame, content, &mut y, text, p.text_muted, small);
    }

    if takes_text {
        let details_w =
            (frame.measure(Font::ui(app.fonts.ui), t!("agent-form-fields")) + 20.0).min(row.w);
        if let (Some(form), Some(field)) = (form, selected) {
            let progress = format!("{} / {}", form.step + 1, form.form.fields.len());
            let field_name = if field.key == field.title {
                format!("{} · {progress}", field.title)
            } else {
                format!("{} · {} · {progress}", field.title, field.key)
            };
            line(
                app,
                frame,
                content,
                &mut y,
                &field_name,
                p.text,
                app.fonts.ui,
            );
            line(
                app,
                frame,
                content,
                &mut y,
                &field.hint(),
                p.text_muted,
                small,
            );
            if !field.description.is_empty() {
                line(
                    app,
                    frame,
                    content,
                    &mut y,
                    field.description.trim(),
                    p.text_muted,
                    small,
                );
            }
            for (index, choice) in options {
                if y + OPTION > content.bottom() {
                    break;
                }
                let rect = Rect::new(row.x, y, row.w, OPTION - 3.0);
                let checked = field.selected(&choice, app.agent.chat.input.text());
                let hovered =
                    app.pointer.hover == Hover::AgentHistory(app.hits.agent.history.len());
                let background = if checked {
                    p.accent.alpha(0.16)
                } else if hovered {
                    p.hover
                } else {
                    p.group_bg
                };
                frame.rounded(rect, 5.0, if checked { p.accent } else { p.border });
                frame.rounded(rect.inset(1.0, 1.0), 4.0, background);
                let clip = rect.inset(8.0, 1.0);
                let label = if checked {
                    format!("✓ {}", choice.title)
                } else {
                    choice.title
                };
                let label = super::super::ellipsize(frame, &label, small, clip.w);
                super::super::label(frame, app, small, (clip.x, clip), &label, p.text, clip);
                app.hits
                    .agent
                    .history
                    .push((rect, HistoryAction::Answer(approval.ticket, index)));
                y += OPTION;
            }
            let options_w = (row.w - details_w - BUTTON_GAP).clamp(0.0, 118.0);
            if form.has_option_pages() && options_w >= 22.0 {
                button(
                    app,
                    frame,
                    Rect::new(row.x, secondary, options_w, BUTTON),
                    t!("agent-form-more-options"),
                    HistoryAction::FormOptions,
                    false,
                );
            }
        } else {
            line(
                app,
                frame,
                content,
                &mut y,
                t!("agent-form-review-answer"),
                p.text,
                app.fonts.ui,
            );
        }
        button(
            app,
            frame,
            Rect::new(row.right() - details_w, secondary, details_w, BUTTON),
            t!("agent-form-fields"),
            HistoryAction::Review,
            false,
        );
        let mut actions = Vec::new();
        if form.is_some_and(|editor| editor.step > 0) {
            actions.push((t!("agent-form-back"), HistoryAction::FormBack));
        }
        actions.extend([
            (t!("common-cancel"), HistoryAction::ElicitationCancel),
            (t!("agent-deny"), HistoryAction::Approval(false)),
            (
                if selected.is_some() {
                    t!("agent-form-next")
                } else {
                    t!("agent-form-send")
                },
                HistoryAction::Approval(true),
            ),
        ]);
        buttons(app, frame, row, bottom, actions);
    } else if let Some(browser) = browser {
        line(
            app,
            frame,
            content,
            &mut y,
            &browser.origin,
            p.accent,
            app.fonts.ui,
        );
        let fits = address.len() <= 4 && y + ROW * address.len() as f32 <= content.bottom();
        for text in address.into_iter().take(4) {
            line(app, frame, content, &mut y, text, p.text_muted, small);
        }
        if fits
            && let Some(browser) = app
                .agent
                .chat
                .approval
                .as_mut()
                .and_then(|a| a.elicitation.as_mut()?.browser_mut())
        {
            browser.reviewed = true;
        }
        buttons(
            app,
            frame,
            row,
            bottom,
            vec![
                (t!("common-cancel"), HistoryAction::ElicitationCancel),
                (t!("agent-deny"), HistoryAction::Approval(false)),
                (
                    if fits || browser.reviewed {
                        t!("agent-open-link")
                    } else {
                        t!("agent-form-full-url")
                    },
                    HistoryAction::Approval(true),
                ),
            ],
        );
    }
}

fn line(
    app: &App,
    frame: &mut Frame<'_>,
    content: Rect,
    y: &mut f32,
    text: &str,
    color: Color,
    size: f32,
) {
    let rect = Rect::new(content.x, *y, content.w, ROW).intersect(content);
    if rect.h > 0.0 {
        let text = super::super::ellipsize(frame, text, size, rect.w);
        super::super::label(frame, app, size, (rect.x, rect), &text, color, rect);
    }
    *y += ROW;
}

fn button(
    app: &mut App,
    frame: &mut Frame<'_>,
    rect: Rect,
    title: &str,
    action: HistoryAction,
    primary: bool,
) {
    let role = if primary {
        ButtonRole::Primary
    } else {
        ButtonRole::Normal
    };
    let hovered = app.pointer.hover == Hover::AgentHistory(app.hits.agent.history.len());
    let title = super::super::ellipsize(frame, title, app.fonts.ui, (rect.w - 8.0).max(0.0));
    super::super::draw_action_button(app, frame, rect, &title, role, true, hovered);
    app.hits.agent.history.push((rect, action));
}

fn buttons(
    app: &mut App,
    frame: &mut Frame<'_>,
    row: Rect,
    bottom: f32,
    actions: Vec<(&str, HistoryAction)>,
) {
    let count = actions.len();
    let desired = actions
        .iter()
        .map(|(name, _)| frame.measure(Font::ui(app.fonts.ui), name) + 16.0)
        .collect::<Vec<_>>();
    let total = desired.iter().sum::<f32>();
    let room = (row.w - BUTTON_GAP * count.saturating_sub(1) as f32).max(0.0);
    let scale = (room / total).min(1.0);
    let mut x = row.right() - total * scale - BUTTON_GAP * count.saturating_sub(1) as f32;
    for (i, ((name, action), desired)) in actions.into_iter().zip(desired).enumerate() {
        let w = desired * scale;
        let rect = Rect::new(x, bottom, w, BUTTON);
        button(app, frame, rect, name, action, i + 1 == count);
        x += w + BUTTON_GAP;
    }
}
