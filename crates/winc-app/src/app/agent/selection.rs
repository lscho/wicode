use super::*;
use crate::app::{Drag, Focus};
use crate::layout::agent::{GAP, HistoryAction, PAD, TableKey, TextPoint, TextSelection, column};
use winc_keymap::{self as keymap, Action, Context, Lookup, Stroke};
use winit::event::KeyEvent;
use winit::keyboard::{Key, NamedKey};

impl App {
    pub(super) fn press_agent_table(&mut self, key: TableKey) {
        let Some(bar) = self.hits.agent.tables.iter().find(|b| b.key == key) else {
            return;
        };
        let max = bar.content - bar.track.w;
        let offset = self.agent.chat.layout.table_offset(key, max);
        let Some(thumb) = winc_layout::hscrollbar_thumb(bar.track, offset, bar.content) else {
            return;
        };
        let x = self.pointer.mouse.0;
        let grab = if (thumb.x..=thumb.right()).contains(&x) {
            x - thumb.x
        } else {
            thumb.w / 2.0
        };
        self.pointer.drag = Drag::AgentTable { key, grab };
        self.drag_agent_table(key, x, grab);
    }

    pub(in crate::app) fn drag_agent_table(&mut self, key: TableKey, x: f32, grab: f32) {
        let Some(bar) = self.hits.agent.tables.iter().find(|b| b.key == key) else {
            return;
        };
        let max = bar.content - bar.track.w;
        let offset = self.agent.chat.layout.table_offset(key, max);
        if let Some(thumb) = winc_layout::hscrollbar_thumb(bar.track, offset, bar.content) {
            let offset =
                winc_layout::scroll_for_thumb(bar.track.x, bar.track.w, thumb.w, x, grab, max);
            self.agent.chat.layout.set_table_offset(key, offset, max);
            self.request_redraw();
        }
    }

    pub(in crate::app) fn agent_shortcut(&self, stroke: Stroke, pending: Option<Stroke>) -> Lookup {
        keymap::lookup_allowed(
            &keymap::current(),
            stroke,
            pending,
            Context::Editor,
            |binding| match binding.action {
                Action::FindNext | Action::FindPrevious => self.agent.chat.layout.search.is_some(),
                Action::Copy | Action::Cut | Action::SelectAll => self.focus == Focus::AgentHistory,
                _ => false,
            },
        )
    }

    fn agent_text_at(&self, x: f32, y: f32, nearest: bool) -> Option<TextPoint> {
        let list = self.hits.agent.list;
        let chat = &self.agent.chat;
        let x = x - column(list).0 - PAD;
        let y = y - list.y - GAP + (chat.scroll_max - chat.scroll);
        chat.layout.text_point(x, y, nearest)
    }

    pub(in crate::app) fn press_agent_text(&mut self, x: f32, y: f32) {
        self.set_focus(Focus::AgentHistory);
        self.agent.chat.layout.keyboard.reset_focus();
        let point = self.agent_text_at(x, y, false);
        let layout = &mut self.agent.chat.layout;
        layout.copy_pending = None;
        layout.selection = point.map(|head| {
            let anchor = layout
                .selection
                .filter(|_| self.pointer.modifiers.shift_key())
                .map_or(head, |s| s.anchor);
            TextSelection { anchor, head }
        });
        if point.is_some() {
            self.pointer.drag = Drag::AgentText;
        }
        self.request_redraw();
    }

    pub(in crate::app) fn drag_agent_text(&mut self, x: f32, y: f32) {
        if self.focus != Focus::AgentHistory {
            return;
        }
        let list = self.hits.agent.list;
        let edge = y - y.clamp(list.y, list.bottom().max(list.y));
        if edge != 0.0 {
            let line = self.fonts.ui * 1.4;
            let delta = self.drag_scroll_lines(edge.abs() / line) * line;
            let chat = &mut self.agent.chat;
            chat.scroll = (chat.scroll - edge.signum() * delta).clamp(0.0, chat.scroll_max);
        }
        let y = y.clamp(list.y, (list.bottom() - 1.0).max(list.y));
        if let Some(head) = self.agent_text_at(x, y, true)
            && let Some(selection) = &mut self.agent.chat.layout.selection
        {
            selection.head = head;
        }
        self.request_redraw();
    }

    pub(in crate::app) fn copy_agent_selection(&mut self) {
        let chat = &mut self.agent.chat;
        if let Some(text) = chat.layout.begin_copy(chat.messages.len()) {
            self.finish_agent_copy(text);
        } else if chat.layout.copy_pending.is_some() {
            self.request_redraw();
        }
    }

    pub(crate) fn finish_agent_copy(&mut self, text: String) {
        if !text.is_empty() {
            self.set_clipboard(text, false);
            self.flash(t!("editor-selection-copied"));
        }
    }

    pub(in crate::app) fn select_agent_history(&mut self) {
        self.agent.chat.layout.copy_pending = None;
        if let Some(last) = self.agent.chat.messages.len().checked_sub(1) {
            self.agent.chat.layout.selection = Some(TextSelection {
                anchor: TextPoint {
                    row: 0,
                    block: 0,
                    offset: 0,
                },
                head: TextPoint {
                    row: last,
                    block: usize::MAX,
                    offset: usize::MAX,
                },
            });
            self.request_redraw();
        }
    }

