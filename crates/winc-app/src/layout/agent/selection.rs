use super::{HistoryLayout, Row};
use crate::app::preview::markdown::laid::line_box;
use std::ops::Range;
use winc_typeset::Item;

/// Character offsets refer to the rendered block text, including code indentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TextPoint {
    pub(crate) row: usize,
    pub(crate) block: usize,
    pub(crate) offset: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TextSelection {
    pub(crate) anchor: TextPoint,
    pub(crate) head: TextPoint,
}

impl TextSelection {
    pub(crate) fn chars(self, row: usize, block: usize) -> Option<Range<usize>> {
        let (start, end) = (self.anchor.min(self.head), self.anchor.max(self.head));
        let key = (row, block);
        if key < (start.row, start.block) || key > (end.row, end.block) || start == end {
            return None;
        }
        let from = if key == (start.row, start.block) {
            start.offset
        } else {
            0
        };
        let to = if key == (end.row, end.block) {
            end.offset
        } else {
            usize::MAX
        };
        Some(from..to)
    }
}

pub(crate) struct SelectionCopy {
    selection: TextSelection,
    remaining: Range<usize>,
    text: String,
}

fn selected_fragments(
    index: usize,
    row: &Row,
    selection: TextSelection,
) -> impl Iterator<Item = &str> {
    row.sections
        .iter()
        .enumerate()
        .filter_map(move |(block, section)| {
            let range = selection.chars(index, block)?;
            let byte = |offset| match offset {
                0 => 0,
                usize::MAX => section.text.len(),
                n => section
                    .text
                    .char_indices()
                    .nth(n)
                    .map_or(section.text.len(), |(b, _)| b),
            };
            let (start, end) = (byte(range.start), byte(range.end));
            (start < end).then(|| &section.text[start..end])
        })
}

fn append_fragment(text: &mut String, fragment: &str) {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(fragment);
}

impl HistoryLayout {
    pub(crate) fn content_changed(&mut self, row: usize) {
        if let Some(search) = &mut self.search {
            search.invalidate(row);
        }
        self.folds_changed(row);
    }

    pub(crate) fn folds_changed(&mut self, row: usize) {
        self.groups.invalidate(row);
        self.rows.remove(&row);
        if self.copy_pending.as_ref().is_some_and(|job| {
            let s = job.selection;
            (s.anchor.row.min(s.head.row)..=s.anchor.row.max(s.head.row)).contains(&row)
        }) {
            self.copy_pending = None;
        }
    }

    pub(crate) fn selection_inserted(&mut self, at: usize) {
        self.keyboard.shift_rows(at, true);
        self.shift_tables(at, true);
        self.groups.invalidate(at.saturating_sub(1));
        if let Some(search) = &mut self.search {
            search.shift(at, true);
        }
        self.copy_pending = None;
        self.rows.retain(|&row, _| row < at);
        if let Some(s) = &mut self.selection {
            for p in [&mut s.anchor, &mut s.head] {
                p.row += usize::from(p.row >= at);
            }
        }
    }

    pub(crate) fn selection_removed(&mut self, at: usize) {
        self.keyboard.shift_rows(at, false);
        self.shift_tables(at, false);
        self.groups.invalidate(at.saturating_sub(1));
        if let Some(search) = &mut self.search {
            search.shift(at, false);
        }
        self.copy_pending = None;
        self.rows.retain(|&row, _| row < at);
        if let Some(s) = &mut self.selection {
            if s.anchor.row == at || s.head.row == at {
                self.selection = None;
            } else {
                for p in [&mut s.anchor, &mut s.head] {
                    p.row -= usize::from(p.row > at);
                }
            }
        }
    }

