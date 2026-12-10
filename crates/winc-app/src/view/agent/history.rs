//! Agent history rendered with the editor's Markdown typesetter and syntax themes.

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use cpui_render::{Font, Frame, Rect};
use winc_i18n::t;
use winc_typeset::{CodeHeaders, Colors, Cx, Env, Item, Memo, Out};

use crate::app::App;
use crate::app::agent::delegation;
use crate::app::agent::history::{
    MatchPart, Occurrence, extra_block, literal, nth_match, output, row_blocks, text::Body,
};
use crate::app::agent::images::HistoryImages;
use crate::app::agent::logs;
use crate::app::agent::{Activity, Message, Role, ToolStatus, media};
use crate::icons::{self, Direction};
use crate::layout::agent::{
    Code, GAP, GROUP_HEADER, HEADER, HistoryAction, PAD, Row, Section, TableBar, TableKey,
    ToolGroup, column,
};
use crate::theme::{PROSE_FONT, Palette};
pub(super) mod groups;
mod search;

impl HistoryAction {
    pub(in crate::view) fn tooltip(&self, app: &App) -> Option<String> {
        Some(match self {
            Self::Latest => t!("agent-history-latest").to_owned(),
            Self::PreviousMatch => t!("workspace-find-previous").to_owned(),
            Self::NextMatch => t!("workspace-find-next").to_owned(),
            Self::CloseSearch => t!("common-close").to_owned(),
            Self::Retry => t!("agent-retry").to_owned(),
            Self::GoalDetails => t!("agent-goal-label").to_owned(),
            Self::CancelChild(_) => t!("agent-delegation-stop").to_owned(),
            Self::GuideChild(_) => t!("agent-delegation-guidance").to_owned(),
            Self::RetryDetails => app
                .agent
                .chat
                .retry_reason
                .as_ref()?
                .chars()
                .take(400)
                .collect(),
            Self::ToggleGroup(row) => {
                let group = app.agent.chat.layout.groups.at(*row)?;
                let fold = if group.open {
                    t!("cmd-fold")
                } else {
                    t!("cmd-unfold")
                };
                format!("{fold} · {}", groups::title(group))
            }
            Self::Toggle(row) => {
                let Role::Tool(tool) = &app.agent.chat.messages.get(*row)?.role else {
                    return None;
                };
                if !tool.expanded
                    && app.agent.chat.layout.groups.at(*row).is_none()
                    && let Some(kind) = tool.step_kind()
                {
                    return Some(format!("{} · {}", t!("cmd-unfold"), groups::label(kind, 1)));
                }
                let detail: String = tool.detail().chars().take(240).collect();
                let toggle = if tool.expanded {
                    t!("cmd-fold")
                } else {
                    t!("cmd-unfold")
                };
                format!("{toggle} · {}\n{detail}", tool.tool_heading())
                    .trim_end()
                    .to_owned()
            }
            Self::ToggleCode(row, block) => if app
                .agent
                .chat
                .folded_code
                .get(row)
                .is_some_and(|b| b.contains(block))
            {
                t!("cmd-unfold")
            } else {
                t!("cmd-fold")
            }
            .to_owned(),
            Self::ToggleDetails(_, _, open) => if *open {
                t!("cmd-fold")
            } else {
                t!("cmd-unfold")
            }
            .to_owned(),
            Self::TableScroll(_) => t!("agent-table-scroll").to_owned(),
            Self::CopyMessage(_) | Self::Copy(..) => t!("cmd-copy").to_owned(),
            Self::Link(url) if url.starts_with("winc-review:") => {
                t!("agent-review-open-location").to_owned()
            }
            Self::Link(url) if url.starts_with("winc-child:") => t!("agent-child-open").to_owned(),
            Self::Link(url) if url.starts_with(delegation::LINK) => {
                t!("agent-child-open").to_owned()
            }
            Self::Link(url) if url.starts_with(crate::app::agent::resources::LINK) => {
                let label = if url.ends_with("/attach") {
                    t!("agent-mcp-resource-attach")
                } else if url.contains("/copy/") {
                    t!("agent-mcp-resource-copy-uri")
                } else if url.contains("/watch/") {
                    t!("agent-mcp-resource-watch")
                } else {
                    t!("agent-mcp-resource-read")
                };
                label.to_owned()
            }
            Self::Link(url) => url.chars().take(240).collect(),
            Self::Image(path) => path.to_string_lossy().into_owned(),
            Self::SentImage(..) => t!("agent-sent-image-open").to_owned(),
            Self::SentImageSource(row, index) => {
                let image = app
                    .agent
                    .chat
                    .messages
                    .get(*row)?
                    .sent_images()
                    .get(*index)?;
                t!("agent-sent-image-source-path", path = image.source.as_str())
            }
            Self::Media(row, index) => app
                .agent
                .chat
                .messages
                .get(*row)?
                .media_attachments()
                .get(*index)?
                .action_label()
                .to_owned(),
            Self::OpenCode { .. } => t!("agent-history-open-editor").to_owned(),
            Self::OpenLog(row) | Self::CopyLog(row) => {
                let log = app.agent.chat.messages.get(*row)?.command_log()?;
                match (self, log.object.is_some(), log.limited) {
                    (Self::OpenLog(_), false, _) => t!("agent-log-open-preview"),
                    (Self::OpenLog(_), true, true) => t!("agent-log-open-retained"),
                    (Self::OpenLog(_), true, false) => t!("agent-history-open-editor"),
                    (_, false, _) => t!("agent-log-copy-preview"),
                    (_, true, true) => t!("agent-log-copy-retained"),
                    _ => t!("cmd-copy"),
                }
                .to_owned()
            }
            Self::Review => {
                if app
                    .agent
                    .chat
                    .approval
                    .as_ref()
                    .and_then(|a| a.elicitation.as_ref())
                    .is_some_and(crate::app::agent::elicitation::Request::takes_text)
                {
                    t!("agent-form-fields").to_owned()
                } else {
                    t!("agent-review-full").to_owned()
                }
            }
            Self::Approval(false) => t!("agent-deny").to_owned(),
            Self::Approval(true) => match app
                .agent
                .chat
                .approval
                .as_ref()
                .and_then(|a| a.elicitation.as_ref())
                .map(|r| &r.kind)
            {
                Some(crate::app::agent::elicitation::Kind::Form(form))
                    if form.field().is_some() =>
                {
                    t!("agent-form-next")
                }
                Some(crate::app::agent::elicitation::Kind::Form(_)) => t!("agent-form-send"),
                Some(crate::app::agent::elicitation::Kind::Url(browser)) if !browser.reviewed => {
                    t!("agent-form-full-url")
                }
                Some(crate::app::agent::elicitation::Kind::Url(_)) => t!("agent-open-link"),
                None => t!("agent-allow"),
            }
            .to_owned(),
            Self::ElicitationCancel => t!("common-cancel").to_owned(),
            Self::FormBack => t!("agent-form-back").to_owned(),
            Self::FormOptions => t!("agent-form-more-options").to_owned(),
            Self::ReviewControl(url) if url.ends_with("/rerun") => {
                t!("agent-review-rerun").to_owned()
            }
            Self::ReviewControl(url) if url.contains("/recheck/") => {
                t!("agent-review-recheck").to_owned()
            }
            Self::ReviewControl(url) if url.contains("/note/") => {
                t!("agent-review-note-title").to_owned()
            }
            Self::ReviewControl(_) => t!("agent-review-toggle-hint").to_owned(),
            Self::Answer(ticket, index) => {
                let a = app
                    .agent
                    .chat
                    .approval
                    .as_ref()
                    .filter(|a| a.ticket == *ticket)?;
                if let Some(form) = a.elicitation.as_ref().and_then(|r| r.form()) {
                    form.options()
                        .into_iter()
                        .find(|(i, _)| i == index)?
                        .1
                        .title
                } else {
                    let choice = a.choices.get(*index)?;
                    if choice.description.is_empty() {
                        choice.label.clone()
                    } else {
                        choice.description.clone()
                    }
                }
            }
            Self::TurnChanges(_) => t!("agent-checkpoint-turn").to_owned(),
            Self::EditPrompt(_) => t!("agent-fork-edit").to_owned(),
        })
    }
}

