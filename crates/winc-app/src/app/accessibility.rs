//! Window-level accessibility support for the custom-drawn Agent interface.
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, Node, NodeId, Role,
    TreeId, TreeInfo, TreeUpdate,
};
use cpui_render::Rect;
use winc_editor::DocumentId;
use winc_editor::panes::PaneId;
use winc_i18n::t;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::NamedKey;
use winit::window::Window;

use super::agent::AgentMenuKind;
use super::input::context_menu::MenuTarget;
use super::{App, Focus, PopupRow, UserEvent};
use crate::layout::agent::HistoryAction;
use crate::winc::WindowProxy;

mod documents;
mod settings;
#[cfg(test)]
mod tests;

#[cfg(target_os = "macos")]
type Adapter = crate::macos::ChatAccessibility;
#[cfg(not(target_os = "macos"))]
type Adapter = accesskit_winit::Adapter;

pub(crate) const ROOT: NodeId = NodeId(0);
const INACTIVE: u8 = 0;
const INITIAL: u8 = 1;
const ACTIVE: u8 = 2;

#[derive(Clone)]
pub(crate) struct Handler {
    proxy: WindowProxy,
    state: Arc<AtomicU8>,
}

impl ActivationHandler for Handler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.state.store(INITIAL, Ordering::Relaxed);
        let _ = self.proxy.send_event(UserEvent::AccessibilityRefresh);
        None
    }
}

impl ActionHandler for Handler {
    fn do_action(&mut self, request: ActionRequest) {
        let _ = self
            .proxy
            .send_event(UserEvent::AccessibilityAction(request));
    }
}

#[cfg(not(target_os = "macos"))]
impl accesskit::DeactivationHandler for Handler {
    fn deactivate_accessibility(&mut self) {
        self.state.store(INACTIVE, Ordering::Relaxed);
        let _ = self.proxy.send_event(UserEvent::AccessibilityRefresh);
    }
}

#[derive(Clone)]
pub(crate) struct Chat {
    pane: PaneId,
    session: Arc<str>,
    approval: Option<u64>,
}

impl Chat {
    pub(crate) fn of(app: &App) -> Self {
        Self {
            pane: app.editor.panes.focused,
            session: Arc::from(app.agent.chat.session_id()),
            approval: app.hits.agent.approval_ticket,
        }
    }
}

#[derive(Clone)]
pub(crate) enum ChatAction {
    History {
        hit: usize,
        row: Option<usize>,
        action: HistoryAction,
        details_initially_open: Option<bool>,
    },
    Read,
    Scroll,
    Draft,
    Picker(AgentMenuKind),
    MenuRow(AgentMenuKind, usize),
    MenuScroll(AgentMenuKind),
    Send {
        stop: bool,
    },
}

#[derive(Clone)]
pub(crate) enum Target {
    Chat(Chat, ChatAction),
    Tab(PaneId, DocumentId),
    NewTab(PaneId),
    TabList(PaneId),
    TabMenu(PaneId, isize, String),
    Settings(settings::Control),
    Document(PaneId, DocumentId),
}

/// Namespace local keys by their parent. IDs remain stable through scrolling
/// and redraws, including when another pane shows the same conversation.
pub(crate) fn node_id(parent: NodeId, key: impl Hash) -> NodeId {
    let mut hash = DefaultHasher::new();
    (parent, key).hash(&mut hash);
    NodeId(hash.finish().max(1))
}

pub(crate) struct Frame {
    scale: f64,
    nodes: BTreeMap<NodeId, Node>,
    actions: BTreeMap<NodeId, Target>,
    pub(crate) focused_node: NodeId,
}

impl Frame {
    fn new(scale: f32, area: Rect, title: &str) -> Self {
        let mut frame = Self {
            scale: f64::from(scale),
            nodes: BTreeMap::new(),
            actions: BTreeMap::new(),
            focused_node: ROOT,
        };
        frame
            .nodes
            .insert(ROOT, frame.node(Role::Window, area, title));
        frame
    }

