//! A historical fork has its own draft and model history. Files stay at their
//! current version. A worktree chat uses the normal isolated-checkout copy.
use super::*;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub(super) struct Boundary {
    pub(super) thread: String,
    pub(super) turn: String,
    pub(super) after: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Prompt {
    pub(super) wire: usize,
    pub(super) changes: usize,
    pub(super) codex: Option<Boundary>,
    // Streaming answers, plans, and running tools can still change after a
    // steering message. Freeze only that open turn at the instant of steering.
    pub(super) partial: Option<OpenTurn>,
}

#[derive(Clone, Debug)]
pub(super) struct OpenTurn {
    pub(super) from: usize,
    pub(super) rows: Vec<Message>,
    pub(super) folds: BTreeMap<usize, BTreeSet<usize>>,
    pub(super) details: BTreeMap<usize, BTreeSet<usize>>,
}

#[derive(Default, Clone, Debug)]
pub(super) struct Branches {
    pub(super) prompts: BTreeMap<usize, Prompt>,
    pub(super) archived: Vec<ChatMessage>,
    pub(super) last_codex: Option<Boundary>,
}

fn user_count(rows: &[Message]) -> usize {
    rows.iter().filter(|m| m.is_user()).count()
}

fn user_input(m: &ChatMessage) -> bool {
    m.role == "user" && m.tool_call_id.is_none()
}

// Used for older histories whose original model data is unavailable and for
// the part of a Codex turn that cannot be addressed by a completed turn ID.
// Tool activity is quoted as history so replay never submits another tool call.
fn recorded_messages<'a>(
    rows: &[Message],
    mut inputs: impl Iterator<Item = &'a ChatMessage>,
) -> Vec<ChatMessage> {
    rows.iter()
        .filter_map(|m| {
            Some(match &m.role {
                Role::User | Role::UserWithImages(_) => inputs
                    .next()
                    .cloned()
                    .unwrap_or_else(|| ChatMessage::new("user", &m.text)),
                Role::Assistant | Role::Partial | Role::Review(_) => {
                    ChatMessage::new("assistant", visible_text(&m.text, false))
                }
                Role::Tool(tool) => ChatMessage::new(
                    "assistant",
                    format!(
                        "Recorded tool activity: {} ({:?})\n{}\n{}",
                        tool.call.name, tool.status, tool.call.arguments, m.text
                    ),
                ),
                Role::Notice => return None,
            })
        })
        .filter(|m| !m.content.is_empty())
        .collect()
}

impl AgentChat {
    fn archived_offset(&self) -> usize {
        self.branches.archived.len().saturating_sub(1)
    }

    pub(super) fn record_prompt(&mut self, steering: bool) {
        let from = self.turn_start.min(self.messages.len());
        let partial = steering.then(|| {
            let mut rows = self.messages[from..].to_vec();
            if let Some(row) = self
                .streaming
                .and_then(|i| i.checked_sub(from))
                .and_then(|i| rows.get_mut(i))
            {
                row.text = visible_text(&row.text, true);
            }
            let snapshot = |map: &BTreeMap<usize, BTreeSet<usize>>| {
                map.range(from..)
                    .map(|(&i, b)| (i - from, b.clone()))
                    .collect()
            };
            OpenTurn {
                from,
                rows,
                folds: snapshot(&self.folded_code),
                details: snapshot(&self.toggled_details),
            }
        });
        let point = Prompt {
            wire: self.archived_offset() + self.wire.len(),
            changes: self.changes.len(),
            codex: self.branches.last_codex.clone(),
            partial,
        };
        self.branches
            .prompts
            .insert(user_count(&self.messages), point);
    }

    pub(super) fn record_codex_boundary(&mut self, turn: String) {
        if let Some(thread) = self.codex.as_ref().and_then(|s| s.thread.clone()) {
            self.branches.last_codex = Some(Boundary {
                thread,
                turn,
                after: self.messages.len(),
            });
        }
    }

    pub(super) fn archive_compacted_wire(&mut self, prefix: usize, summary: ChatMessage) {
        let mut wire = std::mem::take(&mut self.wire);
        let skip = usize::from(!self.branches.archived.is_empty());
        self.branches
            .archived
            .extend(wire.splice(..prefix, [summary]).skip(skip));
        self.replace_agent_wire(wire);
    }

    // Older chat files stored user prompts in order, including any editor
    // context and image bytes. Count from the end to handle a compacted prefix.
    fn legacy_cut(&self, row: usize) -> Option<usize> {
        let from_end = user_count(&self.messages[row..]).checked_sub(1)?;
        let archived = &self.branches.archived;
        let tail = self.wire.iter().skip(usize::from(!archived.is_empty()));
        let mut inputs: Vec<_> = archived
            .iter()
            .chain(tail)
            .enumerate()
            .filter(|(_, m)| user_input(m))
            .collect();
        if inputs
            .first()
            .is_some_and(|(i, m)| *i == 0 && compaction::is_summary(m))
            && self.messages.iter().any(|m| {
                matches!(&m.role, Role::Tool(t)
                if t.call.name == "compact_context" && t.status == ToolStatus::Done)
            })
        {
            inputs.remove(0);
        }
        inputs.iter().rev().nth(from_end).map(|(i, _)| *i)
    }

    fn copy_wire_before(&self, next: &mut Self, cut: usize) {
        let archived = &self.branches.archived;
        if cut < archived.len() {
            next.wire.extend_from_slice(&archived[..cut]);
        } else {
            next.branches.archived = archived.clone();
            next.wire
                .extend_from_slice(&self.wire[..cut - self.archived_offset()]);
        }
    }