#[derive(Clone, Copy)]
struct RowState<'a> {
    streaming: bool,
    folds: Option<&'a BTreeSet<usize>>,
    details: Option<&'a BTreeSet<usize>>,
    query: Option<(&'a str, &'a winc_search::Matcher)>,
    focus: Option<Occurrence>,
    log_match: Option<&'a logs::Snippet>,
    group_head: Option<ToolGroup>,
    body: BodyState,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum BodyState {
    Ready,
    Loading,
    Unavailable,
}

const CODE_BAR: f32 = 23.0;

// Keep a large tool log or code fence from taking over the conversation. Copy
// and Open in editor use the original, including its final newline.
fn preview_end(text: &str) -> usize {
    let end = winc_search::complete_prefix(&text.as_bytes()[..text.len().min(8192)]);
    text[..end]
        .match_indices('\n')
        .nth(31)
        .filter(|&(i, _)| i + 1 < text.len())
        .map_or(end, |(i, _)| i)
}

fn code_preview(text: &str, target: Option<&std::ops::Range<usize>>) -> std::ops::Range<usize> {
    let end = preview_end(text);
    let Some(target) = target.filter(|r| r.end > end) else {
        return 0..end;
    };
    let line = text[..target.start].rfind('\n').map_or(0, |i| i + 1);
    // Show ordinary source lines from their beginning. A match thousands of
    // characters into a single line still gets a bounded amount of context.
    let start = if target.start - line <= 256 {
        line
    } else {
        text[line..target.start]
            .char_indices()
            .rev()
            .nth(31)
            .map_or(line, |(i, _)| line + i)
    };
    start..target.end.max(start + preview_end(&text[start..]))
}

fn tail_preview(text: &str) -> std::ops::Range<usize> {
    let mut start = text.len().saturating_sub(8192);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    if let Some((i, _)) = text[start..]
        .trim_end_matches('\n')
        .rmatch_indices('\n')
        .nth(31)
    {
        start += i + 1;
    }
    start..text.len()
}

#[cfg(test)]
#[test]
fn a_search_reveals_the_matching_code_even_after_the_preview_boundary() {
    use crate::app::agent::history::matcher;
    let log = format!("{}{}错误 NEEDLE\n", "ok\n".repeat(500), "注".repeat(3000));
    assert!(!log[code_preview(&log, None)].contains("NEEDLE"));
    let hit = nth_match(&matcher("错误 needle").unwrap(), &log, 0);
    let matched = &log[code_preview(&log, hit.as_ref())];
    assert!(matched.contains("错误 NEEDLE"));
    assert!(matched.len() < 256);
    let exact = "一行\n".repeat(32);
    assert_eq!(code_preview(&exact, None), 0..exact.len());
}

#[test]
fn collapsed_failures_show_the_cause_and_expanded_logs_include_the_exit_code() {
    use crate::app::agent::history::error_line;
    let output = format!(
        "{}error[E0425]: 找不到配置\n  --> src/main.rs:23:4\nerror: could not compile project\nexit 101\n",
        "Compiling dependency\n".repeat(800)
    );
    assert_eq!(error_line(&output), "error[E0425]: 找不到配置");
    let shown = &output[tail_preview(&output)];
    assert!(
        shown.lines().count() <= 32
            && shown.contains("找不到配置")
            && shown.ends_with("exit 101\n")
    );
    assert_eq!(crate::app::agent::exit_code(&output), Some("101"));
    assert_eq!(
        error_line("Downloading\n[stderr]\naccess refused\nexit 7"),
        "access refused"
    );
    let one = "字".repeat(5000);
    assert!(one[tail_preview(&one)].len() <= 8192);
}

