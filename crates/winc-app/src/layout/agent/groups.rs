use super::{GAP, GROUP_HEADER, HEADER};
use crate::app::agent::{Message, Role, StepKind};
use std::collections::BTreeMap;

pub(super) const ESTIMATE: f32 = HEADER + 40.0 + GAP;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ToolGroup {
    pub(crate) start: usize,
    pub(crate) end: usize,
    counts: [usize; StepKind::ALL.len()],
    pub(crate) open: bool,
    pub(crate) child_progress: Option<(usize, usize)>,
}

impl ToolGroup {
    pub(crate) fn steps(self) -> impl Iterator<Item = (StepKind, usize)> {
        StepKind::ALL
            .into_iter()
            .zip(self.counts)
            .filter(|(_, count)| *count > 0)
    }
}

#[derive(Default)]
pub(crate) struct ToolGroups {
    runs: BTreeMap<usize, ToolGroup>,
    scanned: usize,
}

impl ToolGroups {
    pub(crate) fn at(&self, row: usize) -> Option<ToolGroup> {
        self.runs
            .range(..=row)
            .next_back()
            .map(|(_, g)| *g)
            .filter(|g| row < g.end)
    }

    pub(super) fn invalidate(&mut self, row: usize) {
        self.scanned = self.scanned.min(row);
    }

    /// Keep row numbers stable for selections, forks and checkpoints. Hidden
    /// rows have zero extent and the viewport jumps over the whole range.
    pub(super) fn refresh(&mut self, messages: &[Message], extents: &mut [f32], dirty: &mut usize) {
        let count = messages.len();
        if self.scanned == count {
            return;
        }
        let at = self.scanned.min(count);
        let mut from = self.at(at).map_or(at, |g| g.start);
        if from > 0
            && messages
                .get(from)
                .is_some_and(|m| m.groups_with(&messages[from - 1]))
        {
            from = self.at(from - 1).map_or(from - 1, |g| g.start);
        }
        self.scanned = count;
        let old = self.runs.split_off(&from);
        let mut i = from;
        while i < count {
            let start = i;
            i += 1;
            let Some(kind) = messages[start].step_kind() else {
                continue;
            };
            let Role::Tool(head) = &messages[start].role else {
                continue;
            };
            let mut counts = [0; StepKind::ALL.len()];
            counts[kind as usize] = 1;
            let mut expanded = head.expanded;
            while let Some(message) = messages.get(i)
                && messages[start].groups_with(message)
                && let Some(kind) = message.step_kind()
            {
                counts[kind as usize] += 1;
                expanded |= matches!(&messages[i].role, Role::Tool(tool) if tool.expanded || tool.history.group_open == Some(true));
                i += 1;
            }
            if i - start >= 2 {
                let open = head.history.group_open.unwrap_or(expanded);
                self.runs.insert(
                    start,
                    ToolGroup {
                        start,
                        end: i,
                        counts,
                        open,
                        child_progress: (kind == StepKind::Child)
                            .then(|| {
                                let children =
                                    messages[start..i].iter().filter_map(Message::child_status);
                                let count = children.clone().count();
                                let done = children
                                    .filter(|s| {
                                        *s == crate::app::agent::delegation::Status::Completed
                                    })
                                    .count();
                                (done, count)
                            })
                            .filter(|(_, count)| *count > 0),
                    },
                );
            }
        }
        // A recently completed step can join two runs. Re-estimate only the
        // affected extents, leaving the reader's other measured rows in place.
        for group in old.values() {
            if self.runs.get(&group.start) != Some(group) && group.start < count {
                *dirty = (*dirty).min(group.start);
                extents[group.start..group.end.min(count)].fill(ESTIMATE);
            }
        }
        for (&start, group) in self.runs.range(from..) {
            if old.get(&start) != Some(group) {
                *dirty = (*dirty).min(start);
                extents[start] = GROUP_HEADER + if group.open { ESTIMATE } else { GAP };
                if !group.open {
                    extents[start + 1..group.end].fill(0.0);
                }
            }
        }
    }
}