    /// The coordinates are relative to the start of the history and its text column.
    pub(crate) fn text_point(&self, x: f32, y: f32, nearest: bool) -> Option<TextPoint> {
        let mut best = (f32::INFINITY, f32::INFINITY);
        let mut point = None;
        for (&row, laid) in &self.rows {
            let top = self.offsets[row];
            if laid.loading_body || !nearest && (y < top || y > top + laid.height) {
                continue;
            }
            let x = x - laid.inset;
            for (block, section) in laid.sections.iter().enumerate() {
                for (item_index, item) in section.items.iter().enumerate() {
                    let Item::Text {
                        x: left,
                        baseline,
                        font,
                        span: Some(span),
                        ..
                    } = item
                    else {
                        continue;
                    };
                    let mut x = x;
                    if let Some((table, scroller)) = section.table_of(item_index) {
                        let view = scroller.rect;
                        if !nearest && (x < view.x || x > view.right()) {
                            continue;
                        }
                        let offset = self
                            .table_offset(super::TableKey { row, block, table }, scroller.max());
                        let right = left + span.advances.iter().sum::<f32>();
                        if right < view.x + offset || *left > view.right() + offset {
                            continue;
                        }
                        x = x.clamp(view.x, view.right()) + offset;
                    }
                    let (line, h) = line_box(top + section.y + baseline, font.size);
                    let dy = (line - y).max(y - line - h).max(0.0);
                    if dy > best.0 || !nearest && dy > 0.0 {
                        continue;
                    }
                    let right = left + span.advances.iter().sum::<f32>();
                    let dx = (left - x).max(x - right).max(0.0);
                    if (dy, dx) >= best || !nearest && dx > 3.0 {
                        continue;
                    }
                    let k = span.offset_at_x(x - left);
                    point = Some(TextPoint {
                        row,
                        block,
                        offset: span.start + k,
                    });
                    best = (dy, dx);
                }
            }
        }
        point
    }

    pub(crate) fn begin_copy(&mut self, count: usize) -> Option<String> {
        self.copy_pending = None;
        let s = self.selection?;
        let start = s.anchor.row.min(s.head.row);
        let end = s.anchor.row.max(s.head.row).saturating_add(1).min(count);
        self.copy_pending = Some(SelectionCopy {
            selection: s,
            remaining: start..end,
            text: String::new(),
        });
        self.advance_copy(|_, _| None)
    }

    /// A local lookup needs a short, fully laid out selection. Read the same
    /// text as Copy without loading any offscreen Markdown or command archives.
    #[cfg(any(target_os = "macos", target_os = "linux", test))]
    pub(crate) fn selection_excerpt(&self, selection: TextSelection) -> Option<String> {
        let start = selection.anchor.row.min(selection.head.row);
        let end = selection.anchor.row.max(selection.head.row);
        if end - start >= 32 {
            return None;
        }
        let mut text = String::new();
        for i in start..=end {
            if self.groups.at(i).is_some_and(|group| !group.open) {
                continue;
            }
            let row = self.rows.get(&i)?;
            if row.loading_body {
                return None;
            }
            for fragment in selected_fragments(i, row, selection) {
                if text.len() + fragment.len() + 1 > 8192 {
                    return None;
                }
                append_fragment(&mut text, fragment);
            }
        }
        (!text.is_empty()).then_some(text)
    }

    /// Visible selections copy immediately. A large selection is typeset in small
    /// batches on subsequent frames. Offscreen drawing items are discarded per row.
    pub(crate) fn advance_copy(
        &mut self,
        mut missing: impl FnMut(usize, Option<super::ToolGroup>) -> Option<Row>,
    ) -> Option<String> {
        let job = self.copy_pending.as_mut()?;
        let started = std::time::Instant::now();
        while !job.remaining.is_empty() {
            let i = job.remaining.start;
            let group = self.groups.at(i);
            if let Some(g) = group.filter(|g| !g.open) {
                job.remaining.start = g.end.min(job.remaining.end);
                continue;
            }
            let temp;
            let row = if let Some(row) = self.rows.get(&i) {
                row
            } else {
                temp = missing(i, group)?;
                &temp
            };
            if row.loading_body {
                return None;
            }
            for fragment in selected_fragments(i, row, job.selection) {
                append_fragment(&mut job.text, fragment);
            }
            job.remaining.start += 1;
            if !job.remaining.is_empty() && started.elapsed() >= std::time::Duration::from_millis(5)
            {
                return None;
            }
        }
        self.copy_pending.take().map(|job| job.text)
    }
}