fn layout(
    frame: &mut Frame<'_>,
    p: &Palette,
    (width, size): (f32, f32),
    message: &Message,
    key: u64,
    state: RowState<'_>,
    images: &HistoryImages,
) -> Row {
    if state.group_head.is_some_and(|g| !g.open) {
        return Row {
            key,
            height: GROUP_HEADER,
            sections: Vec::new(),
            loading_body: false,
            images: Vec::new(),
            match_y: None,
        };
    }
    let mut y = HEADER
        + if state.group_head.is_some() {
            GROUP_HEADER
        } else {
            0.0
        };
    let mut sections = Vec::new();
    let matcher = state.query.map(|(_, matcher)| matcher);
    let mut match_y = None;
    let mut memo = Memo::default();
    let paths = std::cell::RefCell::new(BTreeSet::new());
    let resolve = |url: &str| {
        let path = if let Some(index) = url.strip_prefix(media::IMAGE) {
            let entry = message
                .media_attachments()
                .get(index.parse::<usize>().ok()?)?;
            images.media_path(entry)?
        } else if let Some(index) = url.strip_prefix(crate::app::agent::images::SAVED_IMAGE) {
            let entry = message.sent_images().get(index.parse::<usize>().ok()?)?;
            images.sent_path(entry)?
        } else {
            images.resolve(url)?
        };
        paths.borrow_mut().insert(path.clone());
        Some(path)
    };
    let mut cx = Cx {
        frame,
        base: size,
        prose: PROSE_FONT,
        token: &|kind| p.token(kind),
        surface: p.group_bg,
        accent: p.accent,
        colors: Colors::new(p.text, p.text_muted, p.accent, p.dark),
        dark: p.dark,
        images: &images.slots,
        image_path: &resolve,
        wanted: Vec::new(),
        memo: &mut memo,
        toggled: &Default::default(),
        text: String::new(),
        chars: 0,
        raw: None,
        cell: None,
        heading_number: None,
        preedit: false,
        line_numbers: false,
        tall: 320.0,
        repeat: 0,
        toggles: Default::default(),
        bleed: (0.0, 0.0),
    };
    let mut blocks = match state.body {
        BodyState::Loading => vec![literal(t!("agent-history-body-loading"))],
        BodyState::Ready | BodyState::Unavailable => row_blocks(message, state.streaming, false),
    };
    if let Some(snippet) = state.log_match
        && let Some(block) = blocks.get_mut(logs::OUTPUT_BLOCK)
    {
        *block = output(&snippet.text, "");
    }
    let ordinary = blocks.len();
    if let Some(focus) = state.focus
        && state.body != BodyState::Loading
        && !matches!(&message.role, Role::Tool(t) if !t.expanded)
        && let Some(extra) = extra_block(message, state.streaming, focus.part)
    {
        blocks.push(extra);
    }
    if state.body == BodyState::Unavailable {
        blocks.push(literal(t!("agent-history-body-unavailable")));
    }
    let last = blocks.len().saturating_sub(1);
    let mut numbers = crate::app::agent::history::details::Numbers::default();
    for (i, mut block) in blocks.into_iter().enumerate() {
        let env = Env {
            color: if state.body == BodyState::Loading
                || (state.body == BodyState::Unavailable && i == last)
            {
                p.text_muted
            } else {
                p.text
            },
            depth: 0,
        };
        let log_match = (i == logs::OUTPUT_BLOCK)
            .then_some(state.log_match)
            .flatten();
        let focus = state
            .focus
            .filter(|f| f.part == MatchPart::Block(i) || i == ordinary || log_match.is_some());
        let mut codes = Vec::new();
        let mut target_byte = None;
        let details = crate::app::agent::history::details::prepare(
            &mut block,
            i,
            &mut numbers,
            state.details,
            matcher.zip(focus.filter(|f| f.part != MatchPart::Log).map(|f| f.nth)),
            |fence, lang, text| {
                let target = log_match
                    .map(|m| m.hit.clone())
                    .or_else(|| fence.nth.and_then(|n| nth_match(matcher?, text, n)));
                let failed_output = i > 0
                    && target.is_none()
                    && matches!(&message.role, Role::Tool(t) if t.status == ToolStatus::Failed && t.call.name == "run_command");
                let range = if failed_output {
                    tail_preview(text)
                } else {
                    code_preview(text, target.as_ref())
                };
                let folded = log_match.is_none()
                    && i < ordinary
                    && state.folds.is_some_and(|ids| ids.contains(&fence.id));
                if let Some(target) = target {
                    let prefix = if range.start == 0 { 0 } else { "…\n".len() };
                    target_byte = Some((codes.len(), prefix + target.start - range.start));
                }
                let code = Code {
                    id: fence.id,
                    ordinal: fence.ordinal,
                    language: lang.clone(),
                    text: Arc::from(text.as_str()),
                    abbreviated: range.len() < text.len(),
                    folded,
                };
                if code.abbreviated && !folded {
                    *text = format!(
                        "{}{}{}",
                        if range.start > 0 { "…\n" } else { "" },
                        &code.text[range.clone()],
                        if range.end < code.text.len() {
                            "\n…"
                        } else {
                            ""
                        },
                    );
                }
                // Searching the diagram's source must also expose tokens which
                // have no glyph in the rendered diagram.
                if focus.is_some() && lang == "mermaid" {
                    lang.clear();
                }
                codes.push(code);
                folded
            },
        );
        let mut out = Out::default();
        if !codes.is_empty() {
            out.code_headers = Some(CodeHeaders {
                height: CODE_BAR,
                folded: codes.iter().map(|c| c.folded).collect(),
                placed: Vec::with_capacity(codes.len()),
            });
        }
        cx.text.clear();
        cx.chars = 0;
        let height = cx
            .block(
                &block,
                0.0,
                0.0,
                (width - PAD * 2.0).max(18.0),
                env,
                &mut out,
            )
            .height;
        let placed = out
            .code_headers
            .take()
            .map(|h| h.placed)
            .unwrap_or_default();
        let mark = target_byte
            .and_then(|(i, at)| {
                placed
                    .get(i)
                    .map(|(_, start)| search::FocusMatch::Byte(start + at))
            })
            .or_else(|| details.visible_match.map(search::FocusMatch::Nth));
        let mut table_match = None;
        if let Some(matcher) = matcher {
            let found = search::highlight(matcher, &cx.text, &mut out, p, mark);
            if focus.is_some() {
                match_y = Some(y + found.map_or(0.0, |(_, rect)| rect.y));
                table_match = found.and_then(|(item, rect)| {
                    out.scrolls
                        .iter()
                        .position(|s| s.items.contains(&(item as u32)))
                        .map(|i| (i, rect))
                });
            }
        }
        // Each typeset paragraph ends with a separator, even the last one.
        // The selection joins blocks itself and keeps real blank lines in code.
        if cx.text.ends_with('\n') {
            cx.text.pop();
        }
        sections.push(Section {
            y,
            items: out.items,
            text: std::mem::take(&mut cx.text),
            codes: placed
                .into_iter()
                .map(|(rect, _)| rect)
                .zip(codes)
                .collect(),
            details: details.headers,
            tables: out.scrolls,
            table_match,
        });
        y += height + 6.0;
    }
    let height = if sections.is_empty() && matches!(message.role, Role::Assistant | Role::Partial) {
        0.0
    } else {
        y + 4.0
    };
    Row {
        key,
        height,
        sections,
        loading_body: state.body == BodyState::Loading,
        images: paths
            .into_inner()
            .into_iter()
            .map(|path| {
                let size = images.size(&path);
                (path, size)
            })
            .collect(),
        match_y,
    }
}

