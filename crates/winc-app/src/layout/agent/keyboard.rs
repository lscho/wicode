//! Focus follows the history control, even when a new frame changes hit indices.
use super::HistoryAction;
use cpui_render::Rect;

#[derive(Clone)]
struct Control {
    row: Option<usize>,
    action: HistoryAction,
}

impl Control {
    fn matches(&self, other: &Self) -> bool {
        use HistoryAction::*;
        self.row == other.row
            && match (&self.action, &other.action) {
                (Toggle(_), Toggle(_))
                | (ToggleGroup(_), ToggleGroup(_))
                | (EditPrompt(_), EditPrompt(_))
                | (TurnChanges(_), TurnChanges(_))
                | (CopyLog(_), CopyLog(_))
                | (OpenLog(_), OpenLog(_))
                | (CopyMessage(_), CopyMessage(_)) => true,
                (ToggleCode(_, a), ToggleCode(_, b))
                | (ToggleDetails(_, a, _), ToggleDetails(_, b, _))
                | (OpenCode { block: a, .. }, OpenCode { block: b, .. }) => a == b,
                (Copy(a, _), Copy(b, _)) => a == b,
                (TableScroll(a), TableScroll(b)) => (a.block, a.table) == (b.block, b.table),
                (a, b) => a == b,
            }
    }
}

#[derive(Default)]
pub(crate) struct HistoryKeyboard {
    selected: Option<Control>,
    // The view registers these from the same clipped rectangles used by the mouse.
    visible: Vec<(usize, Control)>,
    page_edge: Option<bool>,
}

impl HistoryKeyboard {
    pub(crate) fn start_frame(&mut self) {
        self.visible.clear();
    }

    pub(crate) fn add(&mut self, row: Option<usize>, from: usize, hits: &[(Rect, HistoryAction)]) {
        self.visible.extend(
            hits[from..]
                .iter()
                .enumerate()
                .filter(|(_, (rect, _))| rect.w > 1.0 && rect.h > 1.0)
                .map(|(i, (_, action))| {
                    (
                        from + i,
                        Control {
                            row,
                            action: action.clone(),
                        },
                    )
                }),
        );
    }

    pub(crate) fn finish_frame(&mut self, hits: &[(Rect, HistoryAction)]) {
        self.visible.sort_by(|(a, _), (b, _)| {
            let (a, b) = (hits[*a].0, hits[*b].0);
            // Text and the buttons next to it have slightly different hitbox heights.
            let band = |r: Rect| ((r.y + r.h / 2.0) / 6.0).round();
            band(a).total_cmp(&band(b)).then(a.x.total_cmp(&b.x))
        });
        let mut seen: Vec<Control> = Vec::new();
        self.visible.retain(|(_, c)| {
            if seen.iter().any(|prior| prior.matches(c)) {
                false
            } else {
                seen.push(c.clone());
                true
            }
        });
        if let Some(backwards) = self.page_edge.take() {
            self.enter(backwards, false);
        }
    }

    pub(crate) fn enter(&mut self, backwards: bool, resume: bool) {
        if !resume || self.hit().is_none() {
            let edge = if backwards {
                self.visible.last()
            } else {
                self.visible.first()
            };
            self.selected = edge.map(|(_, c)| c.clone());
        }
    }

    pub(crate) fn step(&mut self, backwards: bool) -> bool {
        let Some(at) = self.position() else {
            self.enter(backwards, false);
            return self.selected.is_some();
        };
        let next = if backwards {
            at.checked_sub(1)
        } else {
            Some(at + 1)
        };
        self.selected = next
            .and_then(|i| self.visible.get(i))
            .map(|(_, control)| control.clone());
        self.selected.is_some()
    }

    pub(crate) fn follow_page(&mut self, backwards: bool) {
        self.visible.clear();
        self.page_edge = Some(backwards);
    }

    pub(crate) fn reset_focus(&mut self) {
        self.selected = None;
        self.page_edge = None;
    }

    fn position(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.visible.iter().position(|(_, c)| c.matches(selected))
    }

    pub(crate) fn hit(&self) -> Option<usize> {
        self.position().map(|i| self.visible[i].0)
    }

    pub(crate) fn controls(&self) -> impl Iterator<Item = (usize, Option<usize>)> + '_ {
        self.visible
            .iter()
            .map(|(hit, control)| (*hit, control.row))
    }

    pub(crate) fn focus(&mut self, row: Option<usize>, action: HistoryAction) {
        self.selected = Some(Control { row, action });
    }

    pub(super) fn shift_rows(&mut self, at: usize, inserted: bool) {
        self.visible.clear();
        if let Some(control) = &mut self.selected
            && let Some(row) = &mut control.row
            && *row >= at
        {
            if inserted {
                *row += 1;
            } else if *row == at {
                self.selected = None;
            } else {
                *row -= 1;
            }
        }
    }
}