    pub(crate) fn node(&self, role: Role, area: Rect, title: impl Into<String>) -> Node {
        let mut node = Node::new(role);
        if role == Role::Label {
            node.set_value(title);
        } else {
            node.set_label(title);
        }
        let px = |value| f64::from(value) * self.scale;
        node.set_bounds(accesskit::Rect::new(
            px(area.x),
            px(area.y),
            px(area.right()),
            px(area.bottom()),
        ));
        node
    }

    pub(crate) fn add(&mut self, parent: NodeId, id: NodeId, node: Node, action: Option<Target>) {
        if self.nodes.insert(id, node).is_none() {
            self.nodes
                .get_mut(&parent)
                .expect("accessibility parent")
                .push_child(id);
        }
        if let Some(action) = action {
            self.actions.insert(id, action);
        }
    }

    fn finish(self) -> (TreeUpdate, BTreeMap<NodeId, Target>) {
        (
            TreeUpdate {
                nodes: self.nodes.into_iter().collect(),
                tree: Some(TreeInfo::new(ROOT)),
                tree_id: TreeId::ROOT,
                focus: self.focused_node,
            },
            self.actions,
        )
    }

    fn root_only(&mut self) {
        self.nodes.retain(|&id, _| id == ROOT);
        self.nodes.get_mut(&ROOT).unwrap().clear_children();
        self.actions.clear();
        self.focused_node = ROOT;
    }
}

#[derive(Default)]
pub(crate) struct Accessibility {
    // Drop the adapter before the window. On Windows it is attached to the HWND.
    adapter: Option<Adapter>,
    state: Arc<AtomicU8>,
    pub(crate) frame: Option<Frame>,
    last: Option<TreeUpdate>,
    actions: BTreeMap<NodeId, Target>,
}

impl Accessibility {
    pub(in crate::app) fn attach(
        &mut self,
        _event_loop: &ActiveEventLoop,
        window: &Window,
        proxy: WindowProxy,
    ) {
        let handler = Handler {
            proxy,
            state: Arc::clone(&self.state),
        };
        #[cfg(target_os = "macos")]
        {
            self.adapter = Adapter::new(window, handler);
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.adapter = Some(Adapter::with_direct_handlers(
                _event_loop,
                window,
                handler.clone(),
                handler.clone(),
                handler,
            ));
        }
    }

    pub(in crate::app) fn window_event(&mut self, _window: &Window, event: &WindowEvent) {
        if let Some(adapter) = &mut self.adapter {
            #[cfg(target_os = "macos")]
            if let WindowEvent::Focused(focused) = event {
                adapter.focus_changed(*focused);
            }
            #[cfg(not(target_os = "macos"))]
            adapter.process_event(_window, event);
        }
    }

    pub(in crate::app) fn publish(&mut self, clear: bool) {
        let Some(mut frame) = self.frame.take() else {
            return;
        };
        if clear {
            frame.root_only();
        }
        let (tree, actions) = frame.finish();
        self.actions = actions;
        let previous =
            self.state
                .compare_exchange(INITIAL, ACTIVE, Ordering::Relaxed, Ordering::Relaxed);
        if previous.is_err() && self.last.as_ref() == Some(&tree) {
            return;
        }
        if let Some(adapter) = &mut self.adapter {
            let update = || tree.clone();
            #[cfg(target_os = "macos")]
            adapter.update(tree.focus != ROOT, update);
            #[cfg(not(target_os = "macos"))]
            adapter.update_if_active(update);
        }
        self.last = Some(tree);
    }
}

impl App {
    pub(crate) fn begin_accessibility_frame(&mut self, scale: f32) {
        let state = &mut self.window.accessibility;
        state.frame = (state.state.load(Ordering::Relaxed) != INACTIVE).then(|| {
            let title = self
                .editor
                .workspace
                .as_ref()
                .map_or(crate::layout::PRODUCT_NAME, |workspace| {
                    workspace.name.as_str()
                });
            Frame::new(scale, self.layout.window, title)
        });
    }