fn key(message: &Message, style: u64, state: RowState<'_>) -> u64 {
    let mut hash = DefaultHasher::new();
    style.hash(&mut hash);
    (
        state.streaming,
        state.folds,
        state.details,
        state.query.map(|(q, _)| q),
        state.focus,
        state.log_match,
        state.group_head,
        state.body,
    )
        .hash(&mut hash);
    std::mem::discriminant(&message.role).hash(&mut hash);
    message.sent_images().hash(&mut hash);
    if let Role::Tool(tool) = &message.role {
        tool.expanded.hash(&mut hash);
        tool.status.hash(&mut hash);
        tool.history.media.hash(&mut hash);
        tool.history.log.hash(&mut hash);
        tool.history.approved_automatically.hash(&mut hash);
        if let Some(child) = &tool.history.delegated {
            (child.status, child.reused, &child.activity, child.answer()).hash(&mut hash);
        }
        if !tool.expanded {
            if tool.shows_output_when_collapsed() {
                message.text.hash(&mut hash);
            }
            return hash.finish();
        }
        tool.call.name.hash(&mut hash);
        tool.call.arguments.hash(&mut hash);
    }
    message.text.hash(&mut hash);
    hash.finish()
}

pub(super) fn draw_messages(app: &mut App, frame: &mut Frame<'_>, p: &Palette, list: Rect) {
    app.agent.chat.layout.bodies.begin_frame();
    app.refresh_agent_history_search();
    let from = app.hits.agent.history.len();
    let list = search::toolbar(app, frame, p, list);
    app.agent
        .chat
        .layout
        .keyboard
        .add(None, from, &app.hits.agent.history);
    app.hits.agent.list = list;
    if list.h < 1.0 || list.w < 1.0 {
        return;
    }
    let base = app.fonts.ui;
    let root = app.agent_root().map(std::path::Path::to_owned);
    let media_dir = app.agent.chat.media_directory();
    let attachment_dir = app.agent.chat.attachment_directory();
    app.agent
        .images
        .bind(root.clone(), media_dir.clone(), attachment_dir.clone());
    app.agent.images.poll();
    if app.agent.chat.messages.is_empty() {
        app.request_agent_images(&BTreeSet::new());
        let font = Font::ui(base);
        let lines = super::wrap(
            t!("agent-empty-hint"),
            (list.w - 14.0).max(1.0),
            frame,
            font,
        );
        for (i, line) in lines.iter().enumerate() {
            frame.text(
                font,
                (list.x + 6.0, list.y + 22.0 + i as f32 * base * 1.5),
                line,
                p.text_muted,
                list,
            );
        }
        return;
    }
    let (left, width) = column(list);
    let retry_row = app.agent.chat.retry_row();
    let style = winc_typeset::memo_key(|hash| {
        width.to_bits().hash(hash);
        base.to_bits().hash(hash);
        (p as *const Palette).hash(hash);
        frame.metrics(Font::ui(base)).cell.to_bits().hash(hash);
        winc_i18n::locale().hash(hash);
        root.hash(hash);
        media_dir.hash(hash);
        attachment_dir.hash(hash);
    });
    let mouse = app.mouse();
    let (body_dir, proxy) = app.agent_body_source();
    let cache = &mut app.agent.chat.layout;
    let mut bodies = std::mem::take(&mut cache.bodies);
    if let Some(object) = cache
        .search
        .as_ref()
        .and_then(|search| search.awaiting_body)
        .and_then(|hit| app.agent.chat.messages.get(hit.row)?.text.object())
    {
        bodies.get(object, body_dir.as_deref(), proxy.as_ref());
    }
    let search = cache.search.as_ref().and_then(|s| {
        Some((
            s.active?,
            s.query.clone(),
            s.pattern.clone(),
            s.log_snippet(&app.agent.chat.messages),
        ))
    });
    let messages = &app.agent.chat.messages;
    let images = &app.agent.images;
    let mut visible_images = BTreeSet::new();
    let mut measure = |i: usize, old: Option<&Row>, group: Option<ToolGroup>| {
        let message = &messages[i];
        let mut state = RowState {
            streaming: app.agent.chat.streaming == Some(i),
            folds: app.agent.chat.folded_code.get(&i),
            details: app.agent.chat.toggled_details.get(&i),
            group_head: group.filter(|g| g.start == i),
            query: search
                .as_ref()
                .map(|(_, q, pattern, _)| (q.as_ref(), pattern.as_ref())),
            focus: search
                .as_ref()
                .map(|(hit, ..)| *hit)
                .filter(|hit| hit.row == i),
            log_match: search
                .as_ref()
                .filter(|(hit, ..)| hit.row == i)
                .and_then(|(_, _, _, snippet)| snippet.as_deref()),
            body: BodyState::Ready,
        };
        let body = message.text.object().filter(|_| {
            !state.group_head.is_some_and(|group| !group.open)
                && !matches!(&message.role, Role::Tool(tool) if !tool.expanded && !tool.shows_output_when_collapsed())
        });
        let loaded = match body.map(|body| bodies.get(body, body_dir.as_deref(), proxy.as_ref())) {
            Some(Body::Complete(text)) => Some(text),
            Some(Body::Loading) => {
                state.body = BodyState::Loading;
                None
            }
            Some(Body::Unavailable) => {
                state.body = BodyState::Unavailable;
                None
            }
            None => None,
        };
        let key = key(message, style, state);
        if old.is_some_and(|row| {
            row.key == key && row.images.iter().all(|(p, s)| images.size(p) == *s)
        }) {
            return None;
        }
        let resolved = loaded.as_ref().map(|text| Message {
            role: message.role.clone(),
            text: text.as_ref().into(),
        });
        Some(layout(
            frame,
            p,
            (width, base),
            resolved.as_ref().unwrap_or(message),
            key,
            state,
            images,
        ))
    };
    (app.agent.chat.scroll, app.agent.chat.scroll_max) = cache.prepare(
        messages,
        list.h,
        app.agent.chat.scroll,
        app.agent.chat.scroll_max,
        &mut measure,
    );
    let copied = if app.panes.drawing_background {
        None
    } else {
        if app.focus != crate::app::Focus::AgentHistory {
            cache.copy_pending = None;
        }
        cache.advance_copy(|i, group| measure(i, None, group))
    };
    bodies.finish_frame(body_dir, proxy.as_ref());
    cache.bodies = bodies;
    let top = app.agent.chat.scroll_max - app.agent.chat.scroll;
    for (&index, row) in &cache.rows {
        if row.height <= 0.0 {
            continue;
        }
        let message = &messages[index];
        let y = list.y + GAP + (cache.offsets[index] - top);
        let mut rect = Rect::new(left, y, width, row.height);
        if rect.y >= list.bottom() {
            break;
        }
        if rect.bottom() < list.y {
            continue;
        }
        let hits = &mut app.hits.agent.history;
        let control_start = hits.len();
        let small = app.fonts.ui_small;
        if let Some(group) = cache.groups.at(index).filter(|g| g.start == index) {
            let bar = Rect::new(left, y, width, GROUP_HEADER);
            let clip = bar.intersect(list);
            if clip.h > 0.0 {
                let total = group.steps().nth(1).map(|_| group.end - group.start);
                let title = if total.is_some() {
                    groups::compact_title(group)
                } else {
                    groups::title(group)
                };
                groups::header(
                    frame,
                    p,
                    (bar, clip),
                    small,
                    (&title, group.open, total),
                    mouse,
                );
                hits.push((clip, HistoryAction::ToggleGroup(index)));
            }
            if !group.open {
                cache.keyboard.add(Some(index), control_start, hits);
                continue;
            }
            rect.y += GROUP_HEADER;
            rect.h -= GROUP_HEADER;
        }
        let clip = rect.intersect(list);
        let title = match &message.role {
            Role::Tool(tool) => {
                let waiting = app
                    .agent
                    .chat
                    .approval
                    .as_ref()
                    .is_some_and(|approval| approval.call_id == tool.call.id);
                let exit = (tool.call.name == "run_command" && tool.status == ToolStatus::Failed)
                    .then(|| crate::app::agent::exit_code(&message.text))
                    .flatten();
                if !waiting
                    && !tool.expanded
                    && cache.groups.at(index).is_none()
                    && let Some(kind) = tool.step_kind()
                {
                    let bar = Rect::new(left, rect.y, width, HEADER);
                    groups::header(
                        frame,
                        p,
                        (bar, bar.intersect(clip)),
                        small,
                        (&groups::label(kind, 1), false, None),
                        mouse,
                    );
                } else {
                    tool_header(frame, p, (rect, clip), small, tool, waiting, exit);
                }
                hits.push((
                    Rect::new(left, rect.y, width, HEADER).intersect(list),
                    HistoryAction::Toggle(index),
                ));
                None
            }
            Role::User | Role::UserWithImages(_) => {
                frame.rect_clipped(
                    rect,
                    9.0,
                    p.accent.alpha(if p.dark { 0.12 } else { 0.07 }),
                    clip,
                );
                Some((t!("agent-role-user"), p.accent))
            }
            Role::Assistant => Some(("Winc Agent", p.text_muted)),
            Role::Review(_) => Some((t!("agent-review-label"), p.text_muted)),
            Role::Partial => Some((t!("agent-partial-reply"), p.text_muted)),
            Role::Notice if retry_row == Some(index) => {
                Some((t!("agent-request-interrupted"), p.warning))
            }
            Role::Notice => Some((t!("agent-event-notice"), p.warning)),
        };
        if let Some((title, color)) = title {
            frame.text(
                Font::ui(small).bold(),
                (left + PAD, rect.y + 16.0),
                title,
                color,
                clip,
            );
            let copy = Rect::new(rect.right() - 26.0, rect.y + 1.0, 24.0, 23.0);
            if retry_row == Some(index) {
                let label = t!("agent-retry");
                let w = frame.measure(Font::ui(small), label) + 14.0;
                let action = Rect::new(copy.x - w - 2.0, copy.y, w, copy.h).intersect(clip);
                if action.w >= w && action.x >= left + PAD + frame.measure(Font::ui(small), title) {
                    frame.rect_clipped(action, 5.0, p.accent.alpha(0.12), clip);
                    frame.text(
                        Font::ui(small),
                        (action.x + 7.0, rect.y + 16.0),
                        label,
                        p.accent,
                        clip,
                    );
                    hits.push((action, HistoryAction::Retry));
                }
            }
            if message.is_user() {
                let edit = Rect::new(copy.x - 24.0, copy.y, 24.0, copy.h).intersect(clip);
                icons::branch_small(
                    frame,
                    (edit.x + 12.0, copy.y + 11.0),
                    if edit.contains(mouse.0, mouse.1) {
                        p.accent
                    } else {
                        p.text_muted
                    },
                    edit,
                );
                hits.push((edit, HistoryAction::EditPrompt(index)));
                let turn = index + 1;
                let files = crate::app::agent::changed_file_count(&app.agent.chat.changes, turn);
                if files != 0 {
                    let label = t!("agent-checkpoint-files", count = files);
                    let font = Font::ui(small);
                    let w = frame.measure(font, &label) + 19.0;
                    let x = edit.x - w;
                    if x > left + PAD + frame.measure(font.bold(), title) + 5.0 {
                        let action = Rect::new(x, rect.y + 1.0, w, 23.0).intersect(clip);
                        frame.text(font, (x + 3.0, rect.y + 16.0), &label, p.accent, action);
                        icons::chevron(
                            frame,
                            (x + w - 8.0, rect.y + 12.0),
                            6.0,
                            Direction::Right,
                            p.accent,
                            action,
                        );
                        hits.push((action, HistoryAction::TurnChanges(turn)));
                    }
                }
            }
            if rect.contains(mouse.0, mouse.1) {
                icons::copy(frame, (copy.x + 12.0, copy.y + 11.0), p.text_muted, clip);
            }
            hits.push((copy.intersect(clip), HistoryAction::CopyMessage(index)));
        }
        if search.as_ref().is_some_and(|(hit, ..)| hit.row == index) {
            frame.rect_clipped(
                Rect::new(left, rect.y + 4.0, 2.0, HEADER - 8.0),
                1.0,
                p.accent,
                clip,
            );
        }
        for (i, section) in row.sections.iter().enumerate() {
            let x = left + PAD;
            let top = y + section.y;
            if top > clip.bottom() {
                break;
            }
            if row
                .sections
                .get(i + 1)
                .is_some_and(|next| y + next.y < clip.y)
            {
                continue;
            }
            for (area, code) in &section.codes {
                let bar = Rect::new(x + area.x, top + area.y, area.w, area.h);
                let visible = bar.intersect(clip);
                if visible.h <= 0.0 || visible.w <= 0.0 {
                    continue;
                }
                let extra = search
                    .as_ref()
                    .filter(|(hit, ..)| hit.row == index)
                    .and_then(|(hit, _, _, snippet)| match hit.part {
                        MatchPart::Log if i == logs::OUTPUT_BLOCK && snippet.is_some() => {
                            Some(hit.part)
                        }
                        MatchPart::ToolName | MatchPart::Source if i + 1 == row.sections.len() => {
                            Some(hit.part)
                        }
                        _ => None,
                    });
                let label = match (extra, &message.role, i, code.language.as_str()) {
                    (Some(MatchPart::Log), ..) => t!("agent-history-match-log"),
                    (Some(MatchPart::Source), ..) => t!("agent-history-match-source"),
                    (Some(MatchPart::ToolName), ..) => t!("agent-history-match-tool"),
                    (_, Role::Tool(tool), _, language) if tool.history.delegated.is_some() => {
                        if language.is_empty() {
                            t!("agent-code")
                        } else {
                            language
                        }
                    }
                    (_, Role::Tool(tool), 1, "json") if tool.status == ToolStatus::Blocked => {
                        t!("agent-arguments")
                    }
                    (_, Role::Tool(_), 0, _) => t!("agent-arguments"),
                    (_, Role::Tool(_), _, _) => t!("agent-output"),
                    (_, _, _, "") => t!("agent-code"),
                    _ => &code.language,
                };
                code_header(
                    frame,
                    p,
                    (bar, visible),
                    small,
                    label,
                    code,
                    extra.is_some(),
                    (extra == Some(MatchPart::Log) || extra.is_none() && i == logs::OUTPUT_BLOCK)
                        .then(|| message.command_log())
                        .flatten(),
                    index,
                    hits,
                );
            }
            let selected = cache
                .selection
                .and_then(|s| s.chars(index, i))
                .map(|chars| {
                    let color = if app.focus == crate::app::Focus::AgentHistory {
                        p.selection
                    } else {
                        p.selection_inactive
                    };
                    (chars, color)
                });
            let mut details = section.details.iter();
            let section_hit_start = hits.len();
            for (item_index, item) in section.items.iter().enumerate() {
                let (x, clip) = if let Some((table, scroller)) = section.table_of(item_index) {
                    let r = scroller.rect;
                    let offset = cache.table_offset(
                        TableKey {
                            row: index,
                            block: i,
                            table,
                        },
                        scroller.max(),
                    );
                    (
                        x - offset,
                        clip.intersect(Rect::new(x + r.x, top + r.y, r.w, r.h)),
                    )
                } else {
                    (x, clip)
                };
                crate::view::preview::markdown::draw_plain(
                    frame,
                    std::slice::from_ref(item),
                    (x, top),
                    clip,
                    selected.clone(),
                );
                match item {
                    Item::Image { rect, path, .. } => {
                        let image = Rect::new(x + rect.x, top + rect.y, rect.w, rect.h);
                        if image.y < clip.bottom() && image.bottom() >= clip.y {
                            visible_images.insert(path.clone());
                            if let Some(px) = images.pixels(path) {
                                frame.pixels_scaled(image, px.width, px.height, &px.rgba, clip);
                                let attachment =
                                    message.media_attachments().iter().position(|entry| {
                                        images.media_path(entry).as_ref() == Some(path)
                                    });
                                let action = if let Some(attachment) = attachment {
                                    HistoryAction::Media(index, attachment)
                                } else if let Some(attachment) =
                                    message.sent_images().iter().position(|entry| {
                                        images.sent_path(entry).as_ref() == Some(path)
                                    })
                                {
                                    HistoryAction::SentImage(index, attachment)
                                } else {
                                    HistoryAction::Image(path.clone())
                                };
                                hits.push((image.intersect(clip), action));
                            }
                        }
                    }
                    Item::Link { rect, url, .. } => {
                        let action = if url.starts_with(winc_typeset::DETAILS) {
                            let Some(&(id, open)) = details.next() else {
                                continue;
                            };
                            HistoryAction::ToggleDetails(index, id, open)
                        } else if url.starts_with("winc-review-action:") {
                            if !matches!(&message.role, Role::Review(report) if report.has_control(url))
                            {
                                continue;
                            }
                            HistoryAction::ReviewControl(url.clone())
                        } else if let Some((id, stop)) = url
                            .strip_prefix(delegation::STOP_LINK)
                            .map(|id| (id, true))
                            .or_else(|| {
                                url.strip_prefix(delegation::GUIDE_LINK)
                                    .map(|id| (id, false))
                            })
                        {
                            if !matches!(&message.role, Role::Tool(tool) if tool.history.delegated.as_ref().is_some_and(|child| child.id == id && child.status == delegation::Status::Running))
                            {
                                continue;
                            }
                            if stop {
                                HistoryAction::CancelChild(Arc::from(id))
                            } else {
                                HistoryAction::GuideChild(Arc::from(id))
                            }
                        } else if url.starts_with(crate::app::agent::resources::LINK) {
                            if !crate::app::agent::resources::owns_link(message, url) {
                                continue;
                            }
                            HistoryAction::Link(url.clone())
                        } else if let Some(attachment) =
                            url.strip_prefix(crate::app::agent::images::SOURCE_IMAGE)
                        {
                            let Some(attachment) = attachment
                                .parse::<usize>()
                                .ok()
                                .filter(|&i| i < message.sent_images().len())
                            else {
                                continue;
                            };
                            HistoryAction::SentImageSource(index, attachment)
                        } else if let Some(attachment) =
                            url.strip_prefix(crate::app::agent::images::SAVED_IMAGE)
                        {
                            let Some(attachment) = attachment
                                .parse::<usize>()
                                .ok()
                                .filter(|&i| i < message.sent_images().len())
                            else {
                                continue;
                            };
                            HistoryAction::SentImage(index, attachment)
                        } else if let Some(attachment) = url.strip_prefix(media::LINK) {
                            let Some(attachment) = attachment
                                .parse::<usize>()
                                .ok()
                                .filter(|&i| i < message.media_attachments().len())
                            else {
                                continue;
                            };
                            HistoryAction::Media(index, attachment)
                        } else if !url.starts_with('\u{1}') {
                            HistoryAction::Link(url.clone())
                        } else {
                            continue;
                        };
                        let hit =
                            Rect::new(x + rect.x, top + rect.y, rect.w, rect.h).intersect(clip);
                        if hit.w > 0.0 && hit.h > 0.0 {
                            // Inline links in a summary sit above its whole-row toggle.
                            if matches!(action, HistoryAction::ToggleDetails(..)) {
                                hits.insert(section_hit_start, (hit, action));
                            } else {
                                hits.push((hit, action));
                            }
                        }
                    }
                    Item::Check { rect, checked, .. } => {
                        let r = Rect::new(x + rect.x, top + rect.y, rect.w, rect.h);
                        frame.rect_clipped(
                            r,
                            3.0,
                            if *checked { p.accent } else { p.border },
                            clip,
                        );
                        if *checked {
                            icons::check(
                                frame,
                                (r.x + r.w / 2.0, r.y + r.h / 2.0),
                                7.0,
                                p.editor_bg,
                                clip,
                            );
                        }
                    }
                    Item::Path {
                        strokes,
                        width,
                        color,
                        ..
                    } => {
                        let moved = strokes
                            .iter()
                            .map(|&s| winc_typeset::shift(s, x, top))
                            .collect::<Vec<_>>();
                        frame.stroke(&moved, *width, *color, clip);
                    }
                    Item::Polygon { points, color, .. } => {
                        let moved = points
                            .iter()
                            .map(|&(a, b)| (a + x, b + top))
                            .collect::<Vec<_>>();
                        frame.polygon(&moved, *color, clip);
                    }
                    _ => {}
                }
            }
            for (table, scroller) in section.tables.iter().enumerate() {
                let r = scroller.rect;
                let area = Rect::new(x + r.x, top + r.y, r.w, r.h);
                let visible = area.intersect(clip);
                if visible.h <= 0.0 || visible.w <= 0.0 {
                    continue;
                }
                let key = TableKey {
                    row: index,
                    block: i,
                    table,
                };
                let h = winc_typeset::SCROLL_BAR_ROOM;
                let track = Rect::new(area.x, area.bottom() - h, area.w, h);
                let offset = cache.table_offset(key, scroller.max());
                crate::view::preview::markdown::draw_table_fades(
                    frame, p, scroller, area, offset, clip,
                );
                if let Some(thumb) =
                    crate::layout::hscrollbar_thumb(track, offset, scroller.content)
                {
                    let color = if visible.contains(mouse.0, mouse.1) {
                        p.scrollbar_active
                    } else {
                        p.scrollbar
                    };
                    frame.rect_clipped(thumb, thumb.h / 2.0, color, clip);
                    app.hits.agent.tables.push(TableBar {
                        key,
                        area: visible,
                        track,
                        content: scroller.content,
                    });
                    let hit = track.intersect(visible);
                    if hit.h > 0.0 {
                        hits.push((hit, HistoryAction::TableScroll(key)));
                    }
                }
            }
        }
        cache.keyboard.add(Some(index), control_start, hits);
    }
    let from = app.hits.agent.history.len();
    if list.h >= 48.0 && app.agent.chat.scroll > list.h * 0.5 {
        let font = Font::ui(app.fonts.ui_small);
        let label = t!("agent-history-latest");
        let w = frame.measure(font, label) + 34.0;
        if list.w >= w + 8.0 {
            let button = Rect::new(list.x + (list.w - w) * 0.5, list.bottom() - 31.0, w, 25.0);
            crate::view::draw_card(frame, p, button, button.h * 0.5, p.popup_bg);
            let color = if button.contains(mouse.0, mouse.1) {
                p.accent
            } else {
                p.text
            };
            icons::chevron(
                frame,
                (button.x + 13.0, button.y + 12.5),
                7.0,
                Direction::Down,
                color,
                list,
            );
            frame.text(font, (button.x + 23.0, button.y + 16.5), label, color, list);
            app.hits.agent.history.push((button, HistoryAction::Latest));
        }
    }
    cache.keyboard.add(None, from, &app.hits.agent.history);
    app.request_agent_images(&visible_images);
    if let Some(text) = copied {
        app.finish_agent_copy(text);
    } else if app.agent.chat.layout.copy_pending.is_some()
        && !app.agent.chat.layout.bodies.waiting()
    {
        app.request_redraw();
    }
}

