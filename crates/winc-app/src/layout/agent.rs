//! Chat history geometry, cached Markdown drawing items and hit targets.
use std::collections::BTreeMap;
use std::sync::Arc;
use winc_typeset::Item;
mod groups;
pub(crate) use groups::ToolGroup;
use groups::{ESTIMATE, ToolGroups};
mod keyboard;
pub(crate) use keyboard::HistoryKeyboard;
mod selection;
pub(crate) use selection::{SelectionCopy, TextPoint, TextSelection};
mod tables;
pub(crate) use tables::{TableBar, TableKey};

/// Shorten round decimal windows without losing the exact value of binary limits.
pub(crate) fn window_text(tokens: usize) -> String {
    match tokens {
        n if n >= 1_000_000 && n.is_multiple_of(1000) => format!("{}M", n as f64 / 1_000_000.0),
        n if n >= 1000 && n.is_multiple_of(1000) => format!("{}k", n / 1000),
        _ => tokens.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum HistoryAction {
    Latest,
    PreviousMatch,
    NextMatch,
    CloseSearch,
    Retry,
    RetryDetails,
    GoalDetails,
    Toggle(usize),
    ToggleGroup(usize),
    ToggleCode(usize, usize),
    ToggleDetails(usize, usize, bool),
    TableScroll(TableKey),
    OpenCode {
        row: usize,
        block: usize,
        text: Arc<str>,
        language: String,
    },
    Review,
    ReviewControl(Arc<str>),
    CancelChild(Arc<str>),
    GuideChild(Arc<str>),
    ChildPatch {
        id: Arc<str>,
        apply: bool,
    },
    Approval(bool),
    ElicitationCancel,
    FormBack,
    FormOptions,
    Answer(u64, usize),
    TurnChanges(usize),
    EditPrompt(usize),
    CopyMessage(usize),
    Copy(usize, Arc<str>),
    CopyLog(usize),
    OpenLog(usize),
    Link(Arc<str>),
    Image(std::path::PathBuf),
    SentImage(usize, usize),
    RemoveDraftImage(usize),
    SentImageSource(usize, usize),
    Media(usize, usize),
}

pub(crate) struct Section {
    pub(crate) y: f32,
    pub(crate) items: Vec<Item>,
    pub(crate) text: String,
    pub(crate) codes: Vec<(cpui_render::Rect, Code)>,
    pub(crate) details: Vec<(usize, bool)>,
    pub(crate) tables: Vec<winc_typeset::Scroller>,
    /// Table and text bounds of the active search occurrence, in block coordinates.
    pub(crate) table_match: Option<(usize, cpui_render::Rect)>,
}

pub(crate) struct Code {
    pub(crate) id: usize,
    pub(crate) ordinal: usize,
    pub(crate) language: String,
    pub(crate) text: Arc<str>,
    pub(crate) abbreviated: bool,
    pub(crate) folded: bool,
}

pub(crate) struct Row {
    pub(crate) key: u64,
    pub(crate) height: f32,
    /// Horizontal offset from the history column to the message body.
    pub(crate) inset: f32,
    pub(crate) sections: Vec<Section>,
    pub(crate) loading_body: bool,
    /// A failed image uses alternative text, a loading image has zero dimensions.
    pub(crate) images: Vec<(std::path::PathBuf, Option<(u32, u32)>)>,
    pub(crate) match_y: Option<f32>,
}

enum Anchor {
    Row(usize, f32),
    Match(usize),
}

#[derive(Default)]
pub(crate) struct HistoryLayout {
    pub(crate) rows: BTreeMap<usize, Row>,
    pub(crate) groups: ToolGroups,
    pub(crate) bodies: crate::app::agent::history::text::Cache,
    // Extents include the gap below a visible row. Previously visited rows keep
    // their measured extent even after their Markdown drawing items are evicted.
    extents: Vec<f32>,
    pub(crate) offsets: Vec<f32>,
    anchor: Option<Anchor>,
    pub(crate) search: Option<crate::app::agent::history::HistorySearch>,
    pub(crate) selection: Option<TextSelection>,
    pub(crate) copy_pending: Option<SelectionCopy>,
    table_offsets: BTreeMap<TableKey, f32>,
    pub(crate) keyboard: HistoryKeyboard,
}

impl HistoryLayout {
    pub(crate) fn follow_latest(&mut self) {
        self.search = None;
        self.anchor = None;
    }

    pub(crate) fn reveal(&mut self, index: usize) {
        self.folds_changed(index);
        self.anchor = Some(Anchor::Match(index));
    }

    pub(crate) fn keep_header(&mut self, index: usize, scroll: f32, max: f32) {
        self.folds_changed(index);
        if let Some(&above) = self.offsets.get(index) {
            self.anchor = Some(Anchor::Row(index, above + scroll - max));
        }
    }

    #[cfg(test)]
    pub(crate) fn cached_rows(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn prepare(
        &mut self,
        messages: &[crate::app::agent::Message],
        view: f32,
        tail: f32,
        scroll: f32,
        previous_max: f32,
        mut measure: impl FnMut(usize, Option<&Row>, Option<ToolGroup>) -> Option<Row>,
    ) -> (f32, f32) {
        let count = messages.len();
        // Keep the message under the reader's eye fixed while newly visited
        // messages acquire their real heights. At the bottom, pin to the end.
        let pinned = self.anchor.is_none() && scroll == 0.0;
        let anchor = self.anchor.take();
        let seeking = matches!(anchor, Some(Anchor::Match(_)));
        let (index, mut offset) = match anchor {
            Some(Anchor::Row(i, offset)) => (i, offset),
            Some(Anchor::Match(i)) => (i, 0.0),
            None if pinned => (count, view - GAP),
            None => {
                let top = previous_max - scroll;
                let i = self
                    .offsets
                    .partition_point(|&y| y <= top)
                    .saturating_sub(1);
                (i, self.offsets.get(i).copied().unwrap_or(0.0) - top)
            }
        };
        let mut dirty = self.extents.len().min(count);
        self.extents.resize(count, ESTIMATE);
        self.groups.refresh(messages, &mut self.extents, &mut dirty);
        let index = index.min(count);
        let index = self
            .groups
            .at(index)
            .filter(|g| !g.open)
            .map_or(index, |g| g.start);
        let mut visit = |i| {
            if let Some(row) = measure(i, self.rows.get(&i), self.groups.at(i)) {
                let extent = if row.height > 0.0 {
                    row.height + GAP
                } else {
                    0.0
                };
                if self.extents[i] != extent {
                    self.extents[i] = extent;
                    dirty = dirty.min(i);
                }
                self.rows.insert(i, row);
            }
            (
                self.extents[i],
                self.rows.get(&i).and_then(|row| row.match_y),
            )
        };

        // One extra viewport on each side also covers clamping a search result
        // near the beginning or end, without first laying out the entire chat.
        let mut end = index;
        let mut below = 0.0;
        if seeking && end < count {
            let (extent, match_y) = visit(end);
            below = extent;
            end += 1;
            if let Some(y) = match_y {
                offset = (view * 0.3 - y).min(0.0);
            }
        }
        let mut first = index;
        let mut above = 0.0;
        while first > 0 && above < view + offset.max(0.0) {
            first -= 1;
            if let Some(group) = self.groups.at(first).filter(|g| !g.open) {
                first = group.start;
            }
            above += visit(first).0;
        }
        while end < count && below < view + (-offset).max(0.0) {
            if let Some(group) = self.groups.at(end).filter(|g| !g.open) {
                if end == group.start {
                    below += visit(end).0;
                }
                end = group.end;
                continue;
            }
            below += visit(end).0;
            end += 1;
        }
        self.rows.retain(|&i, _| {
            (first..end).contains(&i) && self.groups.at(i).is_none_or(|g| g.open || i == g.start)
        });
        if seeking {
            self.reveal_table_match(index);
        }
        if self.offsets.is_empty() {
            self.offsets.push(0.0);
        }
        self.offsets.truncate(dirty + 1);
        let mut y = self.offsets[dirty];
        for height in &self.extents[dirty..] {
            y += height;
            self.offsets.push(y);
        }
        let max = (y + tail + GAP - view).max(0.0);
        let scroll = if pinned {
            0.0
        } else {
            (max - (self.offsets[index] - offset)).clamp(0.0, max)
        };
        (scroll, max)
    }
}

impl std::fmt::Debug for HistoryLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryLayout")
            .field("rows", &self.rows.len())
            .finish()
    }
}

pub(crate) const HEADER: f32 = 26.0;
pub(crate) const GROUP_HEADER: f32 = 28.0;
pub(crate) const GAP: f32 = 10.0;
pub(crate) const PAD: f32 = 10.0;

pub(crate) fn column(list: cpui_render::Rect) -> (f32, f32) {
    let width = list.w.min(820.0);
    (list.x + (list.w - width) * 0.5, width)
}
