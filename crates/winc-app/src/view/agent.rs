//! 智能助手标签的内容：上面的消息列表，以及底部一块输入框。
//!
//! 会话在编辑区标签中显示，辅助栏与编辑区共用消息列表和输入框的绘制。
//!
//! 输入框照对话类助手的样式做成一块卡片：文字在上面，模型、思考级别和上下文占用在下面一行，
//! 右端是发送按钮。滚动位置为 0 时显示最新消息。工具调用可展开查看参数和结果。

use cpui_render::{Font, Frame, Rect};

use super::fields::{AREA_LINE, AreaWrap, draw_area_field, wrap_area_field};
use super::*;
use crate::app::agent::{AgentMenuKind, AgentPermission, AgentThinking, ContextUsage, DiffKind};
mod accessibility;
mod elicitation;
mod history;
mod permissions;
mod tasks;
use crate::app::Focus;
use crate::layout::agent::HistoryAction;
use history::draw_messages;
use winc_i18n::t;

/// 消息之间的间隔。
const GAP: f32 = 10.0;
/// 内容区左右留白。
const PAD: f32 = 12.0;
/// 输入框的内边距。
const INSET: f32 = 12.0;
/// 输入框底部的内边距：比上面小一点，文字与下面一行控件靠得近。
const INSET_BOTTOM: f32 = 9.0;
/// 输入框里文字与下面一行控件之间的间隔。
const TOOLS_GAP: f32 = 2.0;
/// 输入框最多长到几行，再多的文字在框内滚动。
const MAX_LINES: usize = 8;
/// 输入框的圆角。
const RADIUS: f32 = 12.0;
/// 下面一行控件的高度。
const TOOLS_H: f32 = 28.0;
/// 下面一行里每个按钮的高度。
const CHIP_H: f32 = 22.0;
/// 按钮之间的间隔。
const CHIP_GAP: f32 = 4.0;
/// 发送按钮的直径。
const SEND: f32 = 26.0;

/// 绘制智能助手标签的内容，记录输入框、按钮和菜单各项的命中区域。
pub(super) fn draw(app: &mut App, frame: &mut Frame<'_>) {
    // 标签栏下面的内容区。
    let card = app.terminal_content_card();
    let top = card.y + crate::app::terminal::header_height(card);
    let body = Rect::new(card.x, top, card.w, (card.bottom() - top).max(0.0));
    draw_chat(app, frame, body, false);
}

pub(super) fn draw_editor(app: &mut App, frame: &mut Frame<'_>) {
    let area = app.layout.editor;
    let width = area.w.min(880.0);
    let body = Rect::new(
        area.x + (area.w - width) / 2.0,
        area.y + 8.0,
        width,
        (area.h - 16.0).max(0.0),
    );
    frame.within(area, |frame| draw_chat(app, frame, body, true));
}

pub(super) fn draw_unavailable(app: &App, frame: &mut Frame<'_>) {
    let area = app.layout.editor;
    let font = Font::ui(app.fonts.ui);
    let text = ellipsize(
        frame,
        t!("agent-chat-unavailable"),
        app.fonts.ui,
        (area.w - 24.0).max(0.0),
    );
    frame.text(
        font,
        (area.x + 12.0, area.y + 30.0),
        &text,
        app.palette.text_muted,
        area,
    );
}

