//! Describe the visible transcript using the same layout and controls as keyboard input.
use std::collections::BTreeMap;
use std::mem::discriminant;

use accesskit::{Action, NodeId, Role};
use winc_typeset::Item;

use super::history::groups;
use super::*;
use crate::app::accessibility::{Chat, ChatAction, Frame, ROOT, Target, node_id};
use crate::app::agent::{Role as MessageRole, ToolStatus};
use crate::layout::agent::{Section, column};

pub(super) fn capture(app: &mut App, body: Rect, tab: bool) {
    let Some(mut frame) = app.window.accessibility.frame.take() else {
        return;
    };
    let chat = Chat::of(app);
    let pane = app.editor.panes.focused;
    let current = &app.agent.chat;
    let id = node_id(ROOT, ("chat", pane, current.session_id(), tab));
    frame.add(
        ROOT,
        id,
        frame.node(Role::Group, body, app.agent_title()),
        None,
    );
    let mut hits = BTreeMap::<Option<usize>, Vec<usize>>::new();
    for (hit, row) in current.layout.keyboard.controls() {
        hits.entry(row).or_default().push(hit);
    }
    let list = app.hits.agent.list;
    let history = node_id(id, "history");
    let sender = |action| Some(Target::Chat(chat.clone(), action));
    if let Some(approval) = &current.approval {
        let mut node = frame.node(Role::Group, body, t!("agent-ax-approval"));
        node.set_description(format!("{}\n{}", approval.title, bounded(&approval.detail)));
        frame.add(id, history, node, None);
    } else {
        let mut node = frame.node(Role::Group, list, t!("agent-chat-history"));
        node.add_action(Action::Focus);
        if app.focus == Focus::AgentHistory {
            frame.focused_node = history;
        }
        frame.add(id, history, node, sender(ChatAction::Read));
        transcript(&mut frame, app, &chat, history, &mut hits);
    }
    for hit in hits.remove(&None).unwrap_or_default() {
        control(&mut frame, app, &chat, history, None, hit);
    }

    let form = current
        .approval
        .as_ref()
        .and_then(|a| a.elicitation.as_ref())
        .is_some_and(crate::app::agent::elicitation::Request::takes_text);
    if (current.approval.is_none() || form) && app.hits.agent.field.h > 1.0 {
        let label = if form {
            t!("agent-form-placeholder")
        } else {
            t!("agent-ax-draft")
        };
        let mut node = frame.node(Role::MultilineTextInput, app.hits.agent.field, label);
        node.set_value(current.input.text());
        node.add_action(Action::Focus);
        node.add_action(Action::SetValue);
        let input = node_id(id, "draft");
        frame.add(id, input, node, sender(ChatAction::Draft));
        if app.focus == Focus::AgentInput {
            frame.focused_node = input;
        }
    }
    if current.approval.is_none() && app.hits.agent.send.w > 1.0 {
        let stop = app.agent_send_stops_turn();
        let label = if stop {
            t!("agent-ax-stop")
        } else {
            t!("agent-ax-send")
        };
        let mut node = frame.node(Role::Button, app.hits.agent.send, label);
        if stop
            || !current.draft_images.is_empty()
            || !current.input.text().trim().is_empty()
            || current.diff_comment_count() != 0
        {
            node.add_action(Action::Click);
            frame.add(
                id,
                node_id(id, ("send", stop)),
                node,
                sender(ChatAction::Send { stop }),
            );
        } else {
            node.set_disabled();
            frame.add(id, node_id(id, ("send", stop)), node, None);
        }
    }
    if current.approval.is_none() {
        composer_controls(&mut frame, app, &chat, id);
    }
    app.window.accessibility.frame = Some(frame);
}