#[allow(clippy::too_many_arguments)]
fn code_header(
    frame: &mut Frame<'_>,
    p: &Palette,
    (bar, clip): (Rect, Rect),
    small: f32,
    label: &str,
    code: &Code,
    source: bool,
    log: Option<&logs::Record>,
    index: usize,
    hits: &mut Vec<(Rect, HistoryAction)>,
) {
    let x = bar.x;
    frame.rect_clipped(bar, 4.0, p.group_bg, clip);
    let copy = Rect::new(bar.right() - 26.0, bar.y, 24.0, CODE_BAR);
    let mut label_end = copy.x;
    if code.abbreviated || log.is_some() {
        let full = match log {
            Some(log) if log.object.is_none() => t!("agent-log-open-preview"),
            Some(log) if log.limited => t!("agent-log-open-retained"),
            _ => t!("agent-history-open-full"),
        };
        let full_width = frame.measure(Font::ui(small), full) + 12.0;
        let compact = bar.w < full_width + 78.0;
        let w = if compact { 24.0 } else { full_width };
        let open = Rect::new(copy.x - w, bar.y, w, CODE_BAR);
        label_end = open.x;
        if compact {
            icons::external(
                frame,
                (open.x + 12.0, open.y + CODE_BAR * 0.5),
                p.accent,
                clip,
            );
        } else {
            frame.text(
                Font::ui(small),
                (open.x + 6.0, bar.y + 15.0),
                full,
                p.accent,
                clip,
            );
        }
        hits.push((
            open.intersect(clip),
            if log.is_some() {
                HistoryAction::OpenLog(index)
            } else {
                HistoryAction::OpenCode {
                    row: index,
                    block: code.ordinal,
                    text: code.text.clone(),
                    language: code.language.clone(),
                }
            },
        ));
    }
    if source {
        icons::search(
            frame,
            (x + 10.0, bar.y + CODE_BAR * 0.5),
            0.68,
            p.text_muted,
            clip,
        );
    } else {
        icons::chevron(
            frame,
            (x + 10.0, bar.y + CODE_BAR * 0.5),
            6.0,
            if code.folded {
                Direction::Right
            } else {
                Direction::Down
            },
            p.text_muted,
            clip,
        );
        hits.push((
            Rect::new(x, bar.y, (label_end - x).max(0.0), CODE_BAR).intersect(clip),
            HistoryAction::ToggleCode(index, code.id),
        ));
    }
    let label = crate::view::ellipsize(frame, label, small, (label_end - x - 22.0).max(0.0));
    frame.text(
        Font::ui(small),
        (x + 19.0, bar.y + 15.0),
        &label,
        p.text_muted,
        clip,
    );
    icons::copy(frame, (copy.x + 12.0, copy.y + 11.5), p.text_muted, clip);
    hits.push((
        copy.intersect(clip),
        if log.is_some() {
            HistoryAction::CopyLog(index)
        } else {
            HistoryAction::Copy(code.ordinal, code.text.clone())
        },
    ));
}