fn draw_chat(app: &mut App, frame: &mut Frame<'_>, body: Rect, top_tab: bool) {
    let palette = std::sync::Arc::clone(&app.palette);
    let p = &*palette;
    if body.w <= 0.0 || body.h <= 0.0 {
        return;
    }
    app.hits.agent.session = Some(app.agent.chat.session_id().to_owned());
    app.hits.agent.approval_ticket = app
        .agent
        .chat
        .approval
        .as_ref()
        .map(|approval| approval.ticket);
    let width = (body.w - 2.0 * PAD).max(0.0);
    let focused = app.focus == Focus::AgentInput;
    let form = app
        .agent
        .chat
        .approval
        .as_ref()
        .and_then(|a| a.elicitation.as_ref())
        .is_some_and(crate::app::agent::elicitation::Request::takes_text);
    let footer = if form { 0.0 } else { TOOLS_GAP + TOOLS_H };

    // 先按输入框的宽度折一次行：框的高度照行数定，文字再多也最多长到 MAX_LINES 行。
    let text_w = (width - 2.0 * INSET).max(0.0);
    let mut input = std::mem::take(&mut app.agent.chat.input);
    let wrap: AreaWrap = wrap_area_field(app, frame, text_w, &mut input, focused);
    let text_h = wrap.lines().clamp(1, MAX_LINES) as f32 * AREA_LINE;

    // 输入框贴着内容区底边；面板很矮时整体压缩，文字区先让位。
    let composer_h = (INSET + text_h + footer + INSET_BOTTOM).min((body.h - PAD / 2.0).max(0.0));
    let composer = Rect::new(
        body.x + PAD,
        body.bottom() - PAD / 2.0 - composer_h,
        width,
        composer_h,
    );
    let area_h = (composer.h - INSET - footer).max(0.0).min(text_h);
    let area = Rect::new(composer.x + INSET, composer.y + INSET, text_w, area_h);
    app.hits.agent.field = area;

    let header_h = 28.0_f32.min((composer.y - body.y).max(0.0));
    let chats = Rect::new(
        body.x + PAD,
        body.y + 2.0,
        (width - 80.0).clamp(0.0, 260.0),
        (header_h - 4.0).max(0.0),
    );
    let title = if top_tab {
        t!("agent-chat-history").to_owned()
    } else {
        app.agent_title()
    };
    draw_picker(app, frame, p, chats, &title, AgentMenuKind::Sessions);
    let actions = Rect::new(body.right() - PAD - 70.0, chats.y, 70.0, chats.h);
    draw_picker(
        app,
        frame,
        p,
        actions,
        t!("agent-actions"),
        AgentMenuKind::Actions,
    );
    let list_height = (composer.y - GAP - body.y - header_h).max(0.0);
    let loading_context = app.loading_agent_context();
    let retry_height =
        if (loading_context || app.agent.chat.retry_reason.is_some()) && list_height >= 24.0 {
            24.0
        } else {
            0.0
        };
    let comments = app.agent.chat.diff_comment_count();
    let comments_height = if comments > 0 && list_height - retry_height >= 24.0 {
        24.0
    } else {
        0.0
    };
    let goal_height = if app.agent.chat.goal_progress().is_some()
        && list_height - retry_height - comments_height >= 42.0
    {
        42.0
    } else {
        0.0
    };
    let list = Rect::new(
        body.x + PAD,
        body.y + header_h,
        width,
        list_height - retry_height - comments_height - goal_height,
    );
    app.agent.chat.layout.keyboard.start_frame();
    draw_messages(app, frame, p, list);
    let after_messages = app.hits.agent.history.len();
    if retry_height > 0.0 {
        let bar = Rect::new(list.x, list.bottom(), list.w, retry_height);
        let title = if loading_context {
            t!("agent-loading-model-history")
        } else {
            t!("agent-runtime-retrying")
        };
        let reason = app.agent.chat.retry_reason.as_deref().unwrap_or_default();
        let line = reason
            .lines()
            .next()
            .filter(|s| !s.is_empty() && !loading_context);
        let summary = line.map_or_else(|| title.to_owned(), |line| format!("{title} · {line}"));
        let small = app.fonts.ui_small;
        let label = ellipsize(frame, &summary, small, (bar.w - 25.0).max(0.0));
        icons::refresh(frame, (bar.x + 9.0, bar.y + 12.0), p.text_muted, bar);
        frame.text(
            Font::ui(small),
            (bar.x + 21.0, bar.y + 16.0),
            &label,
            p.text_muted,
            bar,
        );
        if !loading_context && !reason.is_empty() {
            app.hits
                .agent
                .history
                .push((bar, HistoryAction::RetryDetails));
        }
    }

    if let Some(goal) = app.agent.chat.goal_progress()
        && goal_height > 0.0
    {
        let bar = Rect::new(
            list.x,
            list.bottom() + retry_height,
            list.w,
            goal_height - 2.0,
        );
        let hovered = bar.contains(app.mouse().0, app.mouse().1);
        frame.rounded(bar, 6.0, if hovered { p.hover } else { p.group_bg });
        let size = app.fonts.ui_small;
        let font = Font::ui(size);
        let width = (bar.w - 20.0).max(0.0);
        let status = ellipsize(frame, goal.status_label(), size, width);
        let status_width = frame.measure(font, &status);
        let usage_space = (width - status_width - 12.0).max(0.0);
        let usage = goal.usage_label();
        let usage = ellipsize(frame, &usage, size, usage_space);
        let usage_width = frame.measure(font, &usage);
        frame.text(
            font,
            (bar.x + 10.0, bar.y + 15.0),
            &status,
            if goal.active() { p.accent } else { p.text },
            bar,
        );
        if usage_width <= usage_space {
            frame.text(
                font,
                (bar.right() - 10.0 - usage_width, bar.y + 15.0),
                &usage,
                p.text_muted,
                bar,
            );
        }
        let objective = goal.objective.lines().next().unwrap_or_default();
        let objective = ellipsize(frame, objective, size, (width - 16.0).max(0.0));
        frame.text(
            font,
            (bar.x + 10.0, bar.y + 33.0),
            &objective,
            p.text_muted,
            bar,
        );
        icons::chevron(
            frame,
            (bar.right() - 12.0, bar.y + 29.0),
            9.0,
            icons::Direction::Right,
            p.text_muted,
            bar,
        );
        app.hits
            .agent
            .history
            .push((bar, HistoryAction::GoalDetails));
    }
    if comments_height > 0.0 {
        let label = t!("agent-diff-comments", count = comments);
        let button_w = (frame.measure(Font::ui(app.fonts.ui_small), &label) + 34.0).min(list.w);
        let bar = Rect::new(
            list.x,
            list.bottom() + retry_height + goal_height,
            button_w,
            comments_height - 2.0,
        );
        draw_picker(app, frame, p, bar, &label, AgentMenuKind::DiffComments);
    }

    // 输入框：浅底、细边，有焦点时边线用强调色。
    let border = if focused { p.accent } else { p.border };
    frame.rounded(composer.inset(-1.0, -1.0), RADIUS + 1.0, border);
    frame.rounded(composer, RADIUS, p.group_bg);

    // 文字区：折一次行后交给输入框绘制，超出时在框内滚动。
    let placeholder = if input.text().is_empty() && form {
        t!("agent-form-placeholder")
    } else if input.text().is_empty() && app.agent.chat.awaiting_reply() {
        t!("agent-reply-placeholder")
    } else if input.text().is_empty() {
        t!("agent-placeholder")
    } else {
        ""
    };
    let caret = frame.within(area, |frame| {
        draw_area_field(app, frame, area, &mut input, wrap, placeholder, focused)
    });
    if focused {
        app.ime.cursor = caret;
    }
    app.agent.chat.input = input;

    // The footer shows approval, context usage, model options and send.
    if !form {
        let tools = Rect::new(
            composer.x + INSET,
            composer.bottom() - INSET_BOTTOM - TOOLS_H,
            text_w,
            TOOLS_H,
        );
        draw_tools(app, frame, p, tools);
    }

    // 打开着的下拉菜单和上下文说明画在内容之上；它们都落在输入框上方，不挡住正在输入的文字。
    draw_menu(app, frame, p, body, composer);
    // 等待批准的调用画在最上层：它挡着输入框也要先看到。
    let before_approval = app.hits.agent.history.len();
    draw_approval(app, frame, p, body, composer);
    let keys = &mut app.agent.chat.layout.keyboard;
    if app.agent.chat.approval.is_some() {
        keys.start_frame();
        keys.add(None, before_approval, &app.hits.agent.history);
    } else if app.agent.menu.is_some() {
        keys.start_frame();
    } else {
        keys.add(None, after_messages, &app.hits.agent.history);
    }
    keys.finish_frame(&app.hits.agent.history);
    if app.focus == Focus::AgentHistory
        && let Some(at) = keys.hit()
    {
        let (rect, action) = &app.hits.agent.history[at];
        if matches!(action, HistoryAction::CopyMessage(_)) {
            icons::copy(
                frame,
                (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0),
                p.text_muted,
                *rect,
            );
        }
        focus_outline(frame, *rect, body, p);
    }
    accessibility::capture(app, body, top_tab);
}