fn composer_controls(frame: &mut Frame, app: &App, chat: &Chat, parent: NodeId) {
    use crate::layout::Setting;
    let permission = app.agent_permission().ok();
    let current = app.agent.menu.map(|menu| menu.kind);
    for &(area, kind) in &app.hits.agent.pickers {
        let (title, value) = match kind {
            AgentMenuKind::ApprovalModes => (
                t!("agent-permissions-action"),
                permission.map(AgentPermission::label),
            ),
            AgentMenuKind::Model => (Setting::AiModelPick.label(), app.agent_model()),
            AgentMenuKind::Context => (t!("agent-context"), None),
            AgentMenuKind::Thinking => (
                Setting::AiThinking.label(),
                Some(app.agent_thinking().label()),
            ),
            AgentMenuKind::Actions => (t!("agent-actions"), None),
            _ => continue,
        };
        if area.w <= 1.0 {
            continue;
        }
        let mut node = frame.node(Role::Button, area, title);
        if let Some(value) = value {
            node.set_value(value);
        }
        if kind == AgentMenuKind::Context {
            let usage = app.agent_context();
            node.set_value(format!("{}%", context_percent(usage)));
            if current == Some(kind) {
                node.set_description(
                    context::rows(app, usage)
                        .into_iter()
                        .map(|(label, value)| format!("{label} {value}"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
        }
        node.set_expanded(current == Some(kind));
        node.add_action(Action::Click);
        node.add_action(Action::Expand);
        node.add_action(Action::Collapse);
        frame.add(
            parent,
            node_id(parent, ("picker", discriminant(&kind))),
            node,
            Some(Target::Chat(chat.clone(), ChatAction::Picker(kind))),
        );
    }
    let (Some(kind), Some(area)) = (current, app.hits.agent.popup) else {
        return;
    };
    let mut description = None;
    let (label, choices, active) = match kind {
        AgentMenuKind::ApprovalModes | AgentMenuKind::Permissions => {
            let profiles: &[AgentPermission] = if kind == AgentMenuKind::ApprovalModes {
                &AgentPermission::MODES
            } else {
                &AgentPermission::ALL
            };
            description = Some(profiles);
            (
                t!("agent-permissions-action"),
                profiles.iter().map(|p| p.label().to_owned()).collect(),
                profiles
                    .iter()
                    .position(|profile| Some(*profile) == permission),
            )
        }
        AgentMenuKind::Model => {
            let models = app.agent_models();
            let selected = models
                .iter()
                .position(|model| Some(model.as_str()) == app.agent_model());
            (Setting::AiModelPick.label(), models, selected)
        }
        AgentMenuKind::Thinking => {
            let levels = app.agent_thinking_choices();
            let selected = levels
                .iter()
                .position(|level| level == &app.agent_thinking());
            (
                Setting::AiThinking.label(),
                levels
                    .iter()
                    .map(|level| level.label().to_owned())
                    .collect(),
                selected,
            )
        }
        AgentMenuKind::Actions => (
            t!("agent-actions"),
            app.agent_actions()
                .into_iter()
                .map(|(_, title)| title)
                .collect(),
            None,
        ),
        AgentMenuKind::Skill => (
            t!("agent-ax-skills"),
            app.agent_skill_choices()
                .into_iter()
                .map(|(title, _)| title)
                .collect(),
            Some(app.agent.skill_cursor),
        ),
        AgentMenuKind::Sessions => (
            t!("agent-ax-tabs"),
            app.agent_chat_choices(),
            app.selected_chat_row(),
        ),
        AgentMenuKind::DiffComments => (t!("agent-diff-comment"), app.diff_comment_choices(), None),
        AgentMenuKind::Subagents => (
            t!("agent-delegation-list"),
            app.agent_child_choices()
                .into_iter()
                .map(|(title, _)| title)
                .collect(),
            None,
        ),
        _ => return,
    };
    let group = node_id(parent, ("menu", discriminant(&kind)));
    let mut menu = frame.node(Role::Menu, area, label);
    if app.hits.agent.menu_scroll_max > 0 {
        menu.add_action(Action::ScrollDown);
        menu.add_action(Action::ScrollUp);
    }
    frame.add(
        parent,
        group,
        menu,
        Some(Target::Chat(chat.clone(), ChatAction::MenuScroll(kind))),
    );
    if matches!(app.focus, Focus::AgentInput | Focus::AgentHistory) && kind != AgentMenuKind::Skill
    {
        frame.focused_node = group;
    }
    for &(area, (row_kind, index)) in &app.hits.agent.menu {
        if row_kind != kind {
            continue;
        }
        let Some(label) = choices.get(index) else {
            continue;
        };
        let mut item = frame.node(Role::MenuItem, area, label.as_str());
        item.add_action(Action::Click);
        item.set_selected(active == Some(index));
        if let Some(profiles) = description {
            item.set_description(profiles[index].description());
        }
        frame.add(
            group,
            node_id(group, (index, label)),
            item,
            Some(Target::Chat(chat.clone(), ChatAction::MenuRow(kind, index))),
        );
    }
}

fn transcript(
    frame: &mut Frame,
    app: &App,
    chat: &Chat,
    parent: NodeId,
    hits: &mut BTreeMap<Option<usize>, Vec<usize>>,
) {
    let current = &app.agent.chat;
    let cache = &current.layout;
    let list = app.hits.agent.list;
    let (x, width) = column(list);
    let top = current.scroll_max - current.scroll;
    for (&i, row) in &cache.rows {
        let y = list.y + crate::layout::agent::GAP + cache.offsets[i] - top;
        let area = Rect::new(x, y, width, row.height).intersect(list);
        if area.h <= 1.0 {
            continue;
        }
        let message = &current.messages[i];
        let role = match &message.role {
            MessageRole::User | MessageRole::UserWithImages(_) => t!("agent-role-user"),
            MessageRole::Assistant => "WiCode Agent",
            MessageRole::Review(_) => t!("agent-review-label"),
            MessageRole::Partial => t!("agent-partial-reply"),
            MessageRole::Notice => t!("agent-event-notice"),
            MessageRole::Tool(_) => "",
        };
        let id = node_id(
            parent,
            (
                i,
                match &message.role {
                    MessageRole::Tool(tool) => tool.call.id.as_str(),
                    _ => role,
                },
            ),
        );
        frame.add(parent, id, frame.node(Role::Group, area, role), None);
        let content = Rect::new(x + row.inset, y, width - row.inset, row.height).intersect(list);
        let mut controls = hits
            .remove(&Some(i))
            .unwrap_or_default()
            .into_iter()
            .peekable();
        for (block, section) in row.sections.iter().enumerate() {
            let section_top = y + section.y;
            let Some((text, bounds)) = visible_text(section, section_top, content) else {
                continue;
            };
            while controls
                .peek()
                .is_some_and(|&hit| app.hits.agent.history[hit].0.y <= bounds.y)
            {
                control(frame, app, chat, id, Some(i), controls.next().unwrap());
            }
            frame.add(
                id,
                node_id(id, ("text", block)),
                frame.node(Role::Label, bounds, text),
                None,
            );
        }
        for hit in controls {
            control(frame, app, chat, id, Some(i), hit);
        }
    }
    if let Some(area) = app.hits.agent.waiting
        && let Some(status) = app.agent.chat.waiting_status()
    {
        // Announce new stages, not each timer tick.
        let mut node = frame.node(Role::Status, area, status.message);
        node.set_live(accesskit::Live::Polite);
        frame.add(parent, node_id(parent, "waiting"), node, None);
    }
    if current.scroll_max > 0.0 {
        let bar = Rect::new(list.right() - 6.0, list.y, 6.0, list.h);
        let mut node = frame.node(Role::ScrollBar, bar, t!("agent-ax-scroll"));
        node.set_orientation(accesskit::Orientation::Vertical);
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(f64::from(current.scroll_max));
        node.set_numeric_value(f64::from(top));
        for action in [Action::Increment, Action::Decrement, Action::SetValue] {
            node.add_action(action);
        }
        frame.add(
            parent,
            node_id(parent, "scrollbar"),
            node,
            Some(Target::Chat(chat.clone(), ChatAction::Scroll)),
        );
    }
}

fn visible_text(section: &Section, y: f32, clip: Rect) -> Option<(String, Rect)> {
    let (mut from, mut to) = (usize::MAX, 0);
    let (mut first, mut last) = (clip.bottom(), clip.y);
    for item in &section.items {
        let Item::Text {
            span: Some(span), ..
        } = item
        else {
            continue;
        };
        let (top, bottom) = item.span_y();
        let (top, bottom) = (y + top, y + bottom);
        if bottom > clip.y && top < clip.bottom() {
            from = from.min(span.start);
            to = to.max(span.start + span.advances.len());
            first = first.min(top);
            last = last.max(bottom);
        }
    }
    if from >= to {
        return None;
    }
    let text = section
        .text
        .chars()
        .skip(from)
        .take((to - from).min(8192))
        .collect::<String>();
    let bounds = Rect::new(clip.x, first, clip.w, last - first).intersect(clip);
    (!text.trim().is_empty()).then_some((text, bounds))
}

fn control(
    frame: &mut Frame,
    app: &App,
    chat: &Chat,
    parent: NodeId,
    row: Option<usize>,
    hit: usize,
) {
    let (area, action) = &app.hits.agent.history[hit];
    let layout = &app.agent.chat.layout;
    let sections = row
        .and_then(|i| layout.rows.get(&i))
        .map_or(&[][..], |row| &row.sections);
    let (label, expanded) = control_label(app, action, sections);
    let Some(mut label) = label else {
        return;
    };
    let role = if expanded.is_some() {
        Role::DisclosureTriangle
    } else {
        match action {
            HistoryAction::Link(_) => Role::Link,
            HistoryAction::TableScroll(_) => Role::ScrollBar,
            _ => Role::Button,
        }
    };
    if cfg!(any(target_os = "macos", target_os = "linux"))
        && let Some(open) = expanded
    {
        // AppKit and AT-SPI map disclosures to buttons. Include the state in their titles.
        label.push_str(", ");
        label.push_str(if open {
            t!("agent-ax-open")
        } else {
            t!("agent-ax-closed")
        });
    }
    let mut node = frame.node(role, *area, label);
    if let Some(open) = expanded {
        node.set_expanded(open);
        node.add_action(if open {
            Action::Collapse
        } else {
            Action::Expand
        });
        #[cfg(target_os = "linux")]
        node.set_toggled(if open {
            accesskit::Toggled::True
        } else {
            accesskit::Toggled::False
        });
    }
    node.add_action(Action::Focus);
    if let HistoryAction::TableScroll(key) = *action {
        if let Some(bar) = app.hits.agent.tables.iter().find(|bar| bar.key == key) {
            let max = bar.content - bar.track.w;
            node.set_orientation(accesskit::Orientation::Horizontal);
            node.set_min_numeric_value(0.0);
            node.set_max_numeric_value(f64::from(max));
            node.set_numeric_value(f64::from(layout.table_offset(key, max)));
            node.add_action(Action::Increment);
            node.add_action(Action::Decrement);
        }
    } else {
        node.add_action(Action::Click);
    }
    let kind = discriminant(action);
    let node_id = match action {
        HistoryAction::Copy(block, _)
        | HistoryAction::OpenCode { block, .. }
        | HistoryAction::ToggleDetails(_, block, _) => node_id(parent, (kind, block)),
        // Avoid reusing an approval button ID for a new, unrelated request.
        HistoryAction::Approval(_)
        | HistoryAction::Review
        | HistoryAction::FormBack
        | HistoryAction::FormOptions
        | HistoryAction::ElicitationCancel => {
            node_id(parent, (action, app.hits.agent.approval_ticket))
        }
        _ => node_id(parent, action),
    };
    frame.add(
        parent,
        node_id,
        node,
        Some(Target::Chat(
            chat.clone(),
            ChatAction::History {
                hit,
                row,
                action: action.clone(),
                details_initially_open: match *action {
                    HistoryAction::ToggleDetails(row, block, open) => Some(
                        open != app
                            .agent
                            .chat
                            .toggled_details
                            .get(&row)
                            .is_some_and(|folds| folds.contains(&block)),
                    ),
                    _ => None,
                },
            },
        )),
    );
    if app.focus == Focus::AgentHistory && layout.keyboard.hit() == Some(hit) {
        frame.focused_node = node_id;
    }
}

fn control_label(
    app: &App,
    action: &HistoryAction,
    sections: &[Section],
) -> (Option<String>, Option<bool>) {
    let chat = &app.agent.chat;
    use HistoryAction::*;
    match action {
        ToggleGroup(i) => chat.layout.groups.at(*i).map_or((None, None), |group| {
            (Some(groups::title(group)), Some(group.open))
        }),
        Toggle(i) => {
            let Some(message) = chat.messages.get(*i) else {
                return (None, None);
            };
            let MessageRole::Tool(tool) = &message.role else {
                return (None, None);
            };
            let status = match tool.status {
                ToolStatus::Running => t!("agent-tool-running"),
                ToolStatus::Done => t!("agent-tool-done"),
                ToolStatus::Verified => t!("agent-tool-verified"),
                ToolStatus::Uncertain => t!("agent-tool-uncertain"),
                ToolStatus::Failed if tool.unread_after_listing(&message.text).is_some() => {
                    t!("agent-tool-partial")
                }
                ToolStatus::Failed => t!("agent-tool-failed"),
                ToolStatus::Denied => t!("agent-tool-declined"),
                ToolStatus::Blocked => t!("agent-tool-blocked"),
                ToolStatus::Interrupted => t!("agent-tool-stopped"),
            };
            let detail = bounded(&tool.detail());
            let heading = tool.tool_heading();
            (
                Some(format!("{heading} {detail}. {status}")),
                Some(tool.expanded),
            )
        }
        ToggleCode(_, block) => {
            let code = sections
                .iter()
                .flat_map(|section| &section.codes)
                .find(|(_, code)| code.id == *block);
            code.map_or((None, None), |(_, code)| {
                let label = if code.language.is_empty() {
                    t!("agent-code").to_owned()
                } else {
                    format!("{} · {}", t!("agent-code"), code.language)
                };
                (Some(label), Some(!code.folded))
            })
        }
        ToggleDetails(_, id, open) => {
            let name = sections.iter().find_map(|section| {
                let labels = section.items.iter().filter_map(|item| match item {
                    Item::Link { url, text, .. } if url.starts_with(winc_typeset::DETAILS) => {
                        Some(text)
                    }
                    _ => None,
                });
                section
                    .details
                    .iter()
                    .zip(labels)
                    .find_map(|(&(current, _), name)| {
                        (current == *id).then_some(name.as_deref()).flatten()
                    })
            });
            (
                Some(name.unwrap_or(t!("agent-review-full")).to_owned()),
                Some(*open),
            )
        }
        Link(url) | ReviewControl(url) => {
            let label = sections
                .iter()
                .flat_map(|section| &section.items)
                .find_map(|item| {
                    if let Item::Link {
                        url: href,
                        text: Some(text),
                        ..
                    } = item
                        && href == url
                        && !text.is_empty()
                    {
                        return Some(bounded(text));
                    }
                    None
                });
            (label.or_else(|| action.tooltip(app)), None)
        }
        Copy(..) => (Some(t!("agent-ax-copy-code").to_owned()), None),
        CopyMessage(_) => (Some(t!("agent-ax-copy-message").to_owned()), None),
        _ => (action.tooltip(app), None),
    }
}

fn bounded(text: &str) -> String {
    text.chars().take(300).collect()
}