    /// Agent 面板输入框的按键：`Enter` 提交问题，`Shift+Enter` 换行，`Esc` 关闭面板。
    pub(in crate::app) fn on_key_agent_input(&mut self, event: &KeyEvent, base: &str, cmd: bool) {
        let modifiers = self.pointer.modifiers;
        let shift = modifiers.shift_key();
        if modifiers.is_empty() && self.on_key_agent_skill(&event.logical_key) {
            return;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Tab)
                if !modifiers.control_key()
                    && !modifiers.super_key()
                    && !modifiers.alt_key()
                    && self.focus_agent_history(shift, false) =>
            {
                return;
            }
            Key::Named(NamedKey::F3) if self.agent.chat.layout.search.is_some() => {
                self.step_agent_match(shift);
                return;
            }
            Key::Named(NamedKey::Enter) if !shift && !cmd => {
                self.submit_agent();
                return;
            }
            Key::Named(NamedKey::Enter) => {
                self.edit_field(|field| field.insert("\n"));
                return;
            }
            Key::Named(NamedKey::Escape) => {
                // 有等待批准的调用时，Esc 先按「拒绝」处理。
                if self.agent.chat.approval.is_some() {
                    self.answer_agent_approval(false);
                    return;
                }
                // 再收起打开着的下拉，最后才关闭标签。
                if self.agent.menu.is_some() {
                    self.agent.menu = None;
                    self.request_redraw();
                } else if self.cancel_model_loading() {
                    return;
                } else if self.agent.chat.layout.search.take().is_some() {
                    self.request_redraw();
                } else if self.agent_editor_shown() {
                    self.set_focus(Focus::AgentHistory);
                    self.request_redraw();
                } else {
                    self.toggle_agent();
                }
                return;
            }
            _ => {}
        }
        self.on_key_field(event, base, cmd);
    }

    pub(in crate::app) fn focus_agent_history(&mut self, backwards: bool, resume: bool) -> bool {
        if !self.agent_tab_shown()
            || self.agent.menu.is_some()
            || self.hits.agent.list.h <= 0.0
            || self.agent.chat.messages.is_empty() && self.hits.agent.history.is_empty()
        {
            return false;
        }
        self.set_focus(Focus::AgentHistory);
        self.agent.chat.layout.keyboard.enter(backwards, resume);
        self.request_redraw();
        true
    }

    pub(in crate::app) fn on_key_agent_history(&mut self, key: &Key) {
        let modifiers = self.pointer.modifiers;
        let navigation = !modifiers.control_key() && !modifiers.alt_key() && !modifiers.super_key();
        match key {
            Key::Named(NamedKey::Escape) => {
                self.agent.chat.layout.selection = None;
                self.agent.chat.layout.copy_pending = None;
                self.agent.chat.layout.keyboard.reset_focus();
                self.set_focus(Focus::AgentInput);
                self.request_redraw();
            }
            Key::Named(NamedKey::F3) if self.agent.chat.layout.search.is_some() => {
                self.step_agent_match(modifiers.shift_key());
            }
            Key::Named(NamedKey::Tab) if navigation => {
                if !self.agent.chat.layout.keyboard.step(modifiers.shift_key()) {
                    self.set_focus(Focus::AgentInput);
                }
                self.request_redraw();
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) if navigation => {
                if let Some(at) = self.agent.chat.layout.keyboard.hit()
                    && !matches!(
                        self.hits.agent.history.get(at),
                        Some((_, HistoryAction::TableScroll(_)))
                    )
                {
                    self.activate_agent_history(at);
                }
            }
            Key::Named(key @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) if navigation => {
                self.move_agent_table_focus(*key == NamedKey::ArrowLeft);
            }
            Key::Named(
                key @ (NamedKey::PageUp
                | NamedKey::PageDown
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::Home
                | NamedKey::End),
            ) if navigation => {
                self.scroll_agent_history_key(*key);
            }
            _ => {}
        }
    }

    fn move_agent_table_focus(&mut self, left: bool) {
        let Some((_, HistoryAction::TableScroll(key))) = self
            .agent
            .chat
            .layout
            .keyboard
            .hit()
            .and_then(|at| self.hits.agent.history.get(at))
        else {
            return;
        };
        self.scroll_agent_table_key(*key, left);
    }

    pub(in crate::app) fn scroll_agent_table_key(&mut self, key: TableKey, left: bool) {
        let Some(bar) = self.hits.agent.tables.iter().find(|b| b.key == key) else {
            return;
        };
        let max = bar.content - bar.track.w;
        let layout = &mut self.agent.chat.layout;
        let step = self.fonts.ui * if left { -3.0 } else { 3.0 };
        layout.set_table_offset(key, layout.table_offset(key, max) + step, max);
        self.request_redraw();
    }

    pub(in crate::app) fn scroll_agent_history_key(&mut self, key: NamedKey) {
        let page = (self.hits.agent.list.h * 0.84).max(1.0);
        let line = self.fonts.ui * 1.6;
        let chat = &mut self.agent.chat;
        let old = chat.scroll;
        chat.scroll = match key {
            NamedKey::PageUp => old + page,
            NamedKey::PageDown => old - page,
            NamedKey::ArrowUp => old + line,
            NamedKey::ArrowDown => old - line,
            NamedKey::Home => chat.scroll_max,
            NamedKey::End => 0.0,
            _ => return,
        }
        .clamp(0.0, chat.scroll_max);
        match key {
            NamedKey::Home => chat.layout.keyboard.follow_page(false),
            NamedKey::End => chat.layout.keyboard.follow_page(true),
            NamedKey::PageUp | NamedKey::PageDown if old != chat.scroll => {
                chat.layout.keyboard.follow_page(chat.scroll > old);
            }
            _ => {}
        }
        self.request_redraw();
    }
}