    pub(crate) fn capture_accessible_tabs(&mut self) {
        if self.window.accessibility.frame.is_none() || !self.agent_enabled() {
            return;
        }
        let pane = self.editor.panes.focused;
        let group = node_id(ROOT, ("tabs", pane));
        let frame = self.window.accessibility.frame.as_mut().unwrap();
        frame.add(
            ROOT,
            group,
            frame.node(Role::TabList, self.layout.tabs, t!("agent-ax-tabs")),
            None,
        );
        for hit in &self.hits.tabs {
            let Some(doc) = self.editor.documents.get(hit.index) else {
                continue;
            };
            let area = hit.tab.intersect(self.tabs.view);
            if area.h <= 1.0 || area.w <= 1.0 {
                continue;
            }
            let mut node = frame.node(Role::Tab, area, doc.name());
            node.set_selected(self.editor.active == Some(hit.index));
            node.add_action(Action::Click);
            frame.add(
                group,
                node_id(group, doc.id),
                node,
                Some(Target::Tab(pane, doc.id)),
            );
        }
        if self.tabs.new_tab.w > 1.0 {
            let mut node = frame.node(Role::Button, self.tabs.new_tab, t!("agent-ax-new-tab"));
            node.add_action(Action::Click);
            frame.add(
                group,
                node_id(group, "new"),
                node,
                Some(Target::NewTab(pane)),
            );
        }
        if let Some(area) = self.tabs.list {
            let mut node = frame.node(Role::Button, area, t!("agent-ax-tab-list"));
            node.add_action(Action::Click);
            frame.add(
                group,
                node_id(group, "list"),
                node,
                Some(Target::TabList(pane)),
            );
        }
    }

    pub(in crate::app) fn accessibility_blocked(&self) -> bool {
        self.overlays.alert.is_some()
            || (self.popup().is_some() && !self.settings.open && !self.accessible_tab_menu_open())
            || self.overlays.picker.open
            || self.overlays.form_dialog.is_some()
            || (self.git.panel.full && self.git_panel_shown())
    }

    fn accessible_tab_menu_open(&self) -> bool {
        self.popup().is_some()
            && self
                .overlays
                .context_menu
                .as_ref()
                .is_some_and(|menu| matches!(menu.target, MenuTarget::NewTab | MenuTarget::TabList))
    }

    pub(crate) fn capture_accessible_menu(&mut self) {
        let settings = self.settings.open;
        if self.popup().is_none() || !settings && !self.accessible_tab_menu_open() {
            return;
        }
        let Some(mut frame) = self.window.accessibility.frame.take() else {
            return;
        };
        let list = &self.popup().unwrap().levels[0];
        frame.root_only();
        let pane = self.editor.panes.focused;
        let menu = node_id(ROOT, ("menu", pane, settings));
        let title = if settings {
            self.settings.selected.label()
        } else {
            t!("agent-ax-tabs")
        };
        let mut group = frame.node(Role::Menu, list.rect, title);
        group.add_action(Action::Focus);
        frame.add(ROOT, menu, group, None);
        frame.focused_node = menu;
        for (index, (row, area)) in list.rows.iter().zip(&list.row_rects).enumerate() {
            let PopupRow::Item {
                label,
                enabled,
                tag,
                ..
            } = row
            else {
                continue;
            };
            let area = area.intersect(list.rect);
            if area.h <= 1.0 {
                continue;
            }
            let node = node_id(menu, (&label.title, tag));
            let mut item = frame.node(Role::MenuItem, area, label.title.as_str());
            let target = if *enabled {
                item.add_action(Action::Click);
                if settings {
                    self.overlays.context_menu.as_ref().map(|menu| {
                        Target::Settings(settings::Control::Choice(
                            menu.target.clone(),
                            *tag,
                            label.title.clone(),
                        ))
                    })
                } else {
                    Some(Target::TabMenu(pane, *tag, label.title.clone()))
                }
            } else {
                item.set_disabled();
                None
            };
            frame.add(menu, node, item, target);
            if list.hover == Some(index) {
                frame.focused_node = node;
            }
        }
        self.window.accessibility.frame = Some(frame);
    }