fn tool_header(
    frame: &mut Frame<'_>,
    p: &Palette,
    (rect, clip): (Rect, Rect),
    small: f32,
    tool: &Activity,
    waiting: bool,
    exit: Option<&str>,
) {
    frame.rect_clipped(rect, 7.0, p.group_bg, clip);
    let (status, color) = if let Some(child) = &tool.history.delegated {
        let color = match child.status {
            delegation::Status::Running => p.accent,
            delegation::Status::Completed => p.git_added,
            delegation::Status::Failed => p.error,
            _ => p.text_muted,
        };
        if child.reused && child.status == delegation::Status::Completed {
            (t!("agent-delegation-reused-label"), p.accent)
        } else {
            (child.status.label(), color)
        }
    } else {
        match tool.status {
            ToolStatus::Running if waiting && tool.call.name == "request_user_input" => {
                (t!("agent-question-waiting"), p.warning)
            }
            ToolStatus::Running
                if waiting
                    && matches!(
                        tool.call.name.as_str(),
                        crate::app::agent::elicitation::FORM | crate::app::agent::elicitation::URL
                    ) =>
            {
                (t!("agent-question-waiting"), p.warning)
            }
            ToolStatus::Denied if tool.call.name == "request_user_input" => {
                (t!("agent-question-skipped"), p.text_muted)
            }
            ToolStatus::Running if waiting => (t!("agent-tool-waiting"), p.warning),
            ToolStatus::Running => (t!("agent-tool-running"), p.accent),
            ToolStatus::Done => (t!("agent-tool-done"), p.git_added),
            ToolStatus::Verified => (t!("agent-tool-verified"), p.accent),
            ToolStatus::Uncertain => (t!("agent-tool-uncertain"), p.warning),
            ToolStatus::Failed => (t!("agent-tool-failed"), p.error),
            ToolStatus::Denied => (t!("agent-tool-declined"), p.warning),
            ToolStatus::Blocked => (t!("agent-tool-blocked"), p.warning),
            ToolStatus::Interrupted => (t!("agent-tool-stopped"), p.text_muted),
        }
    };
    let cy = rect.y + HEADER / 2.0 + 1.0;
    let direction = if tool.expanded {
        Direction::Down
    } else {
        Direction::Right
    };
    icons::chevron(
        frame,
        (rect.x + 12.0, cy),
        7.0,
        direction,
        p.text_muted,
        clip,
    );
    let verb = match tool.call.name.as_str() {
        "read_file" => t!("agent-read"),
        "write_file" | "edit_file" | "apply_patch" => t!("agent-edit"),
        "list_files" => t!("agent-list"),
        "search_files" => t!("agent-search"),
        "inspect_symbol" => t!("agent-symbols"),
        "run_command" => t!("agent-run"),
        "update_plan" => t!("agent-plan-action"),
        "report_goal" => t!("agent-goal-result"),
        "collabAgentToolCall" | "subAgentActivity" => t!("agent-subagent"),
        delegation::SPAWN => t!("agent-subagent"),
        delegation::WAIT => t!("agent-delegation-wait"),
        delegation::LIST => t!("agent-delegation-list"),
        delegation::CANCEL => t!("agent-delegation-stop"),
        delegation::SEND => t!("agent-delegation-guidance"),
        "compact_context" => t!("agent-summary-tool"),
        "request_user_input" => t!("agent-question"),
        "web_search" => t!("agent-web-search"),
        "worktree_create" => t!("agent-worktree-action"),
        "worktree_archive" => t!("agent-worktree-archive"),
        "worktree_restore" => t!("agent-worktree-restore"),
        "handoff_local" => t!("agent-handoff-local"),
        "handoff_worktree" => t!("agent-handoff-worktree"),
        "worktree_apply" => t!("agent-worktree-apply"),
        "worktree_diff" => t!("agent-worktree-preview"),
        "code_review" => t!("agent-review-label"),
        "review_changes" => t!("agent-review-changes"),
        "mcp_login" => t!("agent-mcp-login-label"),
        "mcp_logout" => t!("agent-mcp-logout-label"),
        crate::app::agent::resources::LIST => t!("agent-mcp-resource-list"),
        crate::app::agent::resources::READ => t!("agent-mcp-resource-read"),
        crate::app::agent::resources::WATCH => t!("agent-mcp-resource-watch"),
        "permissions" => t!("agent-permissions-action"),
        _ => &tool.call.name,
    };
    let font = Font::ui(small);
    let with_exit;
    let status = if let Some(code) = exit {
        with_exit = format!("{status} · {}", t!("agent-exit-code", code = code));
        &with_exit
    } else {
        status
    };
    let sx = rect.right() - frame.measure(font, status) - PAD;
    frame.text(font, (sx, cy + small * 0.32), status, color, clip);
    let detail = tool
        .detail()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let name = if let Some(label) = &tool.history.mcp {
        label.heading()
    } else if let Some(child) = &tool.history.delegated {
        format!("{verb}  {}", child.name)
    } else {
        format!("{verb}  {detail}")
    };
    let title = crate::view::ellipsize(frame, &name, small, (sx - rect.x - 34.0).max(0.0));
    frame.text(
        font,
        (rect.x + 23.0, cy + small * 0.32),
        &title,
        p.text,
        clip,
    );
}