fn focus_outline(frame: &mut Frame<'_>, rect: Rect, clip: Rect, palette: &crate::theme::Palette) {
    let line = 1.5;
    let color = palette.accent;
    for area in [
        Rect::new(rect.x, rect.y, rect.w, line),
        Rect::new(rect.x, rect.bottom() - line, rect.w, line),
        Rect::new(rect.x, rect.y + line, line, (rect.h - 2.0 * line).max(0.0)),
        Rect::new(
            rect.right() - line,
            rect.y + line,
            line,
            (rect.h - 2.0 * line).max(0.0),
        ),
    ] {
        frame.rect_clipped(area, 0.0, color, clip);
    }
}

/// 绘制输入框下面的一行控件。
fn draw_tools(app: &mut App, frame: &mut Frame<'_>, p: &Palette, tools: Rect) {
    let small = app.fonts.ui_small;
    let chip_y = tools.y + (TOOLS_H - CHIP_H) / 2.0;

    // 发送（或停止）按钮固定在右端。
    let send = Rect::new(
        tools.right() - SEND,
        tools.y + (TOOLS_H - SEND) / 2.0,
        SEND,
        SEND,
    );
    draw_send(app, frame, p, send);
    app.hits.agent.send = send;

    // 先量出各按钮的宽度，再从右端往左排：模型按钮放不下时截短，优先保住另外两个。
    let model = app.agent_model().unwrap_or("").to_owned();
    let model_label = if model.is_empty() && tools.w < 330.0 {
        t!("settings-ai-model").to_owned()
    } else if model.is_empty() {
        t!("agent-model-unset").to_owned()
    } else {
        model
    };
    let thinking = (app.agent_thinking_choices().len() > 1).then(|| app.agent_thinking());
    let think_label = thinking.as_ref().map(AgentThinking::label);
    let usage = app.agent_context();
    let context_label = if usage.limit == 0 {
        "—".to_owned()
    } else {
        format!("{}%", context_percent(usage))
    };

    let model_need = frame.measure(Font::ui(small), &model_label) + 30.0;
    let think_need = think_label.map_or(0.0, |label| frame.measure(Font::ui(small), label) + 30.0);
    let context_w = frame.measure(Font::ui(small), &context_label) + 34.0;
    let mode = app.agent_permission().unwrap_or_default();
    let mode_w = if app.editor.root().is_none() {
        0.0
    } else if tools.w < 360.0 {
        28.0
    } else {
        (frame.measure(Font::ui(small), mode.label()) + 40.0).min(145.0)
    };
    let context_x = tools.x + if mode_w > 0.0 { mode_w + CHIP_GAP } else { 0.0 };
    let right = send.x - CHIP_GAP;
    let left_end = context_x + context_w + CHIP_GAP;
    let think_gap = if think_label.is_some() { CHIP_GAP } else { 0.0 };
    let available = (right - left_end - think_gap).max(0.0);
    let min_model = 28.0_f32.min(available / 2.0);
    let think_w = think_need.min(available - min_model);
    let model_w = model_need.min(available - think_w);
    let model_rect = Rect::new(right - model_w, chip_y, model_w, CHIP_H);
    let think_rect = Rect::new(model_rect.x - think_gap - think_w, chip_y, think_w, CHIP_H);
    let context_rect = Rect::new(context_x, chip_y, context_w, CHIP_H);

    if mode_w > 0.0 {
        permissions::chip(
            app,
            frame,
            p,
            Rect::new(tools.x, chip_y, mode_w, CHIP_H),
            mode,
        );
    }

    draw_context(app, frame, p, context_rect, &context_label, usage);
    if let Some(label) = think_label {
        draw_picker(app, frame, p, think_rect, label, AgentMenuKind::Thinking);
    }
    draw_picker(
        app,
        frame,
        p,
        model_rect,
        &model_label,
        AgentMenuKind::Model,
    );
}