    pub(in crate::app) fn accessibility_action(&mut self, request: ActionRequest) {
        if self.accessibility_blocked() || request.target_tree != TreeId::ROOT {
            return;
        }
        let Some(target) = self
            .window
            .accessibility
            .actions
            .get(&request.target_node)
            .cloned()
        else {
            return;
        };
        if let Target::Settings(control) = target {
            self.accessible_setting_action(control, request);
            return;
        }
        if self.settings.open {
            return;
        }
        if let Target::TabMenu(pane, tag, ref label) = target {
            if request.action == Action::Click
                && self.editor.panes.focused == pane
                && self.accessible_tab_menu_open()
                && self.popup().is_some_and(|popup| {
                    popup.levels[0].rows.iter().any(|row| {
                        matches!(row,
                        PopupRow::Item { tag: current, label: item, enabled: true, .. }
                            if *current == tag && item.title == *label)
                    })
                })
            {
                self.choose_popup(tag);
            }
            return;
        }
        if self.popup().is_some() {
            return;
        }
        let pane = match &target {
            Target::Chat(chat, _) => chat.pane,
            Target::Tab(pane, _)
            | Target::NewTab(pane)
            | Target::TabList(pane)
            | Target::Document(pane, _) => *pane,
            Target::TabMenu(..) | Target::Settings(_) => return,
        };
        if !self.editor.panes.tree.panes().contains(&pane) {
            return;
        }
        self.focus_pane(pane);
        match (target, request.action) {
            (Target::Tab(_, doc), Action::Click) => {
                if self.editor.tabs().iter().any(|tab| tab.id == doc)
                    && let Some(index) = self.editor.index_of(doc)
                {
                    self.activate_tab(index);
                }
            }
            (Target::NewTab(_), Action::Click) => self.press_new_tab(),
            (Target::TabList(_), Action::Click) => self.open_tab_list_menu(),
            (Target::Document(_, doc), action) => self.accessible_document_action(doc, action),
            (Target::Chat(chat, action), _)
                if self.agent_tab_shown()
                    && self.agent_hits_current()
                    && chat.session.as_ref() == self.agent.chat.session_id()
                    && chat.approval == self.hits.agent.approval_ticket =>
            {
                self.accessible_chat_action(action, request);
            }
            _ => {}
        }
    }

