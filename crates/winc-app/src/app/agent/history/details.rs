//! Stable disclosure numbers include hidden descendants. The search index counts
//! their text too, while the typesetter only sees text in open disclosures.
use super::{Block, search};
use std::collections::BTreeSet;
use winc_search::Matcher;

#[derive(Default)]
pub(crate) struct Disclosures {
    /// In the same reading order as the typesetter's disclosure links.
    pub(crate) headers: Vec<(usize, bool)>,
    pub(crate) visible_match: Option<usize>,
    /// Overrides required to reveal the selected search occurrence.
    pub(crate) reveal: Vec<(usize, bool)>,
    pub(crate) matched_code: Option<usize>,
}

#[derive(Default)]
pub(crate) struct Numbers {
    details: usize,
    nested: usize,
    fences: usize,
}

pub(crate) struct Fence {
    pub(crate) id: usize,
    pub(crate) ordinal: usize,
    pub(crate) nth: Option<usize>,
}

struct Walk<'a, F> {
    next: &'a mut Numbers,
    code: F,
    toggled: Option<&'a BTreeSet<usize>>,
    focus: Option<(&'a Matcher, usize)>,
    all: usize,
    shown: usize,
    result: Disclosures,
}

impl<F: FnMut(Fence, &mut String, &mut String) -> bool> Walk<'_, F> {
    fn matches(&mut self, n: usize, visible: bool) {
        if visible {
            if let Some((_, target)) = self.focus
                && (self.all..self.all + n).contains(&target)
            {
                self.result.visible_match = Some(self.shown + (target - self.all));
            }
            self.shown += n;
        }
        self.all += n;
    }

    fn visit(&mut self, block: &mut Block, visible: bool, top: Option<usize>) {
        match block {
            Block::Details {
                open,
                summary,
                blocks,
            } => {
                let id = self.next.details;
                self.next.details += 1;
                let original = *open;
                *open ^= self.toggled.is_some_and(|ids| ids.contains(&id));
                if visible {
                    self.result.headers.push((id, *open));
                }
                if let Some((m, target)) = self.focus {
                    self.matches(search::count(m, &summary.text), visible);
                    if !*open && target >= self.all {
                        let children: usize =
                            blocks.iter().map(|b| search::block_count(m, b)).sum();
                        if target - self.all < children {
                            self.result.reveal.push((id, !original));
                        }
                    }
                }
                for child in blocks {
                    self.visit(child, visible && *open, None);
                }
            }
            Block::Code { lang, text, .. } => {
                // Existing sessions use top-level block indexes. Reserve a fixed
                // range for nested fences that round-trips in 32-bit and JSON.
                let id = top.unwrap_or_else(|| {
                    let n = self.next.nested;
                    self.next.nested += 1;
                    (1 << 31) + n
                });
                let ordinal = self.next.fences;
                self.next.fences += 1;
                let count = self.focus.map_or(0, |(m, _)| search::count(m, text));
                let nth = self
                    .focus
                    .and_then(|(_, target)| target.checked_sub(self.all))
                    .filter(|n| *n < count);
                if nth.is_some() {
                    self.result.matched_code = Some(id);
                }
                if visible {
                    let folded = (self.code)(Fence { id, ordinal, nth }, lang, text);
                    if !folded && let Some((m, _)) = self.focus {
                        self.shown += search::count(m, text);
                    }
                }
                self.all += count;
            }
            Block::Quote(_, blocks) | Block::Footnote(_, blocks) => {
                for child in blocks {
                    self.visit(child, visible, None);
                }
            }
            Block::List(_, items) => {
                for item in items {
                    for child in &mut item.blocks {
                        self.visit(child, visible, None);
                    }
                }
            }
            _ => {
                if let Some((m, _)) = self.focus {
                    self.matches(search::block_count(m, block), visible);
                }
            }
        }
    }
}

pub(crate) fn prepare(
    block: &mut Block,
    section: usize,
    next: &mut Numbers,
    toggled: Option<&BTreeSet<usize>>,
    focus: Option<(&Matcher, usize)>,
    code: impl FnMut(Fence, &mut String, &mut String) -> bool,
) -> Disclosures {
    if !matches!(
        block,
        Block::Details { .. }
            | Block::Quote(..)
            | Block::Footnote(..)
            | Block::List(..)
            | Block::Code { .. }
    ) {
        return Disclosures {
            visible_match: focus.map(|(_, n)| n),
            ..Default::default()
        };
    }
    let mut walk = Walk {
        next,
        code,
        toggled,
        focus,
        all: 0,
        shown: 0,
        result: Disclosures::default(),
    };
    walk.visit(block, true, Some(section));
    walk.result
}