/// 上下文占用的百分比（取整）。
fn context_percent(usage: ContextUsage) -> u32 {
    if usage.limit == 0 {
        return 0;
    }
    let fraction = usage.tokens as f32 / usage.limit as f32;
    (fraction * 100.0).round() as u32
}

/// 绘制右端的发送按钮：有文字时是实心强调色，没有文字时变淡；模型回答期间变成「停止」。
fn draw_send(app: &App, frame: &mut Frame<'_>, p: &Palette, rect: Rect) {
    let center = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    let radius = rect.w / 2.0;
    if app.agent_send_stops_turn() {
        frame.rounded(rect, radius, p.tab_fill);
        let side = 9.0;
        let stop = Rect::new(center.0 - side / 2.0, center.1 - side / 2.0, side, side);
        frame.rounded(stop, 2.0, p.accent);
        return;
    }
    let ready = !app.agent.chat.input.text().trim().is_empty();
    if ready {
        frame.rounded(rect, radius, p.accent_fill);
        icons::arrow_up(frame, center, 12.0, p.text_on_accent, rect);
    } else {
        frame.rounded(rect, radius, p.hover);
        icons::arrow_up(frame, center, 12.0, p.text_dim, rect);
    }
}

/// 绘制上下文占用：一圈进度环和百分比，点开是明细。
fn draw_context(
    app: &mut App,
    frame: &mut Frame<'_>,
    p: &Palette,
    rect: Rect,
    label: &str,
    usage: ContextUsage,
) {
    let kind = AgentMenuKind::Context;
    let open = app.agent.menu.is_some_and(|menu| menu.kind == kind);
    let hovered = app.pointer.hover == Hover::AgentPicker(kind);
    draw_button(frame, p, rect, rect, hovered, open);
    let color = if open || hovered {
        p.text
    } else {
        p.text_muted
    };
    let fraction = if usage.limit == 0 {
        0.0
    } else {
        usage.tokens as f32 / usage.limit as f32
    };
    icons::progress_ring(
        frame,
        (rect.x + 12.0, rect.y + rect.h / 2.0),
        fraction,
        color,
        p.text_dim.alpha(0.35),
        rect,
    );
    super::label(
        frame,
        app,
        app.fonts.ui_small,
        (rect.x + 23.0, rect),
        label,
        color,
        rect,
    );
    app.hits.agent.pickers.push((rect, kind));
}

