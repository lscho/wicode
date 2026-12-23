//! Apply turn events to the visible chat and its recovery state.
use super::*;

impl AgentEvent {
    pub(super) fn saves_chat(&self) -> bool {
        matches!(
            self,
            Self::Answer(_)
                | Self::FinalAnswer(_)
                | Self::AwaitingChildren(_)
                | Self::Rechecking(_)
                | Self::ReviewReport(_)
                | Self::McpTools(_)
                | Self::McpDiscovery(_)
                | Self::McpInventory(_)
                | Self::GoalProgress { .. }
                | Self::InternalPrompt(_)
                | Self::Plan(_)
                | Self::Delegated { .. }
                | Self::Changed(_)
                | Self::Checkpoint(_)
                | Self::CheckpointWarning(_)
                | Self::FilesReady
                | Self::Result { .. }
                | Self::Steered(_)
                | Self::Failed(_)
                | Self::Compacted(..)
                | Self::Done
        )
    }
}

impl AgentChat {
    pub(super) fn update(&mut self, event: AgentEvent) {
        let event = event.inline_command_result();
        let tool_changed = matches!(
            event,
            AgentEvent::Started(_)
                | AgentEvent::McpStarted(..)
                | AgentEvent::Result { .. }
                | AgentEvent::Delegated { .. }
        );
        let awaiting_children = matches!(&event, AgentEvent::AwaitingChildren(_));
        let provisional = awaiting_children || matches!(&event, AgentEvent::Rechecking(_));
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
                | AgentEvent::ModelActivity(_)
                | AgentEvent::Answer(_)
                | AgentEvent::FinalAnswer(_)
                | AgentEvent::AwaitingChildren(_)
                | AgentEvent::Rechecking(_)
                | AgentEvent::ReviewReport(_)
                | AgentEvent::Started(_)
                | AgentEvent::McpStarted(..)
                | AgentEvent::Plan(_)
                | AgentEvent::Failed(_)
        ) {
            self.retry_reason = None;
        }
        match event {
            AgentEvent::ReviewingCommand(active) => self.progress.reviewing = active,
            AgentEvent::ModelActivity(phase) => self.progress.model = Some(phase),
            AgentEvent::ModelRetry(reason) => self.retry_reason = Some(reason),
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
                        text: text.into(),
                    });
                }
                if self.output_pending
                    && let Some(i) = self.streaming
                    && !history::row_blocks(&self.messages[i], true, false).is_empty()
                {
                    self.output_pending = false;
                }
            }
            AgentEvent::FinalAnswer(message) => {
                self.update(AgentEvent::Answer(message));
                self.output_pending = false;
                self.append_sources();
                if let Some(recovery) = self.recovery.as_mut().filter(|r| r.hooks.after.is_some()) {
                    recovery.hooks.after_ready = true;
                } else {
                    self.final_reply = true;
                    self.recovery = None;
                }
            }
            AgentEvent::ReviewReport(report) => {
                let text = report.text(false);
                self.wire.push(ChatMessage::new("assistant", &text));
                self.messages.push(Message {
                    role: Role::Review(report),
                    text: text.into(),
                });
                self.final_reply = true;
                self.output_pending = false;
                self.recovery = None;
            }
            AgentEvent::Answer(message)
            | AgentEvent::AwaitingChildren(message)
            | AgentEvent::Rechecking(message) => {
                // More output can follow a tool call, child result, or another model request.
                self.output_pending = true;
                self.progress.model = None;
                self.progress.children = awaiting_children;
                let text = if provisional {
                    String::new()
                } else {
                    visible_text(&message.content, false)
                };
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
                        self.messages[at].text = text.into();
                    }
                } else if !text.is_empty() {
                    self.messages.push(Message {
                        role: Role::Assistant,
                        text: text.into(),
                    });
                }
                self.wire.push(message);
            }
            AgentEvent::GoalProgress { progress, report } => {
                if progress
                    .as_ref()
                    .is_some_and(|goal| goal.status == "complete")
                    && let Some(recovery) = &mut self.recovery
                    && recovery.hooks.after.is_some()
                {
                    recovery.hooks.after_ready = true;
                }
                self.goal = progress;
                if report {
                    self.report_goal();
                }
            }
            AgentEvent::InternalPrompt(message) => {
                self.append_sources();
                self.wire.push(message);
            }
            AgentEvent::SymbolQuery(_) | AgentEvent::DiagnosticsQuery(_) => {} // Routed by the window.
            AgentEvent::Sources(sources) => self.sources.extend(sources),
            AgentEvent::Estimate(tokens) => {
                self.progress.model = None;
                self.progress.children = false;
                self.estimate = tokens;
                self.usage = None;
            }
            AgentEvent::Usage(tokens) => {
                self.usage = Some(tokens);
            }
            AgentEvent::Compacted(prefix, summary) => {
                if prefix > 0 && prefix <= self.wire.len() {
                    self.archive_compacted_wire(prefix, summary);
                    self.usage = None;
                    self.estimate = self.wire.iter().map(transcript::cost).sum();
                }
            }
            AgentEvent::Steered(text) => {
                if let Some(at) = self.pending.iter().position(|s| s == &text) {
                    self.pending.remove(at);
                }
                self.record_prompt(true);
                self.wire.push(ChatMessage::new("user", &text));
                self.messages.push(Message {
                    role: Role::User,
                    text: text.into(),
                });
            }
            AgentEvent::Plan(text) => {
                // The immediate update_plan call already has a visible checklist.
                // Preserve its id and receipt on the wire, without a duplicate row.
                if matches!(self.messages.last().map(|m| &m.role),
                    Some(Role::Tool(t)) if t.call.name=="update_plan" && t.status==ToolStatus::Running)
                {
                    self.messages.pop();
                    self.layout.selection_removed(self.messages.len());
                }
                if let Some(i) = self.plan_row {
                    self.layout.content_changed(i);
                }
                if let Some(row) = self.plan_row.and_then(|i| self.messages.get_mut(i)) {
                    row.text = text.into();
                } else {
                    self.plan_row = Some(self.messages.len());
                    self.messages.push(Message {
                        role: Role::Tool(Activity {
                            call: ai::ToolCall {
                                id: sessions::new_id(),
                                name: "task_plan".into(),
                                arguments: "{}".into(),
                            },
                            status: ToolStatus::Done,
                            expanded: false,
                            history: Default::default(),
                        }),
                        text: text.into(),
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
                        message.text = text.into();
                    } else {
                        message.text.push_str(&text);
                    }
                    if message.text.len() > FILE_LIMIT {
                        message.text = truncate(&message.text).into();
                    }
                }
            }
            AgentEvent::CommandOutput {
                id,
                preview,
                record,
            } => {
                if let Some(i) = self.messages[self.turn_start.min(self.messages.len())..]
                    .iter()
                    .rposition(
                        |m| matches!(&m.role, Role::Tool(t) if t.call.id == id && t.is_command()),
                    )
                    .map(|i| i + self.turn_start)
                {
                    self.layout.content_changed(i);
                    let message = &mut self.messages[i];
                    message.text = preview.into();
                    if let Role::Tool(tool) = &mut message.role {
                        tool.history.log = record.map(Arc::new);
                    }
                }
            }
            AgentEvent::CommandResult(_) => unreachable!("normalized at the event boundary"),
            AgentEvent::Delegated {
                call,
                snapshot,
                control,
            } => self.update_delegation(&call, snapshot, control),
            AgentEvent::ChildUsage(..) | AgentEvent::ChildGuidanceSkipped(_) => {}
            AgentEvent::Started(call) => {
                let before_answer = self.streaming.filter(|_| call.name == "web_search");
                let row = Message {
                    role: Role::Tool(Activity {
                        call,
                        status: ToolStatus::Running,
                        expanded: false,
                        history: Default::default(),
                    }),
                    text: String::new().into(),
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
                    text: String::new().into(),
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
                text: text.into(),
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
                    } else if tool.is_command()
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
                            ))
                            .into();
                        }
                    } else {
                        message.text = output.into();
                    }
                }
                if wire.role == "tool" || wire.tool_call_id.is_some() {
                    self.wire.push(wire);
                }
            }
            AgentEvent::Notice(text)
            | AgentEvent::CheckpointWarning(text)
            | AgentEvent::McpDiscovery(text) => {
                self.messages.push(Message {
                    role: Role::Notice,
                    text: text.into(),
                });
            }
            AgentEvent::Failed(text) => self.record_failure(text),
            AgentEvent::Done => {
                self.read_file_events();
                self.file_events = None;
                if self.goal_commands.is_some()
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
        if tool_changed {
            self.refresh_tool_progress();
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
        }) = self
            .messages
            .last_mut()
            .filter(|row| row.text.object().is_none())
        {
            text.push_str("\n\n");
            text.push_str(&section);
        } else {
            self.messages.push(Message {
                role: Role::Assistant,
                text: section.into(),
            });
        }
    }
}
