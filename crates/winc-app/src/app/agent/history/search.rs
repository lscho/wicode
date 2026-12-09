use super::super::{checkpoint, logs};
use super::*;
use std::borrow::Cow;
use std::ops::{ControlFlow, Range};
use std::sync::Arc;
use winc_search::{Matcher, Options};
#[cfg(test)]
mod tests;

pub(crate) fn matcher(query: &str) -> Option<Matcher> {
    Matcher::new(
        query,
        Options {
            case_sensitive: false,
            whole_word: false,
            regex: false,
        },
    )
    .ok()
}

pub(crate) fn nth_match(matcher: &Matcher, text: &str, mut nth: usize) -> Option<Range<usize>> {
    let mut found = None;
    let _ = matcher.find_all(text, |start, end| {
        if nth == 0 {
            found = Some(start..end);
            return ControlFlow::Break(());
        }
        nth -= 1;
        ControlFlow::Continue(())
    });
    found
}

pub(super) fn count(matcher: &Matcher, text: &str) -> usize {
    let mut hits = 0;
    let _ = matcher.find_all(text, |_, _| {
        hits += 1;
        ControlFlow::Continue(())
    });
    hits
}

// Count visible text, including phrases that span differently styled runs.
// Keep different table cells and list paragraphs separate.
pub(super) fn block_count(m: &Matcher, block: &Block) -> usize {
    let children = |blocks: &[Block]| blocks.iter().map(|b| block_count(m, b)).sum::<usize>();
    match block {
        Block::Heading(_, inline) | Block::Paragraph(inline) => count(m, &inline.text),
        Block::Code { text, .. } | Block::Math(text, _) => count(m, text),
        Block::Quote(_, blocks) | Block::Footnote(_, blocks) => children(blocks),
        Block::List(_, items) => items.iter().map(|i| children(&i.blocks)).sum(),
        Block::Table(_, rows, _) => rows.iter().flatten().map(|c| count(m, &c.text)).sum(),
        Block::Details {
            summary, blocks, ..
        } => count(m, &summary.text) + children(blocks),
        Block::Rule(_) => 0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum MatchPart {
    Block(usize),
    Log,
    ToolName,
    Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Occurrence {
    pub(crate) row: usize,
    pub(crate) part: MatchPart,
    pub(crate) nth: usize,
}

fn source(message: &Message, streaming: bool, include_output: bool) -> Cow<'_, str> {
    match &message.role {
        Role::Assistant | Role::Partial => {
            super::super::visible_text(&message.text, streaming).into()
        }
        Role::Review(report) => report.text(true).into(),
        Role::Tool(t) if include_output => format!("{}\n{}", t.call.arguments, message.text).into(),
        Role::Tool(t) => t.call.arguments.as_str().into(),
        _ => message.text.as_str().into(),
    }
}

pub(crate) fn extra_block(message: &Message, streaming: bool, part: MatchPart) -> Option<Block> {
    match (&message.role, part) {
        (Role::Tool(t), MatchPart::ToolName) => Some(output(&t.tool_heading(), "")),
        (_, MatchPart::Source) => Some(output(&source(message, streaming, true), "")),
        _ => None,
    }
}

struct BlockHits {
    row: usize,
    part: MatchPart,
    end: usize,
}

/// One index entry per matching block, even if a single log has thousands of
/// occurrences. Streaming changes only re-index from the first modified row.
pub(crate) struct HistorySearch {
    pub(crate) query: Arc<str>,
    pub(crate) pattern: Arc<Matcher>,
    blocks: Vec<BlockHits>,
    indexed: usize,
    dirty: Option<usize>,
    pub(crate) active: Option<Occurrence>,
    pub(crate) position: usize,
    logs: logs::search::Search,
}

impl HistorySearch {
    pub(crate) fn new(query: &str) -> Option<Self> {
        Some(Self {
            query: query.into(),
            pattern: Arc::new(matcher(query)?),
            blocks: Vec::new(),
            indexed: 0,
            dirty: None,
            active: None,
            position: 0,
            logs: Default::default(),
        })
    }

    pub(crate) fn invalidate(&mut self, row: usize) {
        self.dirty = Some(self.dirty.map_or(row, |i| i.min(row)));
    }

    pub(crate) fn shift(&mut self, row: usize, insert: bool) {
        self.invalidate(row);
        if let Some(active) = &mut self.active {
            if insert && active.row >= row {
                active.row += 1;
            }
            if !insert && active.row > row {
                active.row -= 1;
            }
        }
    }

    pub(crate) fn total(&self) -> usize {
        self.blocks.last().map_or(0, |b| b.end)
    }

    pub(crate) fn loading(&self) -> bool {
        self.logs.pending()
    }

    pub(crate) fn log_snippet(&self, messages: &[Message]) -> Option<Arc<logs::Snippet>> {
        let hit = self.active?;
        self.logs.snippet(hit, messages.get(hit.row)?)
    }

    pub(in crate::app::agent) fn refresh(
        &mut self,
        messages: &[Message],
        streaming: Option<usize>,
        store: Option<&checkpoint::Store>,
        proxy: Option<&crate::winc::WindowProxy>,
    ) -> bool {
        self.index(messages, streaming);
        if self.logs.count_pending(store, &self.pattern, proxy) {
            self.invalidate(0);
            self.index(messages, streaming);
        }
        self.logs
            .focus((self.active, messages), store, &self.pattern, proxy)
    }

    fn index(&mut self, messages: &[Message], streaming: Option<usize>) {
        if self.indexed == messages.len() && self.dirty.is_none() {
            return;
        }
        let from = self
            .dirty
            .take()
            .unwrap_or(self.indexed)
            .min(self.indexed)
            .min(messages.len());
        self.indexed = messages.len();
        self.blocks
            .truncate(self.blocks.partition_point(|b| b.row < from));
        let mut total = self.total();
        for (i, message) in messages.iter().enumerate().skip(from) {
            let before = total;
            let live = streaming == Some(i);
            let object = message.command_log().and_then(|log| log.object.as_ref());
            let log_count = object.and_then(|obj| self.logs.lookup(obj));
            let has_archive = object.is_some() && log_count != Some(None);
            let mut add = |part, n| {
                if n > 0 {
                    total += n;
                    self.blocks.push(BlockHits {
                        row: i,
                        part,
                        end: total,
                    });
                }
            };
            for (b, block) in row_blocks(message, live, true).iter().enumerate() {
                if !has_archive || b != logs::OUTPUT_BLOCK {
                    add(MatchPart::Block(b), block_count(&self.pattern, block));
                }
            }
            if let Some(Some(n)) = log_count {
                add(MatchPart::Log, n);
            }
            if let Role::Tool(t) = &message.role {
                add(MatchPart::ToolName, count(&self.pattern, &t.tool_heading()));
            }
            // Link destinations, compact JSON and Markdown syntax can be absent
            // from the rendered row. Show their source when they are the only hits.
            if before == total {
                let n = count(&self.pattern, &source(message, live, !has_archive));
                if n > 0 {
                    total += n;
                    self.blocks.push(BlockHits {
                        row: i,
                        part: MatchPart::Source,
                        end: total,
                    });
                }
            }
        }
        let wanted = self.active.map_or(0, |cursor| {
            let key = (cursor.row, cursor.part);
            let at = self.blocks.partition_point(|b| (b.row, b.part) < key);
            let before = at.checked_sub(1).map_or(0, |i| self.blocks[i].end);
            self.blocks
                .get(at)
                .filter(|b| (b.row, b.part) == key)
                .map_or(before, |b| (before + cursor.nth).min(b.end - 1))
        });
        self.select(wanted);
    }

    fn select(&mut self, ordinal: usize) {
        self.active = None;
        self.position = 0;
        let total = self.total();
        if total == 0 {
            return;
        }
        let ordinal = ordinal.min(total - 1);
        let at = self.blocks.partition_point(|b| b.end <= ordinal);
        let b = &self.blocks[at];
        let before = at.checked_sub(1).map_or(0, |i| self.blocks[i].end);
        self.active = Some(Occurrence {
            row: b.row,
            part: b.part,
            nth: ordinal - before,
        });
        self.position = ordinal + 1;
    }

    pub(crate) fn step(&mut self, backwards: bool) {
        let total = self.total();
        if total > 0 {
            let at = self.position - 1;
            self.select(if backwards {
                if at == 0 { total - 1 } else { at - 1 }
            } else {
                self.position % total
            });
        }
    }
}