/// 绘制等待批准的卡片：说明、改动预览和两个按钮。
fn draw_approval(app: &mut App, frame: &mut Frame<'_>, p: &Palette, body: Rect, composer: Rect) {
    let Some(approval) = app.agent.chat.approval.clone() else {
        return;
    };
    if let Some(request) = &approval.elicitation {
        elicitation::draw(app, frame, p, (body, composer), &approval, request);
        return;
    }
    let row_h = 16.0;
    let diff_h = approval.diff.len().min(APPROVAL_DIFF_LINES) as f32 * row_h;
    let width = (body.w - 2.0 * PAD).max(0.0);
    let question = approval.tool == "request_input";
    let small = app.fonts.ui_small;
    let room = (width - 24.0).max(1.0);
    let login = approval.browser_login();
    let mcp_call = approval.mcp_call();
    let preview: String = match approval.tool.as_str() {
        "codex_login" => t!("agent-account-browser-hint").to_owned(),
        "mcp_login" => t!(
            "agent-mcp-browser-hint",
            origin = approval.detail.lines().next().unwrap_or_default()
        ),
        _ if mcp_call => winc_config::Json::parse(&approval.detail)
            .map_or_else(|| approval.detail.as_str().into(), |args| args.compact())
            .chars()
            .take(480)
            .collect(),
        _ => approval.detail.chars().take(480).collect(),
    };
    let lines = if question || mcp_call {
        preview
            .lines()
            .flat_map(|line| {
                crate::layout::wrap_text(line, room, |s| frame.measure(Font::ui(small), s))
            })
            .take(if mcp_call { 2 } else { 3 })
            .collect::<Vec<_>>()
    } else {
        vec![preview.as_str()]
    };
    let choice_h = 26.0;
    let details_h = lines.len().max(1) as f32 * 18.0;
    let choices_h = approval.choices.len().min(3) as f32 * choice_h;
    let height = 10.0 + 20.0 + details_h + 6.0 + diff_h + choices_h + 34.0 + 8.0;
    let height = height.min((composer.y - 8.0 - body.y).max(64.0));
    let card = Rect::new(
        body.x + PAD,
        composer.y - 8.0 - height,
        width,
        (height - 8.0).max(0.0),
    );
    super::draw_card(frame, p, card, RADIUS_POPUP, p.popup_bg);
    let row = card.inset(12.0, 8.0);

    let title = Rect::new(row.x, row.y, row.w, 20.0);
    super::label(
        frame,
        app,
        app.fonts.ui,
        (title.x, title),
        &approval.title,
        p.text,
        title,
    );
    let mut y = title.bottom() + 2.0;
    for line in lines {
        if y + 18.0 > card.bottom() - 32.0 {
            break;
        }
        let detail = Rect::new(row.x, y, row.w, 18.0);
        let text = super::ellipsize(frame, line, small, detail.w);
        super::label(
            frame,
            app,
            small,
            (detail.x, detail),
            &text,
            p.text_muted,
            detail,
        );
        y += 18.0;
    }
    y += 4.0;
    for (index, choice) in approval.choices.iter().take(3).enumerate() {
        if y + choice_h > card.bottom() - 32.0 {
            break;
        }
        let option = Rect::new(row.x, y, row.w, choice_h - 3.0);
        let hovered = app.pointer.hover == Hover::AgentHistory(app.hits.agent.history.len());
        frame.rounded(option, 4.0, if hovered { p.hover } else { p.group_bg });
        let label = super::ellipsize(frame, &choice.label, small, (option.w - 18.0).max(0.0));
        super::label(
            frame,
            app,
            small,
            (option.x + 8.0, option),
            &label,
            p.text,
            option,
        );
        app.hits
            .agent
            .history
            .push((option, HistoryAction::Answer(approval.ticket, index)));
        y += choice_h;
    }

    // 改动预览：删除的行用错误色，新增的用 Git 的「已添加」色。
    for line in approval.diff.iter().take(APPROVAL_DIFF_LINES) {
        let (sign, color) = match line.kind {
            DiffKind::Added => ("+ ", p.git_added),
            DiffKind::Removed => ("- ", p.git_deleted),
            DiffKind::More => ("  ", p.text_dim),
        };
        let text = super::ellipsize(frame, &line.text, small, row.w - 16.0);
        if y + row_h > card.bottom() - 36.0 {
            break;
        }
        let clip = Rect::new(row.x, y, row.w, row_h);
        super::label(
            frame,
            app,
            small,
            (clip.x, clip),
            &format!("{sign}{text}"),
            color,
            clip,
        );
        y += row_h;
    }

    // 两个按钮靠右：右边「允许」，左边「拒绝」。
    let allow_label = if approval.needs_text() {
        t!("agent-reply")
    } else if approval.opens_url() {
        t!("agent-open-link")
    } else {
        t!("agent-allow")
    };
    let allow_w = frame.measure(Font::ui(app.fonts.ui), allow_label) + 32.0;
    let deny_label = if login {
        t!("common-cancel")
    } else if question {
        t!("agent-question-skip")
    } else {
        t!("agent-deny")
    };
    let deny_w = frame.measure(Font::ui(app.fonts.ui), deny_label) + 32.0;
    let bottom = card.bottom() - 8.0 - 24.0;
    let allow = Rect::new(row.right() - allow_w, bottom, allow_w, 24.0);
    let deny = Rect::new(allow.x - 8.0 - deny_w, bottom, deny_w, 24.0);
    let review_w = (deny.x - row.x - 4.0).clamp(0.0, 90.0);
    if review_w > 32.0 && !login {
        let rect = Rect::new(row.x, bottom, review_w, 24.0);
        super::draw_action_button(
            app,
            frame,
            rect,
            if mcp_call {
                t!("agent-mcp-review-arguments")
            } else {
                t!("agent-review-full")
            },
            ButtonRole::Normal,
            true,
            false,
        );
        app.hits.agent.history.push((rect, HistoryAction::Review));
    }
    let hovered = app.pointer.hover;
    super::draw_action_button(
        app,
        frame,
        deny,
        deny_label,
        ButtonRole::Normal,
        true,
        hovered == Hover::AgentApprove(false),
    );
    super::draw_action_button(
        app,
        frame,
        allow,
        allow_label,
        ButtonRole::Primary,
        !approval.needs_text() || !app.agent.chat.input.text().trim().is_empty(),
        hovered == Hover::AgentApprove(true),
    );
    app.hits.agent.approval = vec![(deny, false), (allow, true)];
    app.hits
        .agent
        .history
        .push((deny, HistoryAction::Approval(false)));
    app.hits
        .agent
        .history
        .push((allow, HistoryAction::Approval(true)));
}

