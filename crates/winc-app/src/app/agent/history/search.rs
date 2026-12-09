use super::super::{checkpoint, logs};
use super::text::Task;
use super::*;
use std::borrow::Cow;
use std::collections::BTreeMap;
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
        Role::Tool(t) if include_output => {
            format!("{}\n{}", t.call.arguments, message.text.preview()).into()
        }
        Role::Tool(t) => t.call.arguments.as_str().into(),
        _ => message.text.preview().into(),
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

type Parts = Vec<(MatchPart, usize)>;
type BodyKey = (usize, logs::Object);
type BodyCounts = BTreeMap<BodyKey, Parts>;

#[derive(Default)]
struct BodyIndex {
    counts: BodyCounts,
    queued: BTreeMap<BodyKey, Message>,
    task: Option<Task<BodyCounts>>,
}

impl BodyIndex {
    fn lookup(&mut self, row: usize, object: &logs::Object, message: &Message) -> Option<&Parts> {
        let key = (row, object.clone());
        if let Some(parts) = self.counts.get(&key) {
            return Some(parts);
        }
        self.queued.entry(key).or_insert_with(|| message.clone());
        None
    }

    fn refresh(
        &mut self,
        store: Option<&checkpoint::Store>,
        pattern: &Arc<Matcher>,
        proxy: Option<&crate::winc::WindowProxy>,
    ) -> bool {
        let mut changed = self.receive();
        if self.task.is_none() && !self.queued.is_empty() {
            let queued = std::mem::take(&mut self.queued);
            let store = store.cloned();
            let pattern = pattern.clone();
            self.task = Some(Task::start(proxy, move |cancel| {
                let mut counts = BodyCounts::new();
                for (key, mut message) in queued {
                    if cancel.is_cancelled() {
                        break;
                    }
                    let text = message.text.read(store.as_ref(), cancel);
                    if let Ok(Cow::Owned(text)) = text {
                        message.text = text.into();
                    }
                    counts.insert(key, matching_parts(&pattern, &message, false, false, None));
                }
                counts
            }));
            changed |= self.receive();
        }
        changed
    }

    fn receive(&mut self) -> bool {
        let Some(done) = self.task.as_ref().and_then(Task::take) else {
            return false;
        };
        self.task = None;
        for (key, parts) in done {
            self.queued.remove(&key);
            self.counts.insert(key, parts);
        }
        true
    }

    fn invalidate(&mut self, row: usize) -> bool {
        self.counts.retain(|(index, _), _| *index < row);
        let cancelled = self.task.take().is_some() || !self.queued.is_empty();
        self.queued.clear();
        cancelled
    }
}

fn matching_parts(
    pattern: &Matcher,
    message: &Message,
    streaming: bool,
    has_archive: bool,
    log_count: Option<usize>,
) -> Parts {
    let mut hits = Vec::new();
    let mut add = |part, count| {
        if count > 0 {
            hits.push((part, count));
        }
    };
    for (b, block) in row_blocks(message, streaming, true).iter().enumerate() {
        if !has_archive || b != logs::OUTPUT_BLOCK {
            add(MatchPart::Block(b), block_count(pattern, block));
        }
    }
    if let Some(count) = log_count {
        add(MatchPart::Log, count);
    }
    if let Role::Tool(tool) = &message.role {
        add(MatchPart::ToolName, count(pattern, &tool.tool_heading()));
    }
    // Link destinations and Markdown syntax may be absent from the rendered row.
    if hits.is_empty() {
        let count = count(pattern, &source(message, streaming, !has_archive));
        if count > 0 {
            hits.push((MatchPart::Source, count));
        }
    }
    hits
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
    pub(crate) awaiting_body: Option<Occurrence>,
    logs: logs::search::Search,
    bodies: BodyIndex,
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
            awaiting_body: None,
            logs: Default::default(),
            bodies: Default::default(),
        })
    }

    pub(crate) fn invalidate(&mut self, row: usize) {
        self.dirty = Some(self.dirty.map_or(row, |i| i.min(row)));
        if row < self.indexed && self.bodies.invalidate(row) {
            // The previous task may also have had matches for an earlier row.
            self.dirty = Some(0);
        }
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
            || self.bodies.task.is_some()
            || !self.bodies.queued.is_empty()
            || self.awaiting_body.is_some()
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
        let logs = self.logs.count_pending(store, &self.pattern, proxy);
        let bodies = self.bodies.refresh(store, &self.pattern, proxy);
        if logs || bodies {
            self.dirty = Some(0);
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
            let live = streaming == Some(i);
            let object = message.command_log().and_then(|log| log.object.as_ref());
            let log_count = object.and_then(|obj| self.logs.lookup(obj));
            let has_archive = object.is_some() && log_count != Some(None);
            let own;
            let parts = if let Some(object) = message.text.object() {
                let Some(parts) = self.bodies.lookup(i, object, message) else {
                    continue;
                };
                parts
            } else {
                own = matching_parts(
                    &self.pattern,
                    message,
                    live,
                    has_archive,
                    log_count.flatten(),
                );
                &own
            };
            for &(part, n) in parts {
                total += n;
                self.blocks.push(BlockHits {
                    row: i,
                    part,
                    end: total,
                });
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
            self.awaiting_body = None;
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
        if self.active != self.awaiting_body {
            self.awaiting_body = None;
        }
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
