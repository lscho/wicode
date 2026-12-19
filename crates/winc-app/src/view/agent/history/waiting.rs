use cpui_render::{Font, Frame, Rect};
use winc_i18n::t;

use crate::app::{App, agent::WaitingStatus};
use crate::icons;
use crate::layout::agent::{GAP, column};
use crate::theme::Palette;
use crate::view::ellipsize;

pub(super) const HEIGHT: f32 = 24.0;

fn schedule(app: &mut App, status: WaitingStatus) {
    let wake = &mut app.frame.agent_progress_wake;
    *wake = Some(wake.map_or(status.next, |t| t.min(status.next)));
}

pub(super) fn prepare(app: &mut App) -> Option<WaitingStatus> {
    let status = app.agent.chat.waiting_status()?;
    if app.loading_agent_context() {
        return None;
    }
    if !status.visible {
        if app.agent.chat.scroll < HEIGHT {
            schedule(app, status);
        }
        return None;
    }
    Some(status)
}

pub(super) fn draw(
    app: &mut App,
    frame: &mut Frame<'_>,
    p: &Palette,
    list: Rect,
    status: WaitingStatus,
) {
    let chat = &app.agent.chat;
    let (x, width) = column(list);
    let top = chat.scroll_max - chat.scroll;
    let y = list.y + GAP + (chat.layout.offsets[chat.messages.len()] - top);
    let bar = Rect::new(x, y, width, HEIGHT);
    let clip = bar.intersect(list);
    if clip.h <= 1.0 || clip.w <= 1.0 {
        return;
    }
    schedule(app, status);
    let phase = app.animations_on().then(icons::spin_turn);
    let y = bar.y + bar.h * 0.5;
    for i in 0..3 {
        let i = i as f32;
        let alpha = phase.map_or(0.8, |phase| {
            let wave = (std::f32::consts::TAU * (phase - i * 0.16)).cos() * 0.5 + 0.5;
            0.34 + 0.66 * wave * wave
        });
        frame.rect_clipped(
            Rect::new(bar.x + 5.0 + 5.5 * i, y - 1.75, 3.5, 3.5),
            1.75,
            p.text_muted.alpha(alpha),
            clip,
        );
    }
    let small = app.fonts.ui_small;
    let timed;
    let message = if status.elapsed > 0 {
        timed = t!(
            "agent-progress-elapsed",
            seconds = status.elapsed,
            message = status.message
        );
        timed.as_str()
    } else {
        status.message
    };
    let label = ellipsize(frame, message, small, (bar.w - 34.0).max(0.0));
    frame.text(
        Font::ui(small),
        (bar.x + 24.0, y + 4.0),
        &label,
        p.text_muted,
        clip,
    );
    app.hits.agent.waiting = Some(clip);
    app.frame.agent_waiting_pulse |= phase.is_some();
}