/// 审批卡片里最多列出几行改动。
const APPROVAL_DIFF_LINES: usize = 10;

/// 绘制一个带下拉箭头的选择按钮，当前打开时加深底色。
fn draw_picker(
    app: &mut App,
    frame: &mut Frame<'_>,
    p: &Palette,
    rect: Rect,
    label: &str,
    kind: AgentMenuKind,
) {
    let open = app.agent.menu.is_some_and(|menu| menu.kind == kind);
    let hovered = app.pointer.hover == Hover::AgentPicker(kind);
    draw_button(frame, p, rect, rect, hovered, open);
    let color = if open || hovered {
        p.text
    } else {
        p.text_muted
    };
    let padding = if kind == AgentMenuKind::Model && rect.w < 65.0 {
        20.0
    } else {
        28.0
    };
    let text = super::ellipsize(frame, label, app.fonts.ui_small, rect.w - padding);
    super::label(
        frame,
        app,
        app.fonts.ui_small,
        (rect.x + 8.0, rect),
        &text,
        color,
        rect,
    );
    icons::chevron(
        frame,
        (
            rect.right() - 12.0,
            icon_center_y(app, rect, app.fonts.ui_small),
        ),
        6.0,
        icons::Direction::Down,
        color,
        rect,
    );
    app.hits.agent.pickers.push((rect, kind));
}