    pub(super) fn retain_branch_changes(&mut self, mut keep: impl FnMut(usize, &Change) -> bool) {
        let mut removed = Vec::new();
        let mut i = 0;
        self.changes.retain(|change| {
            let retain = keep(i, change);
            if !retain {
                removed.push(i);
            }
            i += 1;
            retain
        });
        for p in self.branches.prompts.values_mut() {
            p.changes -= removed.partition_point(|&index| index < p.changes);
        }
    }

    fn fork_before(&self, row: usize) -> Result<Self, String> {
        let message = self
            .messages
            .get(row)
            .filter(|m| m.is_user())
            .ok_or_else(|| t!("agent-fork-number").to_owned())?;
        let ordinal = user_count(&self.messages[..row]);
        let point = self.branches.prompts.get(&ordinal);
        let mut next = self.sibling();
        next.scratch_store = self.scratch_store.clone();
        let open = point
            .and_then(|p| p.partial.as_ref())
            .filter(|t| t.from <= row);
        let stable = open.map_or(row, |t| t.from);
        next.messages.extend_from_slice(&self.messages[..stable]);
        for (copy, saved) in [
            (&mut next.folded_code, &self.folded_code),
            (&mut next.toggled_details, &self.toggled_details),
        ] {
            copy.extend(saved.range(..stable).map(|(&r, b)| (r, b.clone())));
        }
        if let Some(t) = open {
            next.messages.extend_from_slice(&t.rows);
            next.folded_code
                .extend(t.folds.iter().map(|(&r, b)| (stable + r, b.clone())));
            next.toggled_details
                .extend(t.details.iter().map(|(&r, b)| (stable + r, b.clone())));
        }
        let cut = point
            .map(|p| p.wire)
            .or_else(|| self.legacy_cut(row))
            .filter(|&n| n <= self.archived_offset() + self.wire.len());
        if let Some(cut) = cut {
            self.copy_wire_before(&mut next, cut);
            next.branches.prompts.extend(
                self.branches
                    .prompts
                    .range(..ordinal)
                    .map(|(&i, p)| (i, p.clone())),
            );
        } else {
            next.wire = recorded_messages(&next.messages, std::iter::empty());
        }
        if let Some(point) = point {
            next.changes
                .extend_from_slice(&self.changes[..point.changes.min(self.changes.len())]);
        } else {
            next.changes.extend(
                self.changes
                    .iter()
                    .filter(|c| c.turn.is_some_and(|turn| turn <= row))
                    .cloned(),
            );
        }
        next.codex = self.codex.clone();
        if let Some(session) = &mut next.codex {
            let boundary = point.and_then(|p| p.codex.clone());
            session.legacy = if point.is_none() && ordinal > 0 {
                session.thread.clone().zip(cut).and_then(|(thread, cut)| {
                    self.wire
                        .get(..=cut)
                        .map(|inputs| codex::LegacyFork::new(thread, inputs))
                })
            } else {
                None
            };
            session.thread = boundary.as_ref().map(|b| b.thread.clone());
            session.through = boundary.as_ref().map(|b| b.turn.clone());
            session.fork = boundary.is_some();
            let start = boundary
                .as_ref()
                .map_or(0, |b| b.after)
                .min(next.messages.len());
            let inputs = next
                .wire
                .iter()
                .filter(|m| user_input(m))
                .skip(user_count(&next.messages[..start]));
            session.replay = if point.is_none() {
                // Before steering snapshots existed a visible streaming row could
                // finish after the selected prompt. The saved model sequence has
                // an unambiguous order even if the native thread is unavailable.
                next.wire
                    .iter()
                    .filter(|m| matches!(m.role, "assistant" | "user"))
                    .map(codex::replay_message)
                    .collect()
            } else {
                recorded_messages(&next.messages[start..], inputs)
                    .iter()
                    .map(codex::replay_message)
                    .collect()
            };
            next.branches.last_codex = boundary;
        }
        next.cancel();
        next.input.set_text(&message.text);
        next.input.set_caret(message.text.len(), false);
        next.name_branch(t!(
            "agent-fork-title",
            title = self.title(),
            number = ordinal + 1
        ));
        Ok(next)
    }
}

impl App {
    pub(super) fn edit_agent_prompt_number(&mut self, n: &str) -> Result<(), String> {
        let ordinal = n
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .ok_or_else(|| t!("agent-fork-number").to_owned())?;
        let row = self
            .agent
            .chat
            .messages
            .iter()
            .enumerate()
            .filter(|(_, m)| m.is_user())
            .nth(ordinal)
            .map(|(i, _)| i)
            .ok_or_else(|| t!("agent-fork-number").to_owned())?;
        self.edit_agent_prompt(row)
    }

    pub(super) fn edit_agent_prompt(&mut self, row: usize) -> Result<(), String> {
        if self
            .agent
            .chat
            .messages
            .get(row)
            .is_none_or(|message| !message.is_user())
        {
            return Err(t!("agent-fork-number").to_owned());
        }
        if self
            .require_model_history(|| model_loading::Operation::EditPrompt(row))
            .map_err(|error| t!("agent-history-error", error = error.to_string()))?
        {
            return Ok(());
        }
        let next = self.agent.chat.fork_before(row)?;
        if let Some(source) = self.agent.chat.active_worktree().cloned() {
            self.create_chat_checkout(None, Some(source), next)?;
        } else {
            self.switch_agent_chat(next);
            self.write_agent_chat().map_err(|e| e.to_string())?;
        }
        self.estimate_agent_history();
        self.focus = crate::app::Focus::AgentInput;
        self.notify(
            crate::app::NoticeKind::Info,
            t!("agent-fork-draft").to_owned(),
        );
        self.request_redraw();
        Ok(())
    }
}
