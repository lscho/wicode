use super::{HistoryLayout, Section};
use cpui_render::Rect;
use winc_typeset::Scroller;

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct TableKey {
    pub(crate) row: usize,
    pub(crate) block: usize,
    pub(crate) table: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TableBar {
    pub(crate) key: TableKey,
    pub(crate) area: Rect,
    pub(crate) track: Rect,
    pub(crate) content: f32,
}

impl Section {
    pub(crate) fn table_of(&self, item: usize) -> Option<(usize, &Scroller)> {
        let i = self
            .tables
            .partition_point(|s| s.items.end as usize <= item);
        self.tables
            .get(i)
            .filter(|s| s.items.start as usize <= item)
            .map(|s| (i, s))
    }
}

impl HistoryLayout {
    pub(super) fn shift_tables(&mut self, at: usize, insert: bool) {
        let tail = self.table_offsets.split_off(&TableKey {
            row: at,
            block: 0,
            table: 0,
        });
        for (mut key, offset) in tail {
            if !insert && key.row == at {
                continue;
            }
            key.row = if insert { key.row + 1 } else { key.row - 1 };
            self.table_offsets.insert(key, offset);
        }
    }

    pub(crate) fn table_offset(&self, key: TableKey, max: f32) -> f32 {
        self.table_offsets
            .get(&key)
            .copied()
            .unwrap_or_default()
            .min(max)
    }

    pub(crate) fn set_table_offset(&mut self, key: TableKey, offset: f32, max: f32) {
        let offset = offset.clamp(0.0, max);
        if offset == 0.0 {
            self.table_offsets.remove(&key);
        } else {
            self.table_offsets.insert(key, offset);
        }
    }

    pub(super) fn reveal_table_match(&mut self, row: usize) {
        let Some((key, rect, view, max)) = self.rows.get(&row).and_then(|r| {
            r.sections.iter().enumerate().find_map(|(block, s)| {
                let (table, rect) = s.table_match?;
                let scroller = &s.tables[table];
                Some((
                    TableKey { row, block, table },
                    rect,
                    scroller.rect,
                    scroller.max(),
                ))
            })
        }) else {
            return;
        };
        let previous = self.table_offset(key, max);
        let left = (rect.x - view.x - 5.0).max(0.0);
        let right = rect.right() - view.right() + 5.0;
        self.set_table_offset(key, previous.max(right).min(left), max);
    }
}