/// 绘制打开着的下拉：在按钮上方列出可选项，当前项打勾；上下文则是一张小说明卡片。
fn draw_menu(app: &mut App, frame: &mut Frame<'_>, p: &Palette, body: Rect, composer: Rect) {
    let Some(menu) = app.agent.menu else {
        return;
    };
    let anchor = match menu.kind {
        AgentMenuKind::Tasks | AgentMenuKind::Permissions | AgentMenuKind::Subagents => {
            AgentMenuKind::Actions
        }
        AgentMenuKind::DiffComments
            if !app
                .hits
                .agent
                .pickers
                .iter()
                .any(|(_, kind)| *kind == AgentMenuKind::DiffComments) =>
        {
            AgentMenuKind::Actions
        }
        kind => kind,
    };
    let skill_menu = menu.kind == AgentMenuKind::Skill;
    let button = if skill_menu {
        Some(composer)
    } else {
        app.hits
            .agent
            .pickers
            .iter()
            .find(|(_, kind)| *kind == anchor)
            .map(|(rect, _)| *rect)
    };
    let Some(button) = button else {
        return;
    };
    if menu.kind == AgentMenuKind::Tasks {
        tasks::draw(app, frame, p, body, button);
        return;
    }
    if menu.kind == AgentMenuKind::Context {
        draw_context_card(app, frame, p, body, button, composer);
        return;
    }
    if matches!(
        menu.kind,
        AgentMenuKind::Permissions | AgentMenuKind::ApprovalModes
    ) {
        permissions::menu(app, frame, p, body, button, menu.kind);
        return;
    }
    let skills = if skill_menu {
        app.agent_skill_choices()
    } else {
        Vec::new()
    };
    let thinking = if menu.kind == AgentMenuKind::Thinking {
        app.agent_thinking_choices()
    } else {
        Vec::new()
    };
    let items: Vec<String> = match menu.kind {
        AgentMenuKind::Actions => app
            .agent_actions()
            .into_iter()
            .map(|(_, label)| label)
            .collect(),
        AgentMenuKind::Sessions => app.agent_chat_choices(),
        AgentMenuKind::DiffComments => app.diff_comment_choices(),
        AgentMenuKind::Subagents => app
            .agent_child_choices()
            .into_iter()
            .map(|(label, target)| {
                app.hits.agent.child_targets.push(target);
                label
            })
            .collect(),
        AgentMenuKind::Model => app.agent_models(),
        AgentMenuKind::Skill => skills.iter().map(|(name, _)| name.clone()).collect(),
        _ => thinking
            .iter()
            .map(|level| thinking_choice(app, level))
            .collect(),
    };
    if items.is_empty() {
        return;
    }
    let top_menu = matches!(anchor, AgentMenuKind::Sessions | AgentMenuKind::Actions);
    let area_height = if top_menu {
        body.h
    } else {
        composer.y - body.y - 4.0
    };
    let row_h = if skill_menu { 38.0 } else { 24.0 };
    let count = (items.len()).min(((area_height - 8.0) / row_h).max(0.0) as usize);
    if count == 0 {
        return;
    }
    let max_scroll = items.len() - count;
    let scroll = app.agent.menu_scroll.min(max_scroll);
    app.agent.menu_scroll = scroll;
    app.hits.agent.menu_scroll_max = max_scroll;
    let width = if skill_menu {
        composer.w.min(390.0)
    } else {
        (items
            .iter()
            .map(|item| frame.measure(Font::ui(app.fonts.ui_small), item))
            .fold(button.w, f32::max)
            + 44.0)
            .min(body.w)
    };
    let height = row_h * count as f32 + 8.0;
    let x = if skill_menu {
        composer.x
    } else {
        (button.right() - width)
            .min(body.right() - width)
            .max(body.x)
    };
    let y = if top_menu {
        (button.bottom() + 2.0)
            .min(body.bottom() - height)
            .max(body.y)
    } else {
        composer.y - 4.0 - height
    };
    let card = Rect::new(x, y, width, height);
    app.hits.agent.popup = Some(card);
    super::draw_card(frame, p, card, RADIUS_POPUP, p.popup_bg);

    let current = match menu.kind {
        AgentMenuKind::Sessions
        | AgentMenuKind::Actions
        | AgentMenuKind::DiffComments
        | AgentMenuKind::Subagents => String::new(),
        AgentMenuKind::Model => app.agent_model().unwrap_or("").to_owned(),
        _ => String::new(),
    };
    let current_chat_row = app.selected_chat_row();
    let current_thinking = app.agent_thinking();
    let mut hits = Vec::new();
    for (index, item) in items.iter().enumerate().skip(scroll).take(count) {
        let row = Rect::new(
            card.x + 4.0,
            card.y + 4.0 + (index - scroll) as f32 * row_h,
            card.w - 8.0,
            row_h,
        );
        let hovered = app.pointer.hover == Hover::AgentMenuRow(menu.kind, index);
        if hovered || skill_menu && app.agent.skill_cursor == index {
            frame.rounded(row, 4.0, p.hover);
        }
        if let Some((_, description)) = skills.get(index) {
            let title = super::ellipsize(frame, item, app.fonts.ui_small, row.w - 20.0);
            let detail = super::ellipsize(frame, description, app.fonts.ui_small, row.w - 20.0);
            let title_line = Rect::new(row.x, row.y, row.w, row.h / 2.0 + 2.0);
            let detail_line = Rect::new(row.x, title_line.bottom(), row.w, row.h - title_line.h);
            super::label(
                frame,
                app,
                app.fonts.ui_small,
                (row.x + 8.0, title_line),
                &title,
                p.text,
                row,
            );
            super::label(
                frame,
                app,
                app.fonts.ui_small,
                (row.x + 8.0, detail_line),
                &detail,
                p.text_muted,
                row,
            );
            hits.push((row, (menu.kind, index)));
            continue;
        }
        let selected = match menu.kind {
            AgentMenuKind::Sessions => current_chat_row == Some(index),
            AgentMenuKind::Thinking => thinking.get(index) == Some(&current_thinking),
            _ => *item == current,
        };
        let color = if selected { p.accent } else { p.text };
        let text = super::ellipsize(frame, item, app.fonts.ui_small, row.w - 36.0);
        super::label(
            frame,
            app,
            app.fonts.ui_small,
            (row.x + 8.0, row),
            &text,
            color,
            row,
        );
        if selected {
            icons::check(
                frame,
                (row.right() - 12.0, row.y + row.h / 2.0),
                10.0,
                color,
                row,
            );
        }
        hits.push((row, (menu.kind, index)));
    }
    app.hits.agent.menu = hits;
    if max_scroll > 0 {
        let track = (card.h - 10.0).max(0.0);
        let thumb = (track * count as f32 / items.len() as f32).max(10.0);
        let offset = (track - thumb) * scroll as f32 / max_scroll as f32;
        frame.rounded(
            Rect::new(card.right() - 4.0, card.y + 5.0 + offset, 2.0, thumb),
            1.0,
            p.text_dim,
        );
    }
}

