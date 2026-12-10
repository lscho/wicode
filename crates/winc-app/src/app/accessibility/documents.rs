//! Text from the editor and diff viewer for assistive technologies.
use super::*;
use std::fmt::Write as _;
use winc_editor::diff_view::{DiffView, SideRow};

const MAX_TEXT_BYTES: usize = 32 * 1024;
const MAX_LINE_CHARS: usize = 1200;

impl App {
    pub(crate) fn capture_accessible_document(&mut self) {
        let area = self.layout.editor;
        if self.window.accessibility.frame.is_none() || area.h <= 1.0 || area.w <= 1.0 {
            return;
        }
        let Some(doc) = self.editor.active() else {
            return;
        };
        let pane = self.editor.panes.focused;
        let first = doc.scroll_line.max(0.0).floor() as usize;
        let height = self.visible_lines().saturating_add(1).min(200);
        let (value, can_scroll) = if let Some(diff) = &doc.diff {
            (diff_text(diff, first, height), true)
        } else if let Some(winc_editor::Reading::Ready(text)) = &doc.reading {
            let mut value = String::new();
            append(&mut value, text.chars().take(MAX_TEXT_BYTES));
            (value, false)
        } else if let Some(rope) = doc.text().rope() {
            let mut value = String::new();
            for line in doc
                .folds()
                .segments(first, height, rope.len_lines())
                .into_iter()
                .flatten()
            {
                if value.len() >= MAX_TEXT_BYTES {
                    break;
                }
                append(&mut value, rope.line(line).chars().take(MAX_LINE_CHARS));
                if !value.ends_with('\n') && value.len() < MAX_TEXT_BYTES {
                    value.push('\n');
                }
            }
            (value, true)
        } else {
            return;
        };
        let id = node_id(ROOT, ("editor-text", pane, doc.id));
        let frame = self.window.accessibility.frame.as_mut().unwrap();
        let mut node = frame.node(Role::MultilineTextInput, area, doc.name());
        node.set_read_only();
        node.set_value(value);
        node.add_action(Action::Focus);
        if can_scroll {
            node.add_action(Action::ScrollDown);
            node.add_action(Action::ScrollUp);
        }
        frame.add(ROOT, id, node, Some(Target::Document(pane, doc.id)));
        if self.focus == Focus::Editor {
            frame.focused_node = id;
        }
    }

    pub(super) fn accessible_document_action(&mut self, id: DocumentId, action: Action) {
        if self
            .editor
            .active()
            .is_none_or(|doc| doc.id != id || doc.agent_chat.is_some())
        {
            return;
        }
        match action {
            Action::Focus => self.set_focus(Focus::Editor),
            Action::ScrollUp | Action::ScrollDown => {
                let sign = if action == Action::ScrollUp {
                    1.0
                } else {
                    -1.0
                };
                self.scroll_editor_by_pixels(id, 0.0, sign * self.layout.editor.h);
            }
            _ => return,
        }
        self.request_redraw();
    }
}

fn append(target: &mut String, chars: impl Iterator<Item = char>) {
    for ch in chars {
        if target.len() + ch.len_utf8() > MAX_TEXT_BYTES {
            break;
        }
        target.push(ch);
    }
}

fn diff_text(diff: &DiffView, first: usize, height: usize) -> String {
    let mut text = String::new();
    let write = |text: &mut String, side: usize, row: usize| {
        let revision = if side == 0 { &diff.old } else { &diff.new };
        match diff.rows[side].get(row) {
            Some(SideRow::Line {
                line,
                hunk,
                part: 0,
            }) => {
                let number = line + 1;
                if hunk.is_some() {
                    let label = if side == 0 {
                        t!("agent-before")
                    } else {
                        t!("agent-after")
                    };
                    let _ = write!(text, "{label} {number}  ");
                } else {
                    let _ = write!(text, "{number}  ");
                }
                append(text, revision.text.line(*line).chars().take(MAX_LINE_CHARS));
                if !text.ends_with('\n') && text.len() < MAX_TEXT_BYTES {
                    text.push('\n');
                }
            }
            Some(SideRow::Fold { lines, .. }) => {
                let _ = writeln!(text, "{}", t!("agent-ax-diff-fold", count = lines.len()));
            }
            _ => {}
        }
    };
    if diff.is_unified() {
        for (side, row) in
            (first..first.saturating_add(height)).filter_map(|row| diff.unified_row(row))
        {
            if text.len() >= MAX_TEXT_BYTES {
                break;
            }
            write(&mut text, side, row);
        }
    } else {
        for (side, revision) in [&diff.old, &diff.new].into_iter().enumerate() {
            let _ = writeln!(text, "{}", revision.title);
            let from = diff.row_at(side, first as f64).max(0.0).floor() as usize;
            for row in from..from.saturating_add(height).min(diff.rows[side].len()) {
                if text.len() >= MAX_TEXT_BYTES {
                    break;
                }
                write(&mut text, side, row);
            }
        }
    }
    text
}