    fn accessible_chat_action(&mut self, target: ChatAction, request: ActionRequest) {
        match (target, request.action) {
            (
                ChatAction::History {
                    hit,
                    row,
                    action: expected,
                    details_initially_open,
                },
                Action::Click
                | Action::Focus
                | Action::Increment
                | Action::Decrement
                | Action::Expand
                | Action::Collapse,
            ) => {
                let requested_open = match request.action {
                    Action::Expand => Some(true),
                    Action::Collapse => Some(false),
                    _ => None,
                };
                if self.agent.menu.is_none()
                    && self
                        .hits
                        .agent
                        .history
                        .get(hit)
                        .is_some_and(|(_, a)| *a == expected)
                {
                    if let Some(open) = requested_open
                        && self.accessible_disclosure_open(&expected, details_initially_open)
                            != Some(!open)
                    {
                        return;
                    }
                    self.set_focus(Focus::AgentHistory);
                    self.agent.chat.layout.keyboard.focus(row, expected.clone());
                    match (&expected, request.action) {
                        (
                            HistoryAction::TableScroll(key),
                            Action::Increment | Action::Decrement,
                        ) => {
                            self.scroll_agent_table_key(*key, request.action == Action::Decrement);
                        }
                        (HistoryAction::TableScroll(_), _) => {}
                        (_, Action::Click | Action::Expand | Action::Collapse) => {
                            self.activate_agent_history(hit);
                        }
                        _ => {}
                    }
                }
            }
            (ChatAction::Read, Action::Focus) => {
                self.set_focus(Focus::AgentHistory);
                self.agent.chat.layout.keyboard.reset_focus();
            }
            (ChatAction::Scroll, Action::Increment | Action::ScrollDown) => {
                self.focus_agent_history(false, true);
                self.scroll_agent_history_key(NamedKey::PageDown);
            }
            (ChatAction::Scroll, Action::Decrement | Action::ScrollUp) => {
                self.focus_agent_history(true, true);
                self.scroll_agent_history_key(NamedKey::PageUp);
            }
            (ChatAction::Scroll, Action::SetValue) => {
                if let Some(ActionData::NumericValue(value)) = request.data.filter(
                    |data| matches!(data, ActionData::NumericValue(number) if number.is_finite()),
                ) {
                    let chat = &mut self.agent.chat;
                    chat.scroll = (chat.scroll_max - value as f32).clamp(0.0, chat.scroll_max);
                }
            }
            (ChatAction::Picker(kind), Action::Click | Action::Expand | Action::Collapse) => {
                let open = self.agent.menu.is_some_and(|menu| menu.kind == kind);
                if self
                    .hits
                    .agent
                    .pickers
                    .iter()
                    .any(|(_, picker)| *picker == kind)
                    && (request.action == Action::Click
                        || request.action == Action::Expand && !open
                        || request.action == Action::Collapse && open)
                {
                    self.toggle_agent_menu(kind);
                }
            }
            (ChatAction::MenuRow(kind, index), Action::Click) => {
                if self.agent.menu.is_some_and(|menu| menu.kind == kind)
                    && self
                        .hits
                        .agent
                        .menu
                        .iter()
                        .any(|(_, row)| *row == (kind, index))
                {
                    self.choose_agent_menu_row(kind, index);
                }
            }
            (ChatAction::MenuScroll(kind), Action::ScrollUp | Action::ScrollDown) => {
                if self.agent.menu.is_some_and(|menu| menu.kind == kind) {
                    let count = self.hits.agent.menu.len().max(1);
                    self.agent.menu_scroll = if request.action == Action::ScrollUp {
                        self.agent.menu_scroll.saturating_sub(count)
                    } else {
                        self.agent
                            .menu_scroll
                            .saturating_add(count)
                            .min(self.hits.agent.menu_scroll_max)
                    };
                }
            }
            (ChatAction::Draft, Action::Focus | Action::SetValue) => {
                self.set_focus(Focus::AgentInput);
                if let Some(ActionData::Value(text)) =
                    request.data.filter(|_| request.action == Action::SetValue)
                {
                    self.edit_field(|input| {
                        if input.text() == text.as_ref() {
                            return false;
                        }
                        input.set_text(&text);
                        true
                    });
                }
            }
            (ChatAction::Send { stop }, Action::Click) if stop == self.agent_send_stops_turn() => {
                if stop {
                    self.stop_agent();
                } else {
                    self.submit_agent();
                }
            }
            _ => return,
        }
        self.request_redraw();
    }

    fn accessible_disclosure_open(
        &self,
        action: &HistoryAction,
        details_initially_open: Option<bool>,
    ) -> Option<bool> {
        let chat = &self.agent.chat;
        match *action {
            HistoryAction::Toggle(row) | HistoryAction::ToggleGroup(row) => {
                let super::agent::Role::Tool(tool) = &chat.messages.get(row)?.role else {
                    return None;
                };
                if matches!(action, HistoryAction::ToggleGroup(_)) {
                    tool.history
                        .group_open
                        .or_else(|| chat.layout.groups.at(row).map(|group| group.open))
                } else {
                    Some(tool.expanded)
                }
            }
            HistoryAction::ToggleCode(row, block) => Some(
                !chat
                    .folded_code
                    .get(&row)
                    .is_some_and(|folds| folds.contains(&block)),
            ),
            HistoryAction::ToggleDetails(row, block, _) => Some(
                details_initially_open?
                    != chat
                        .toggled_details
                        .get(&row)
                        .is_some_and(|folds| folds.contains(&block)),
            ),
            _ => None,
        }
    }
}