fn thinking_choice(app: &App, level: &AgentThinking) -> String {
    if matches!(level, AgentThinking::Codex(None))
        && let Some(default) = app.agent_default_thinking()
    {
        t!("agent-thinking-default-detail", level = default.label())
    } else {
        level.label().to_owned()
    }
}

/// 绘制上下文占用的说明卡片：消息条数、估算的 token 数和上限，下面一条占比。
fn draw_context_card(
    app: &mut App,
    frame: &mut Frame<'_>,
    p: &Palette,
    body: Rect,
    anchor: Rect,
    composer: Rect,
) {
    let usage = app.agent_context();
    let width = 208.0_f32.min(body.w);
    let height = 112.0_f32.min(composer.y - 8.0 - body.y).max(64.0);
    let x = anchor.x.min(body.right() - width).max(body.x);
    let y = (composer.y - 6.0 - height).max(body.y);
    let card = Rect::new(x, y, width, height);
    app.hits.agent.popup = Some(card);
    super::draw_card(frame, p, card, RADIUS_POPUP, p.popup_bg);
    let small = app.fonts.ui_small;
    let row = card.inset(12.0, 8.0);

    let title = Rect::new(row.x, row.y, row.w, 20.0);
    super::label(
        frame,
        app,
        app.fonts.ui,
        (title.x, title),
        t!("agent-context"),
        p.text,
        title,
    );

    let mut y = title.bottom() + 4.0;
    for (name, value) in [
        (t!("agent-context-messages"), usage.messages.to_string()),
        (
            if app.agent.chat.usage.is_some() && app.agent.chat.input.text().is_empty() {
                t!("agent-context-reported")
            } else {
                t!("agent-context-used")
            },
            tokens_text(usage.tokens),
        ),
        (
            if usage.known_limit || usage.limit == 0 {
                t!("agent-context-limit")
            } else {
                t!("agent-context-input-budget")
            },
            if usage.limit == 0 {
                "—".to_owned()
            } else {
                tokens_text(usage.limit)
            },
        ),
    ] {
        let line = Rect::new(row.x, y, row.w, 20.0);
        super::label(frame, app, small, (line.x, line), name, p.text_muted, line);
        let value_w = frame.measure(Font::ui(small), &value);
        super::label(
            frame,
            app,
            small,
            (line.right() - value_w, line),
            &value,
            p.text,
            line,
        );
        y += 20.0;
    }

    // 底部的占比条：与上面一行留一点距离，颜色与进度环一致。
    let bar = Rect::new(row.x, card.bottom() - 14.0, row.w, 3.0);
    frame.rounded(bar, 1.5, p.border);
    let fraction = if usage.limit == 0 {
        0.0
    } else {
        (usage.tokens as f32 / usage.limit as f32).clamp(0.0, 1.0)
    };
    if fraction > 0.0 {
        let filled = Rect::new(bar.x, bar.y, bar.w * fraction, bar.h);
        frame.rounded(filled, 1.5, p.accent);
    }
}

/// 把 token 数写成便于阅读的样子：上万时以 `k` 为单位。
fn tokens_text(tokens: usize) -> String {
    match tokens {
        0..1000 => tokens.to_string(),
        1000..10_000 => format!("{:.1}k", tokens as f32 / 1000.0),
        _ => format!("{:.0}k", tokens as f32 / 1000.0),
    }
}

/// 去掉回答中的 `<tool>…</tool>` 块：工具请求由执行结果那一行表示，流式接收途中块可能还没有
/// 结束，此时从 `<tool>` 起的内容都不显示。
/// 把一段文字按宽度折行；按字符测量，保留原来的换行。
fn wrap(text: &str, width: f32, frame: &mut Frame<'_>, font: Font) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for c in paragraph.chars() {
            let next = format!("{line}{c}");
            if !line.is_empty() && frame.measure(font, &next) > width {
                lines.push(std::mem::take(&mut line));
            }
            line.push(c);
        }
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}
