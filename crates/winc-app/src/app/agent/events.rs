//! Apply turn events to the visible chat and its recovery state.
use super::*;

impl AgentChat {
    pub(super) fn update(&mut self, event: AgentEvent) {
        let event = event.inline_command_result();
        if self
            .running
            .as_ref()
            .is_some_and(|(_, cancel)| cancel.is_cancelled())
            && !matches!(
                event,
                AgentEvent::Changed(_)
                    | AgentEvent::Checkpoint(_)
                    | AgentEvent::CheckpointWarning(_)
                    | AgentEvent::FilesReady
                    | AgentEvent::Result { .. }
                    | AgentEvent::CommandOutput { .. }
                    | AgentEvent::McpMedia(..)
                    | AgentEvent::GoalProgress { .. }
                    | AgentEvent::Delegated { .. }
                    | AgentEvent::Done
            )
        {
            return;
        }
        if matches!(
            event,
            AgentEvent::Delta(_)
                | AgentEvent::Answer(_)
                | AgentEvent::FinalAnswer(_)
                | AgentEvent::ReviewReport(_)
                | AgentEvent::Started(_)
                | AgentEvent::McpStarted(..)
                | AgentEvent::Plan(_)
                | AgentEvent::CodexTurnFinished(_)
                | AgentEvent::Failed(_)
        ) {
            self.retry_reason = None;
        }
        match event {
            AgentEvent::RuntimeRetry(reason) => self.retry_reason = Some(reason),
            AgentEvent::FilesReady => self.read_file_events(),
            AgentEvent::Delta(text) => {
                if let Some(i) = self.streaming {
                    self.layout.content_changed(i);
                }
                if let Some(row) = self.streaming.and_then(|i| self.messages.get_mut(i)) {
                    row.text.push_str(&text);
                } else {
                    self.streaming = Some(self.messages.len());
                    self.messages.push(Message {
                        role: Role::Assistant,
                        text,
                    });
                }
            }
            AgentEvent::FinalAnswer(message) => {
                self.update(AgentEvent::Answer(message));
                self.append_sources();
                self.final_reply = true;
                self.recovery = None;
            }
            AgentEvent::ReviewReport(report) => {
                let text = report.text(false);
                self.wire.push(ChatMessage::new("assistant", &text));
                self.messages.push(Message {
                    role: Role::Review(report),
                    text,
                });
                self.final_reply = true;
                self.recovery = None;
            }
            AgentEvent::Answer(message) => {
                let text = visible_text(&message.content, false);
                if let Some(at) = self.streaming.take() {
                    if text.is_empty() {
                        self.messages.remove(at);
                        if let Some(r) = &mut self.recovery {
                            r.shift_rows(at, false);
                        }
                        self.layout.selection_removed(at);
                        for folds in [&mut self.folded_code, &mut self.toggled_details] {
                            folds.remove(&at);
                            for (row, blocks) in folds.split_off(&at) {
                                folds.insert(row - 1, blocks);
                            }
                        }
                        if let Some(row) = &mut self.plan_row
                            && *row > at
                        {
                            *row -= 1;
                        }
                    } else {
                        self.layout.content_changed(at);
                        self.messages[at].text = text;
                    }
                } else if !text.is_empty() {
                    self.messages.push(Message {
                        role: Role::Assistant,
                        text,
                    });
                }
                self.wire.push(message);
            }
            AgentEvent::Thread(thread) => {
                if let Some(session) = &mut self.codex {
                    if session.thread.as_deref() != Some(&thread) {
                        self.goal = None;
                    }
                    session.thread = Some(thread);
                    session.fork = false;
                    session.through = None;
                    session.replay.clear();
                    session.legacy = None;
                }
            }
            AgentEvent::GoalProgress {
                thread,
                progress,
                report,
            } => {
                let owns_goal = match &self.codex {
                    Some(session) => !session.fork && session.thread == thread,
                    None => thread.is_none(),
                };
                if owns_goal {
                    self.goal = progress;
                    if report {
                        self.report_goal();
                    }
                }
            }
            AgentEvent::InternalPrompt(message) => {
                self.append_sources();
                self.wire.push(message);
            }
            AgentEvent::CodexDispatch { .. } | AgentEvent::SymbolQuery(_) => {} // Routed by the window.
            AgentEvent::CodexTurnStarted(turn) => {
                if let Some(sent) = self
                    .recovery
                    .as_mut()
                    .and_then(|r| r.native.as_mut())
                    .and_then(|n| n.sent.as_mut())
                {
                    sent.turn = Some(turn);
                }
            }
            AgentEvent::CodexStartRejected => {
                if let Some(native) = self.recovery.as_mut().and_then(|r| r.native.as_mut()) {
                    native.start_rejected();
                }
            }
            AgentEvent::CodexTurnFinished(turn) => self.record_codex_boundary(turn),
            AgentEvent::Sources(sources) => self.sources.extend(sources),
            AgentEvent::Models(models) => {
                self.codex_models = models;
                let supported = self.codex_model().map(|model| &model.efforts);
                let reset = supported.is_some_and(|levels| {
                    self.codex
                        .as_ref()
                        .and_then(|session| session.effort.as_ref())
                        .is_some_and(|effort| !levels.contains(effort))
                });
                if let Some(session) = &mut self.codex
                    && reset
                {
                    session.effort = None;
                }
            }
            AgentEvent::Estimate(tokens) => {
                self.estimate = tokens;
                self.usage = None;
            }
            AgentEvent::Usage(tokens, limit) => {
                if self.codex.as_ref().and_then(|s| s.model.as_ref()) == self.turn_model.as_ref() {
                    self.usage = Some((tokens, limit));
                }
            }
            AgentEvent::Compacted(prefix, summary) => {
                if prefix > 0 && prefix <= self.wire.len() {
                    self.archive_compacted_wire(prefix, summary);
                    self.usage = None;
                    self.estimate = self.wire.iter().map(transcript::cost).sum();
                }
            }
            AgentEvent::Patch(patch) => self.patch = patch,
            AgentEvent::Steered(text) => {
                if let Some(at) = self.pending.iter().position(|s| s == &text) {
                    self.pending.remove(at);
                }
                self.record_prompt(true);
                self.wire.push(ChatMessage::new("user", &text));
                self.messages.push(Message {
                    role: Role::User,
                    text,
                });
            }
            AgentEvent::Plan(text) => {
                if let Some(i) = self.plan_row {
                    self.layout.content_changed(i);
                }
                if let Some(row) = self.plan_row.and_then(|i| self.messages.get_mut(i)) {
                    row.text = text;
                } else {
                    self.plan_row = Some(self.messages.len());
                    self.messages.push(Message {
                        role: Role::Assistant,
                        text,
                    });
                }
            }
            AgentEvent::Changed(mut change) => {
                change.turn = Some(self.turn_start);
                self.changes.push(change);
            }
            AgentEvent::Checkpoint(changes) => {
                self.changes.extend(changes.into_iter().map(|mut c| {
                    c.turn = Some(self.turn_start);
                    c
                }))
            }
            AgentEvent::Log(id, text) => {
                if let Some(message) = self.running_tool(&id) {
                    if matches!(&message.role, Role::Tool(tool) if tool.history.mcp.is_some() || tool.call.name == resources::WATCH)
                    {
                        message.text = text;
                    } else {
                        message.text.push_str(&text);
                    }
                    if message.text.len() > FILE_LIMIT {
                        message.text = truncate(&message.text);
                    }
                }
            }
            AgentEvent::CommandOutput { id, preview, record } => {
                if let Some(i) = self.messages[self.turn_start.min(self.messages.len())..]
                    .iter()
                    .rposition(|m| matches!(&m.role, Role::Tool(t) if t.call.id == id && t.call.name == "run_command"))
                    .map(|i| i + self.turn_start)
                {
                    self.layout.content_changed(i);
                    let message = &mut self.messages[i];
                    message.text = preview;
                    if let Role::Tool(tool) = &mut message.role {
                        tool.history.log = record.map(Arc::new);
                    }
                }
            }
            AgentEvent::CommandResult(_) => unreachable!("normalized at the event boundary"),
            AgentEvent::CommandRead(id, read) => {
                if let Some(Message {
                    role: Role::Tool(tool),
                    ..
                }) = self.running_tool(&id)
                {
                    tool.history.command_read = Some(read);
                }
            }
            AgentEvent::ChildLinks(id, links) => {
                if let Some(Message {
                    role: Role::Tool(tool),
                    ..
                }) = self.running_tool(&id)
                {
                    tool.history.children = links;
                }
            }
            AgentEvent::Delegated {
                call,
                snapshot,
                cancel,
            } => self.update_delegation(&call, snapshot, cancel),
            AgentEvent::ChildUsage(..) => {}
            AgentEvent::Started(call) => {
                let before_answer = self.streaming.filter(|_| call.name == "web_search");
                let row = Message {
                    role: Role::Tool(Activity {
                        call,
                        status: ToolStatus::Running,
                        expanded: false,
                        history: Default::default(),
                    }),
                    text: String::new(),
                };
                if let Some(at) = before_answer {
                    self.messages.insert(at, row);
                    if let Some(r) = &mut self.recovery {
                        r.shift_rows(at, true);
                    }
                    self.layout.selection_inserted(at);
                    for folds in [&mut self.folded_code, &mut self.toggled_details] {
                        for (row, blocks) in folds.split_off(&at) {
                            folds.insert(row + 1, blocks);
                        }
                    }
                    self.streaming = Some(at + 1);
                    if let Some(plan) = &mut self.plan_row
                        && *plan >= at
                    {
                        *plan += 1;
                    }
                } else {
                    self.messages.push(row);
                }
            }
            AgentEvent::McpStarted(call, label) => {
                self.messages.push(Message {
                    role: Role::Tool(Activity {
                        call,
                        status: ToolStatus::Running,
                        expanded: false,
                        history: ActivityHistory {
                            mcp: Some(label),
                            ..Default::default()
                        },
                    }),
                    text: String::new(),
                });
            }
            AgentEvent::McpTools(tools) => {
                if let Some(recovery) = &mut self.recovery {
                    recovery.tools.extend(tools);
                    recovery.tools.sort_unstable();
                    recovery.tools.dedup();
                }
            }
            AgentEvent::McpMedia(id, media) => {
                if let Some(Message {
                    role: Role::Tool(tool),
                    ..
                }) = self.running_tool(&id)
                {
                    tool.history.media = Some(Arc::new(media));
                }
            }
            AgentEvent::McpInventory(text) => self.messages.push(Message {
                role: Role::Assistant,
                text,
            }),
            AgentEvent::Result {
                id,
                status,
                wire,
                output,
            } => {
                self.dismiss_resolved_elicitation(&id);
                self.record_effect_result(&id, status);
                if let Some(message) = self.running_tool(&id)
                    && let Role::Tool(tool) = &mut message.role
                {
                    tool.status = status;
                    if tool.call.name == "web_search" && tool.call.arguments == "null" {
                        tool.call.arguments = output.clone();
                    }
                    if tool.history.log.is_some() {
                        // The worker has already applied the preview for this result.
                    } else if tool.call.name == "run_command"
                        && !message.text.is_empty()
                        && (output.is_empty()
                            || !output.trim().contains('\n')
                                && (exit_code(&output).is_some()
                                    || status == ToolStatus::Failed
                                        && output.len() < 1024
                                        && !message.text.ends_with(&output)))
                    {
                        // Preserve streamed diagnostics when the runtime only returns
                        // an exit code, timeout, or output limit at completion.
                        if !output.is_empty() {
                            message.text = truncate(&format!(
                                "{}\n{output}",
                                message.text.trim_end_matches('\n')
                            ));
                        }
                    } else {
                        message.text = output;
                    }
                }
                if self.codex.is_none() && (wire.role == "tool" || wire.tool_call_id.is_some()) {
                    self.wire.push(wire);
                }
            }
            AgentEvent::Notice(text)
            | AgentEvent::CheckpointWarning(text)
            | AgentEvent::McpDiscovery(text) => {
                self.messages.push(Message {
                    role: Role::Notice,
                    text,
                });
            }
            AgentEvent::Failed(text) => self.record_failure(text),
            AgentEvent::Done => {
                self.read_file_events();
                self.file_events = None;
                if self.codex.is_none()
                    && self.goal_commands.is_some()
                    && let Some(goal) = &mut self.goal
                    && goal.active()
                    && !self
                        .running
                        .as_ref()
                        .is_some_and(|(_, cancel)| cancel.is_cancelled())
                {
                    goal.block(t!("agent-goal-stopped"));
                }
                self.finish_recovery();
                self.running = None;
                self.cancel();
            }
        }
    }

    pub(super) fn running_tool(&mut self, id: &str) -> Option<&mut Message> {
        let i = self.messages.iter().rposition(|message| {
            matches!(&message.role, Role::Tool(tool) if tool.call.id == id && tool.status == ToolStatus::Running)
        })?;
        self.layout.content_changed(i);
        self.messages.get_mut(i)
    }

    pub(super) fn append_sources(&mut self) {
        if self.sources.is_empty() {
            return;
        }
        self.sources.sort();
        self.sources.dedup();
        let mut section = format!("**{}**", t!("agent-sources"));
        section.push('\n');
        for (title, url) in self.sources.drain(..) {
            let title = title.replace(['[', ']', '\n', '\r'], " ");
            let url = url.replace('<', "%3C").replace('>', "%3E");
            section.push_str(&format!("\n- [{title}](<{url}>)"));
        }
        if let Some(Message {
            role: Role::Assistant,
            text,
        }) = self.messages.last_mut()
        {
            text.push_str("\n\n");
            text.push_str(&section);
        } else {
            self.messages.push(Message {
                role: Role::Assistant,
                text: section,
            });
        }
    }
}
