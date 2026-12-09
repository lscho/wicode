//! Agent panel controls, turn submission and editor event routing.
use super::*;

impl App {
    /// Agent 模块是否可用：配置了模型即可。
    pub(crate) fn agent_enabled(&self) -> bool {
        self.editor.root().is_some()
            || self.agent.chat.running()
            || self.other_agent_activity().0 > 0
            || self
                .agent_service()
                .and_then(Endpoint::from_service)
                .is_some()
    }

    /// 打开或关闭智能助手标签：关闭时与终端面板的标签一样，面板里还有别的辅助标签就换过去，
    /// 否则收起面板。
    pub(crate) fn toggle_agent(&mut self) {
        if self.agent.in_panel {
            self.agent.chat.layout.copy_pending = None;
            self.agent.open = false;
            self.agent.in_panel = false;
            if matches!(
                self.focus,
                crate::app::Focus::AgentInput | crate::app::Focus::AgentHistory
            ) {
                self.focus = crate::app::Focus::Editor;
            }
            let dock = self.aux_tab_dock(crate::app::AuxTab::Agent);
            self.after_aux_tab_closed(dock);
        } else {
            self.show_agent_tab();
        }
    }

    /// 打开或关闭下拉菜单。
    pub(crate) fn toggle_agent_menu(&mut self, kind: AgentMenuKind) {
        if kind == AgentMenuKind::Model
            && self.agent.chat.codex.is_none()
            && self.agent_models().is_empty()
        {
            let provider = self
                .agent_service()
                .and_then(|service| service.provider)
                .map(|p| p.name.clone());
            let setting = if let Some(provider) = provider {
                self.settings.ai_provider = Some(provider);
                self.refresh_ai_settings_rows();
                crate::layout::Setting::AiFetchModels
            } else if self.config.ai_providers.is_empty() {
                crate::layout::Setting::AiProviderAdd
            } else {
                crate::layout::Setting::AiProjectProvider
            };
            self.show_setting(setting);
            return;
        }
        self.agent.search = None;
        self.agent.menu_scroll = 0;
        if kind == AgentMenuKind::Sessions {
            self.refresh_agent_chats();
        }
        self.agent.menu = match self.agent.menu {
            Some(menu) if menu.kind == kind => None,
            _ => Some(AgentMenu { kind }),
        };
        self.request_redraw();
    }

    /// 取消时把等待中的审批按拒绝处理，免得后台线程一直等。
    pub(super) fn drop_approval(&mut self) {
        if let Some(approval) = self.agent.chat.approval.take() {
            settle_approval(approval.ticket, Decision::Deny);
        }
        self.agent.chat.restore_question_draft();
    }

    /// 清空对话记录。
    #[cfg(test)]
    pub(crate) fn clear_agent(&mut self) {
        self.new_agent_chat(false);
    }

    /// 停止正在进行的对话：输入框右端的按钮在模型回答时变成「停止」。
    pub(crate) fn stop_agent(&mut self) {
        if self.cancel_model_loading() {
            return;
        }
        self.end_agent_session();
        self.request_redraw();
    }

    /// 对话占用的上下文：消息条数、估算的 token 数（含还没提交的输入）和上限。
    pub(crate) fn agent_context(&self) -> ContextUsage {
        let (used, limit) = self.agent.chat.usage.unwrap_or_else(|| {
            let estimate = if self.agent.chat.estimate == 0 && self.agent.chat.wire.is_empty() {
                self.agent
                    .chat
                    .messages
                    .iter()
                    .map(|m| estimate_tokens(&m.text))
                    .sum()
            } else {
                self.agent.chat.estimate
            };
            (estimate, None)
        });
        let (limit, fallback) = if self.agent.chat.codex.is_some() {
            (limit, 0)
        } else {
            (
                self.agent_service()
                    .and_then(|service| service.context_window()),
                HISTORY_TOKENS,
            )
        };
        ContextUsage {
            messages: self.agent.chat.messages.len(),
            tokens: used + estimate_tokens(self.agent.chat.input.text()),
            limit: limit.unwrap_or(fallback),
            known_limit: limit.is_some(),
        }
    }

    /// Reload skills from the current workspace.
    pub(crate) fn refresh_agent_skills(&mut self) {
        self.agent.chat.skills = if self.check_agent_worktree().is_ok() {
            crate::app::agent_skills::discover(self.agent_root())
        } else {
            Vec::new()
        };
        if self.agent.chat.codex.is_some() {
            self.agent.chat.skills.retain(|skill| skill.tools.is_none());
        }
    }

    /// 回答等待中的审批：放行或拒绝。
    pub(crate) fn answer_agent_approval(&mut self, allow: bool) {
        if allow
            && let Some(request) = self
                .agent
                .chat
                .approval
                .as_ref()
                .and_then(|a| a.elicitation.as_ref())
        {
            if request.cancelled() {
                self.cancel_elicitation();
                return;
            }
            if request.browser().is_some_and(|browser| !browser.reviewed) {
                self.review_agent_approval();
                return;
            }
        }
        let form = if allow {
            let chat = &mut self.agent.chat;
            chat.approval
                .as_mut()
                .and_then(|a| a.elicitation.as_mut()?.form_mut())
                .map(|form| form.advance(chat.input.text()))
        } else {
            None
        };
        let form_answer = match form {
            Some(Ok(elicitation::Next::Draft(draft))) => {
                self.set_form_input(&draft);
                return;
            }
            Some(Ok(elicitation::Next::Answer(content))) => Some(content),
            Some(Err(error)) => {
                self.notify(crate::app::NoticeKind::Warning, error);
                self.focus = crate::app::Focus::AgentInput;
                return;
            }
            None => None,
        };
        if allow
            && form_answer.is_none()
            && self
                .agent
                .chat
                .approval
                .as_ref()
                .is_some_and(Approval::needs_text)
            && self.agent.chat.input.text().trim().is_empty()
        {
            self.focus = crate::app::Focus::AgentInput;
            self.request_redraw();
            return;
        }
        if allow
            && form_answer.is_none()
            && self
                .agent
                .chat
                .approval
                .as_ref()
                .is_some_and(|a| a.tool == "mcp_form")
            && !Json::parse(self.agent.chat.input.text()).is_some_and(|j| j.as_object().is_some())
        {
            self.notify(
                crate::app::NoticeKind::Warning,
                t!("agent-form-json").to_owned(),
            );
            return;
        }
        let Some(approval) = self.agent.chat.approval.take() else {
            return;
        };
        if allow && let Err(error) = self.agent.chat.authorize_effect(&approval, true) {
            settle_approval(approval.ticket, Decision::Error(error.to_string()));
            self.agent_store_error(error);
            return;
        }
        let decision = match (allow, approval.edit.as_deref()) {
            (false, _) => Decision::Deny,
            (true, _) if approval.needs_text() => {
                let text =
                    form_answer.unwrap_or_else(|| self.agent.chat.input.text().trim().to_owned());
                self.agent.chat.input.set_text("");
                Decision::Text(text)
            }
            (true, Some(edit)) => self.apply_open_agent_edit(edit),
            (true, None) if approval.opens_url() => {
                let address = approval
                    .elicitation
                    .as_ref()
                    .and_then(|request| request.browser())
                    .map(elicitation::Browser::address)
                    .or_else(|| approval.detail.lines().last());
                match address.and_then(|url| crate::system::open_url(url).err()) {
                    Some(error) => {
                        self.notify(crate::app::NoticeKind::Error, error.to_string());
                        Decision::Deny
                    }
                    None => Decision::Allow,
                }
            }
            (true, None) => Decision::Allow,
        };
        self.agent.chat.restore_question_draft();
        settle_approval(approval.ticket, decision);
        self.request_redraw();
    }

    /// 后台请求审批：记下这次调用并重绘；这一轮已经结束时直接拒绝，不让后台一直等。
    pub(crate) fn agent_approval(&mut self, id: u64, ticket: u64, request: ApprovalRequest) {
        if request
            .elicitation
            .as_ref()
            .is_some_and(elicitation::Request::cancelled)
        {
            settle_approval(ticket, Decision::Cancel);
            return;
        }
        let visible = self.agent.chat.owns_turn(id);
        let approval = Approval {
            call_id: request.call_id,
            ticket,
            tool: request.tool,
            title: request.title,
            detail: request.detail,
            choices: request.choices,
            diff: request.diff,
            edit: request.edit,
            elicitation: request.elicitation,
        };
        if self.answer_by_permission(id, &approval, visible) {
            return;
        }
        let needs_text = approval.needs_text();
        let form_draft = approval
            .elicitation
            .as_ref()
            .and_then(elicitation::Request::draft);
        let Some((title, session)) = self
            .with_agent_turn(id, |chat| {
                if chat
                    .running
                    .as_ref()
                    .is_some_and(|(_, cancel)| cancel.is_cancelled())
                {
                    return None;
                }
                if let Some(previous) = chat.approval.replace(approval) {
                    settle_approval(previous.ticket, Decision::Deny);
                }
                chat.restore_question_draft();
                if needs_text {
                    chat.reply_draft =
                        Some(std::mem::replace(&mut chat.input, TextField::multiline()));
                    if let Some(draft) = &form_draft {
                        chat.input.set_text(draft);
                        chat.input.set_caret(draft.len(), false);
                    }
                }
                Some((chat.title(), chat.session_id().to_owned()))
            })
            .flatten()
        else {
            settle_approval(ticket, Decision::Deny);
            return;
        };
        if visible {
            self.agent.menu = None;
            if needs_text {
                self.focus = crate::app::Focus::AgentInput;
            }
        } else if !self.split_agent_sessions().any(|id| id == session) {
            self.notify(
                crate::app::NoticeKind::Info,
                if needs_text {
                    t!("agent-background-question", title = title)
                } else {
                    t!("agent-background-approval", title = title)
                },
            );
        }
        self.request_redraw();
    }

    pub(in crate::app) fn activate_agent_history(&mut self, index: usize) {
        use crate::layout::agent::HistoryAction;
        if !self.agent_hits_current() {
            return;
        }
        let Some((_, action)) = self.hits.agent.history.get(index).cloned() else {
            return;
        };
        match action {
            HistoryAction::Latest => {
                self.agent.chat.layout.follow_latest();
                self.agent.chat.scroll = 0.0;
            }
            HistoryAction::PreviousMatch => self.step_agent_match(true),
            HistoryAction::NextMatch => self.step_agent_match(false),
            HistoryAction::CloseSearch => self.agent.chat.layout.search = None,
            HistoryAction::Retry => {
                if let Err(error) = self.retry_agent() {
                    self.notify(crate::app::NoticeKind::Warning, error);
                }
            }
            HistoryAction::RetryDetails => {
                if let Some(reason) = self.agent.chat.retry_reason.clone() {
                    self.show_agent_detail(t!("agent-runtime-retrying"), &reason, "txt");
                }
            }
            HistoryAction::GoalDetails => {
                if let Some(goal) = self.agent.chat.goal_progress() {
                    let detail = goal.details();
                    self.show_agent_detail(t!("agent-goal-label"), &detail, "goal.txt");
                }
            }
            HistoryAction::TableScroll(key) => self.press_agent_table(key),
            HistoryAction::Review => self.review_agent_approval(),
            HistoryAction::Approval(allow) => self.answer_agent_approval(allow),
            HistoryAction::ElicitationCancel => self.cancel_elicitation(),
            HistoryAction::FormBack => self.back_elicitation(),
            HistoryAction::FormOptions => self.page_elicitation_options(),
            HistoryAction::Answer(ticket, index) => self.choose_answer(ticket, index),
            HistoryAction::EditPrompt(row) => {
                if let Err(e) = self.edit_agent_prompt(row) {
                    self.notify(crate::app::NoticeKind::Warning, e);
                }
            }
            HistoryAction::TurnChanges(turn) => {
                if let Err(e) = self.review_agent_turn_at(Some(turn)) {
                    self.notify(crate::app::NoticeKind::Warning, e);
                }
            }
            HistoryAction::ToggleCode(row, block) | HistoryAction::ToggleDetails(row, block, _) => {
                let chat = &mut self.agent.chat;
                if row < chat.messages.len() {
                    chat.layout.keep_header(row, chat.scroll, chat.scroll_max);
                    let folds = if matches!(action, HistoryAction::ToggleDetails(..)) {
                        &mut chat.toggled_details
                    } else {
                        &mut chat.folded_code
                    };
                    let blocks = folds.entry(row).or_default();
                    if !blocks.insert(block) {
                        blocks.remove(&block);
                        if blocks.is_empty() {
                            folds.remove(&row);
                        }
                    }
                    self.save_agent_chat();
                }
            }
            HistoryAction::OpenCode {
                row,
                block,
                text,
                language,
            } => {
                let title = t!("agent-history-block", message = row + 1, block = block + 1);
                let name = winc_syntax::fence(&language)
                    .and_then(|lang| {
                        lang.extensions
                            .first()
                            .map(|ext| format!("code.{ext}"))
                            .or_else(|| lang.file_names.first().map(|name| name.to_string()))
                    })
                    .unwrap_or_else(|| "output.txt".into());
                self.show_agent_detail(&title, &text, &name);
            }
            HistoryAction::Toggle(index) => {
                self.agent.chat.layout.keep_header(
                    index,
                    self.agent.chat.scroll,
                    self.agent.chat.scroll_max,
                );
                if let Some(Message {
                    role: Role::Tool(tool),
                    ..
                }) = self.agent.chat.messages.get_mut(index)
                {
                    tool.expanded = !tool.expanded;
                    self.save_agent_chat();
                }
            }
            HistoryAction::ToggleGroup(row) => {
                let chat = &mut self.agent.chat;
                if let Some(group) = chat.layout.groups.at(row).filter(|g| g.start == row)
                    && let Some(Message {
                        role: Role::Tool(tool),
                        ..
                    }) = chat.messages.get_mut(row)
                {
                    tool.history.group_open = Some(!tool.history.group_open.unwrap_or(group.open));
                    chat.layout.keep_header(row, chat.scroll, chat.scroll_max);
                    self.save_agent_chat();
                }
            }
            HistoryAction::Copy(_, text) => self.finish_agent_copy(text.to_string()),
            HistoryAction::CopyLog(row) => self.read_agent_log(row, false),
            HistoryAction::OpenLog(row) => self.read_agent_log(row, true),
            HistoryAction::CopyMessage(row) => {
                if let Some(message) = self.agent.chat.messages.get(row) {
                    let text = if matches!(message.role, Role::Assistant | Role::Partial) {
                        visible_text(&message.text, self.agent.chat.streaming == Some(row))
                    } else {
                        message.text.clone()
                    };
                    self.finish_agent_copy(text);
                }
            }
            HistoryAction::Image(path) => self.open_agent_image(&path),
            HistoryAction::Media(row, index) => self.open_agent_media(row, index),
            HistoryAction::SentImage(row, index) => self.open_sent_image(row, index),
            HistoryAction::SentImageSource(row, index) => self.open_sent_image_source(row, index),
            HistoryAction::Link(url) => {
                if url.starts_with("winc-review:") {
                    self.open_review_location(&url);
                } else if url.starts_with(resources::LINK) {
                    self.follow_mcp_resource(&url);
                } else if let Some(thread) = url.strip_prefix(codex::children::LINK) {
                    self.open_agent_child(thread);
                } else if let Some(child) = url.strip_prefix(delegation::LINK) {
                    self.open_delegated_history(child);
                } else if url.starts_with("https://") || url.starts_with("http://") {
                    if let Err(error) = crate::system::open_url(&url) {
                        self.notify(crate::app::NoticeKind::Error, error.to_string());
                    }
                } else if self.check_agent_worktree().is_ok()
                    && let Some(root) = self.agent_root()
                    && let Some((path, pos)) = context::file_link(root, &url)
                {
                    self.open_path_then(&path, move |app| {
                        if let Some(pos) = pos {
                            app.go_to_target(pos);
                        }
                    });
                }
            }
            HistoryAction::ReviewControl(url) => self.apply_review_control(&url),
            HistoryAction::CancelChild(id) => self.cancel_delegated_child(&id),
        }
        self.request_redraw();
    }

    /// 可用的工具：技能可以限定只给其中几个。
    pub(crate) fn agent_tools(&self, skill: Option<&Skill>) -> Vec<ToolDef> {
        let mut all = tool_defs();
        if self.agent.chat.codex.is_none()
            && self
                .agent_root()
                .is_some_and(|root| !winc_backend::is_remote(root))
        {
            all.extend(delegation::definitions());
        }
        match skill.and_then(|skill| skill.tools.as_ref()) {
            Some(allowed) => all
                .into_iter()
                .filter(|tool| allowed.iter().any(|name| name == tool.name.as_ref()))
                .collect(),
            None => all,
        }
    }

    /// 提交输入框中的问题。
    pub(crate) fn submit_agent(&mut self) {
        self.sync_agent_project();
        if self.loading_agent_context() {
            return;
        }
        let typed = self.agent.chat.input.text().trim().to_owned();
        if self
            .agent
            .chat
            .approval
            .as_ref()
            .is_some_and(Approval::needs_text)
        {
            self.answer_agent_approval(true);
            return;
        }
        if typed.is_empty() || self.agent_skill_awaits_task() {
            return;
        }
        if self.agent_local_command(&typed) {
            return;
        }
        self.start_agent_request(typed, false);
    }

    pub(super) fn start_agent_request(&mut self, typed: String, retry: bool) {
        self.start_agent_request_from(typed, retry, None, true);
    }

    pub(super) fn start_agent_action(&mut self, typed: &str) {
        self.sync_agent_project();
        self.start_agent_request_from(typed.to_owned(), false, None, false);
    }

    pub(super) fn start_review_again(&mut self, typed: String, baseline: &str) {
        self.start_agent_request_from(typed, false, Some(baseline), false);
    }

    pub(super) fn start_agent_request_from(
        &mut self,
        typed: String,
        retry: bool,
        baseline: Option<&str>,
        consume_input: bool,
    ) {
        if let Err(e) = self.check_agent_worktree() {
            self.notify(crate::app::NoticeKind::Warning, e);
            return;
        }
        let action = match codex::action(&typed) {
            Ok(action) => action,
            Err(error) => {
                self.notify(crate::app::NoticeKind::Warning, error);
                return;
            }
        };
        let goal_action = match &action {
            Some(codex::Action::Goal(request)) => Some(request),
            _ => None,
        };
        let builtin = self.agent.chat.codex.is_none();
        let recovering_goal = builtin
            && self.agent.chat.recovery.as_ref().is_some_and(|recovery| {
                recovery
                    .tools
                    .iter()
                    .any(|tool| tool == goals::builtin::TOOL)
            });
        let builtin_goal = if retry && recovering_goal {
            Some(&goals::Request::Resume)
        } else {
            goal_action.filter(|_| builtin)
        };
        if let Some(request) = builtin_goal.filter(|request| !request.starts_run()) {
            self.manage_builtin_goal(request, consume_input);
            return;
        }
        match self.require_model_history(|| model_loading::Operation::Request {
            text: typed.clone(),
            retry,
            baseline: baseline.map(str::to_owned),
            consume_input,
        }) {
            Ok(true) => return,
            Ok(false) => {}
            Err(error) => {
                self.agent_store_error(error);
                return;
            }
        }
        if self.agent.chat.running() {
            if let Some(request) = goal_action.filter(|_| !builtin)
                && self
                    .agent
                    .chat
                    .goal_commands
                    .as_ref()
                    .is_some_and(|tx| tx.send(request.clone()).is_ok())
            {
                if consume_input {
                    self.agent.chat.input.set_text("");
                }
                self.save_agent_chat();
                self.request_redraw();
                return;
            }
            if action.is_some() || builtin_goal.is_some() {
                self.notify(
                    crate::app::NoticeKind::Warning,
                    t!("agent-action-busy").to_owned(),
                );
                return;
            }
            let feedback = self.agent.chat.diff_feedback();
            let followup = format!("{typed}{feedback}");
            if self
                .agent
                .chat
                .steering
                .as_ref()
                .is_some_and(|tx| tx.send(followup.clone()).is_ok())
            {
                self.agent.chat.pending.push(followup);
                self.agent.chat.diff_comments.clear();
                if consume_input {
                    self.agent.chat.input.set_text("");
                }
                self.save_agent_chat();
            }
            self.request_redraw();
            return;
        }
        if self.agent.chat.codex.is_none() && self.agent_root().is_some_and(winc_backend::is_remote)
        {
            self.notify(
                crate::app::NoticeKind::Warning,
                t!("agent-local-only").to_owned(),
            );
            return;
        }
        let resume_builtin = builtin_goal == Some(&goals::Request::Resume);
        let preserve_turn = retry || resume_builtin && recovering_goal;
        if builtin_goal.is_some() && self.agent_root().is_none() {
            self.notify(
                crate::app::NoticeKind::Warning,
                t!("agent-workspace-needed").to_owned(),
            );
            return;
        }
        if builtin_goal.is_some()
            && self
                .agent
                .chat
                .recovery
                .as_ref()
                .is_some_and(|r| r.pending.is_some())
        {
            if !resume_builtin {
                self.notify(
                    crate::app::NoticeKind::Warning,
                    t!("agent-goal-pending-effect").to_owned(),
                );
            } else if let Err(error) = self.retry_agent() {
                self.notify(crate::app::NoticeKind::Warning, error);
            }
            return;
        }
        let prepared_goal = match builtin_goal
            .map(|request| {
                AgentGoalProgress::start_builtin(request, self.agent.chat.goal_progress())
            })
            .transpose()
        {
            Ok(goal) => goal,
            Err(error) => {
                self.notify(crate::app::NoticeKind::Warning, error);
                return;
            }
        };
        let service = self.agent_service();
        let endpoint = service.and_then(Endpoint::from_service);
        let key_reference = service
            .and_then(|service| service.key_reference())
            .map(str::to_owned);
        let builtin_mcp = if self.agent.chat.codex.is_none() {
            mcp::Action::from(action.as_ref())
        } else {
            None
        };
        let starts_goal =
            goal_action.is_some_and(goals::Request::starts_run) || prepared_goal.is_some();
        let management = builtin_mcp.is_some() || goal_action.is_some() && !starts_goal;
        let (goal_tx, mut goal_rx) = if starts_goal {
            let (tx, rx) = std::sync::mpsc::channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        if endpoint.is_none() && self.agent.chat.codex.is_none() && builtin_mcp.is_none() {
            self.notify(
                crate::app::NoticeKind::Warning,
                t!("agent-not-configured").to_owned(),
            );
            return;
        }
        self.refresh_agent_skills();
        let plan = typed.starts_with("/plan ");
        let web = typed.starts_with("/web ");
        let profile = match self.agent_permission() {
            Ok(profile) => profile,
            Err(error) => {
                self.notify(crate::app::NoticeKind::Warning, error);
                return;
            }
        };
        let scope = permissions::Scope::new(profile, plan);
        let (action, review_target) = review::route(self.agent.chat.codex.is_some(), action);
        let review = review_target.map(|target| {
            review::Request::from_chat(
                target,
                &self.agent.chat,
                self.config.git_path.clone(),
                retry,
                baseline,
            )
        });
        if review.is_some() && self.agent_root().is_none() {
            self.notify(
                crate::app::NoticeKind::Warning,
                t!("agent-workspace-needed").to_owned(),
            );
            return;
        }
        if self.agent.chat.codex.is_none()
            && (action.is_some() && builtin_mcp.is_none() && prepared_goal.is_none()
                || web
                    && !endpoint
                        .as_ref()
                        .is_some_and(|e| e.protocol == winc_config::AiProtocol::Responses))
        {
            self.notify(
                crate::app::NoticeKind::Warning,
                t!("agent-runtime-required").to_owned(),
            );
            return;
        }
        let (input, skill) = if preserve_turn || management {
            (String::new(), None)
        } else if let Some(goal) = &prepared_goal {
            (goal.objective.clone(), None)
        } else if review.is_some() {
            (typed.clone(), None)
        } else {
            let (input, selected) = skill_command(
                &self.agent.chat.skills,
                typed
                    .strip_prefix("/plan ")
                    .or_else(|| typed.strip_prefix("/web "))
                    .unwrap_or(&typed),
            );
            (
                input,
                selected
                    .and_then(|index| self.agent.chat.skills.get(index))
                    .cloned(),
            )
        };
        let skill = skill.as_ref();
        let reservation = match (self.agent.chat.active_worktree(), self.editor.root()) {
            (Some(tree), Some(project)) => match tree.reserve(project) {
                Ok(guard) => Some(guard),
                Err(error) => {
                    self.notify(crate::app::NoticeKind::Warning, error);
                    return;
                }
            },
            _ => None,
        };
        let native = self
            .agent
            .chat
            .recovery
            .as_ref()
            .and_then(|r| r.native.as_ref());
        let context = if preserve_turn
            || review.is_some()
            || management
            || starts_goal && (!builtin || resume_builtin)
            || matches!(
                action,
                Some(codex::Action::Account(_) | codex::Action::Review(_))
            ) {
            context::Context::default()
        } else {
            match self.collect_agent_context(&input, self.agent.chat.codex.is_some()) {
                Ok(context) => context,
                Err(e) => {
                    self.notify(crate::app::NoticeKind::Error, e);
                    return;
                }
            }
        };
        let instruction = if plan {
            "Plan this task. Inspect the project read-only and return the plan for review.\n"
        } else if web {
            "Search the web and cite the sources you used.\n"
        } else {
            ""
        };
        let feedback = if !preserve_turn
            && (action.is_none() || prepared_goal.is_some() && !resume_builtin)
            && review.is_none()
        {
            self.agent.chat.diff_feedback()
        } else {
            String::new()
        };
        let mut prompt = if retry && let Some(native) = native {
            let Some(m) = self
                .agent
                .chat
                .wire
                .get(native.wire)
                .filter(|m| m.role == "user")
            else {
                self.notify(
                    crate::app::NoticeKind::Error,
                    t!("agent-retry-runtime-history").to_owned(),
                );
                return;
            };
            m.content.clone()
        } else if let Some(goal) = &prepared_goal {
            format!(
                "{}{feedback}{}",
                goal.instruction(resume_builtin),
                context.text
            )
        } else {
            format!("{instruction}{input}{feedback}{}", context.text)
        };
        if !retry
            && self.agent.chat.codex.is_some()
            && let Some(skill) = skill
        {
            prompt.push_str(&format!(
                "\n\nSelected skill: {}\n{}",
                skill.name, skill.body
            ));
        }
        let root = self.agent_root().map(Path::to_path_buf);
        let retry_delivery = native.filter(|_| retry).and_then(|n| n.sent.clone());
        let retry_images = native
            .filter(|_| retry)
            .map(|n| n.images.clone())
            .unwrap_or_default();
        let (builtin_images, mut sent_images) = match self
            .agent
            .chat
            .prepare_builtin_images(context.builtin_images)
        {
            Ok(images) => images,
            Err(error) => {
                self.notify(crate::app::NoticeKind::Error, error);
                return;
            }
        };
        let mut saved_images = Vec::new();
        let mut runtime = if let Some(session) = self.agent.chat.codex.clone() {
            let Some(root) = root.clone() else {
                self.notify(
                    crate::app::NoticeKind::Warning,
                    t!("agent-workspace-needed").to_owned(),
                );
                return;
            };
            let action = if web {
                Some(codex::Action::Web)
            } else {
                action
            };
            let tracking = matches!(action, None | Some(codex::Action::Web))
                .then(|| retry_delivery.map_or(codex::Tracking::Start, codex::Tracking::Recover));
            let (sources, paths): (Vec<_>, Vec<_>) = context.native_images.into_iter().unzip();
            let images = if tracking.is_some() {
                let paths = if retry { retry_images } else { paths };
                match self.agent.chat.runtime_images(&root, paths, retry) {
                    Ok((names, paths)) => {
                        if !retry && !winc_backend::is_remote(&root) {
                            sent_images.extend(
                                sources
                                    .into_iter()
                                    .zip(names.iter().cloned())
                                    .map(|(source, name)| images::SentImage::new(source, name)),
                            );
                        }
                        saved_images = names;
                        paths
                    }
                    Err(e) => {
                        self.notify(crate::app::NoticeKind::Error, e.to_string());
                        return;
                    }
                }
            } else {
                paths
            };
            let native_review = match &action {
                Some(codex::Action::Review(target)) => Some(review::native::Context::from_chat(
                    &self.agent.chat,
                    target,
                    self.config.git_path.clone(),
                    baseline,
                )),
                _ => None,
            };
            Some(codex::Turn {
                session,
                root,
                prompt: prompt.clone(),
                images,
                scope,
                action,
                tracking,
                goal_commands: goal_rx.take(),
                native_review,
            })
        } else {
            None
        };
        if !retry && consume_input {
            if self
                .agent
                .menu
                .is_some_and(|menu| menu.kind == AgentMenuKind::Skill)
            {
                self.agent.menu = None;
            }
            self.agent.chat.input.set_text("");
        }
        if !preserve_turn && !management {
            let mut user = ChatMessage::new("user", prompt);
            user.images = builtin_images;
            self.agent.chat.record_prompt(false);
            self.agent.chat.wire.push(user);
            self.agent.chat.messages.push(Message {
                role: if sent_images.is_empty() {
                    Role::User
                } else {
                    Role::UserWithImages(sent_images.into())
                },
                text: format!("{typed}{feedback}"),
            });
            if !feedback.is_empty() {
                self.agent.chat.diff_comments.clear();
            }
            self.agent.chat.recovery = None;
        }
        self.agent.chat.scroll = 0.0;
        self.drop_approval();
        let (id, cancel) = self.agent.chat.begin();
        self.agent.chat.turn_scope = scope;
        let (tx, rx) = std::sync::mpsc::channel();
        self.agent.chat.steering = (!management).then_some(tx);
        self.agent.chat.goal_commands = goal_tx;
        let builtin_goal = prepared_goal.zip(goal_rx).map(|(goal, commands)| {
            self.agent.chat.goal = Some(goal.clone());
            goals::builtin::Run::new(goal, commands)
        });
        let mut tools = if preserve_turn {
            let mut tools = tool_defs();
            tools.extend(delegation::definitions());
            tools
        } else {
            self.agent_tools(skill)
        };
        if review.is_some() {
            tools.clear();
        }
        if builtin_goal.is_some() {
            tools.push(goals::builtin::definition());
        }
        if web
            && runtime.is_none()
            && (retry
                || skill
                    .and_then(|s| s.tools.as_ref())
                    .is_none_or(|allowed| allowed.iter().any(|s| s == "web_search")))
        {
            tools.push(ToolDef {
                name: "web_search".into(),
                description: "Search the web and cite sources".into(),
                schema: Json::Null,
            });
        }
        if plan {
            tools.retain(|t| {
                matches!(
                    t.name.as_ref(),
                    "read_file"
                        | "inspect_symbol"
                        | "search_files"
                        | "list_files"
                        | "update_plan"
                        | "request_user_input"
                ) || delegation::is_tool(t.name.as_ref())
            });
        }
        tools.retain(|t| scope.permits_tool(&t.name));
        let external = if builtin_mcp.is_some() {
            mcp::Plan::new(&self.config.ai_mcp_servers, self.editor.root())
        } else if runtime.is_none() && review.is_none() {
            mcp::Plan::new(&self.config.ai_mcp_servers, self.editor.root()).permitted(
                skill.and_then(|skill| skill.tools.clone()),
                self.agent
                    .chat
                    .recovery
                    .as_ref()
                    .map(|r| r.tools.as_slice()),
            )
        } else {
            mcp::Plan::default()
        };
        let receipts = if preserve_turn {
            self.agent.chat.receipts()
        } else {
            Vec::new()
        };
        let delegation = self.agent.chat.delegation_context(preserve_turn);
        let history = if management {
            Vec::new()
        } else if let Some(r) = &mut self.agent.chat.recovery {
            tools.retain(|t| r.tools.iter().any(|allowed| allowed == t.name.as_ref()));
            self.agent.chat.turn_start = r.start;
            r.notice = None;
            if runtime.is_some() {
                Vec::new()
            } else {
                let mut history = vec![ChatMessage::new("system", &r.system)];
                history.extend_from_slice(&self.agent.chat.wire);
                history
            }
        } else if runtime.is_none() {
            let history = self.agent_history_with_tools(skill, &tools);
            let mut recovery = recovery::Recovery::new(
                self.agent.chat.turn_start,
                history[0].content.clone(),
                &tools,
            );
            recovery.review_baseline = review
                .as_ref()
                .and_then(|request| request.baseline_id())
                .map(str::to_owned);
            self.agent.chat.recovery = Some(recovery);
            history
        } else {
            if let Some(turn) = &runtime
                && turn.tracking.is_some()
            {
                let mut recovery =
                    recovery::Recovery::new(self.agent.chat.turn_start, String::new(), &[]);
                recovery.native = Some(codex::NativeRecovery {
                    wire: self.agent.chat.wire.len() - 1,
                    images: saved_images,
                    sent: None,
                });
                self.agent.chat.recovery = Some(recovery);
            }
            Vec::new()
        };
        if let Err(error) = self.write_agent_chat() {
            self.agent_update(id, AgentEvent::Failed(error.to_string()));
            self.agent_update(id, AgentEvent::Done);
            self.agent_store_error(error);
            return;
        }
        // Saving may detect a continuation from another window and request a Codex fork.
        if let (Some(turn), Some(session)) = (&mut runtime, &self.agent.chat.codex) {
            turn.session = session.clone();
        }
        let buffers = self.agent_buffers();
        let snapshots = !scope.read_only()
            && !management
            && review.is_none()
            && root.as_deref().is_some_and(|p| !winc_backend::is_remote(p));
        let media = (runtime.is_some() && !management)
            || matches!(&builtin_mcp, Some(mcp::Action::Resource(_)));
        let store = if snapshots || media {
            match self.agent.chat.checkpoint_store() {
                Ok(store) => Some(store),
                Err(e) => {
                    self.agent.chat.update(AgentEvent::CheckpointWarning(t!(
                        "agent-checkpoint-unavailable",
                        error = e.to_string()
                    )));
                    None
                }
            }
        } else {
            None
        };
        let shell = self.format.formatter.shell().clone();
        let proxy = self.link.proxy.clone();
        self.agent.chat.streaming = None;
        let (send, receive) = std::sync::mpsc::channel();
        let sink = proxy.clone();
        let files = (proxy.is_some() && store.is_some()).then(|| self.agent.chat.file_channel());
        let emit = move |event| match &sink {
            Some(proxy) => {
                let event = checkpoint::route_file_event(event, files.as_ref());
                let _ = proxy.send_event(UserEvent::AgentUpdate(id, Box::new(event)));
            }
            None => {
                let _ = send.send(event);
            }
        };
        let emit = logs::capture(store.clone(), runtime.is_some(), emit);
        let background = proxy.is_some();
        let job = move || {
            let _reservation = reservation;
            let approve_cancel = cancel.clone();
            let ask = move |request| ask_approval(proxy.as_ref(), id, &approve_cancel, request);
            if let Some(runtime) = runtime {
                if let Err(e) = runtime.run(&shell, &cancel, rx, &emit, &ask, store.as_ref()) {
                    emit(AgentEvent::Failed(e));
                }
                emit(AgentEvent::Done);
            } else if let Some(action) = builtin_mcp {
                if let Err(error) = external.run_action(
                    action,
                    root.as_deref(),
                    scope,
                    &shell,
                    &cancel,
                    &emit,
                    &ask,
                    store.as_ref(),
                ) {
                    emit(AgentEvent::Notice(error));
                }
                emit(AgentEvent::Done);
            } else if let Some(mut endpoint) = endpoint {
                if let Err(error) =
                    crate::credentials::unlock_ai_key(&mut endpoint, key_reference.as_deref())
                {
                    emit(AgentEvent::Failed(error));
                    emit(AgentEvent::Done);
                    return;
                }
                if let (Some(review), Some(root)) = (review, root.as_deref()) {
                    if let Err(e) = review.run(&endpoint, root, &shell, &cancel, &rx, &emit) {
                        emit(AgentEvent::Failed(e));
                    }
                    emit(AgentEvent::Done);
                    return;
                }
                agent_job(
                    job::Job {
                        endpoint,
                        history,
                        root,
                        buffers,
                        store,
                        shell,
                        tools,
                        mcp: external,
                        scope,
                        receipts,
                        goal: builtin_goal,
                        delegation,
                        cancel,
                        steering: rx,
                    },
                    emit,
                    ask,
                );
            }
        };
        if background {
            if let Err(e) = std::thread::Builder::new()
                .name("winc-agent".into())
                .spawn(job)
            {
                self.agent_update(id, AgentEvent::Failed(e.to_string()));
                self.agent_update(id, AgentEvent::Done);
            }
        } else {
            std::thread::scope(|scope| {
                scope.spawn(job);
                for event in receive {
                    self.agent_update(id, event);
                }
            });
        }
        self.request_redraw();
    }

    pub(crate) fn agent_update(&mut self, id: u64, event: AgentEvent) {
        if let AgentEvent::SymbolQuery(query) = event {
            if self
                .with_agent_turn(id, |chat| chat.running())
                .unwrap_or(false)
            {
                self.request_agent_symbols(query);
            }
            return;
        }
        let visible = self.agent.chat.owns_turn(id);
        if let AgentEvent::CodexDispatch { tip, reply } = event {
            let result = self
                .with_agent_turn(id, |chat| {
                    if chat.running.as_ref().is_none_or(|(_, c)| c.is_cancelled()) {
                        return Err(t!("agent-turn-interrupted").to_owned());
                    }
                    let decision = chat.prepare_codex_submission(tip.as_ref());
                    chat.save(visible).map_err(|e| e.to_string())?;
                    decision
                })
                .unwrap_or_else(|| Err(t!("agent-turn-interrupted").to_owned()));
            let _ = reply.send(result);
            return;
        }
        let done = matches!(event, AgentEvent::Done);
        let compacted = matches!(event, AgentEvent::Compacted(..));
        let (open_tab, split_tab) = if visible {
            (false, false)
        } else {
            self.link
                .shared
                .agent_chats
                .borrow()
                .iter()
                .find(|chat| chat.owns_turn(id))
                .map(|chat| {
                    let id = chat.session_id();
                    (
                        self.has_agent_tab(id),
                        self.split_agent_sessions().any(|shown| shown == id),
                    )
                })
                .unwrap_or_default()
        };
        let checkpoint = matches!(
            event,
            AgentEvent::Answer(_)
                | AgentEvent::FinalAnswer(_)
                | AgentEvent::ReviewReport(_)
                | AgentEvent::McpTools(_)
                | AgentEvent::McpDiscovery(_)
                | AgentEvent::McpInventory(_)
                | AgentEvent::GoalProgress { .. }
                | AgentEvent::InternalPrompt(_)
                | AgentEvent::ChildLinks(..)
                | AgentEvent::Delegated { .. }
                | AgentEvent::Changed(_)
                | AgentEvent::Checkpoint(_)
                | AgentEvent::CheckpointWarning(_)
                | AgentEvent::FilesReady
                | AgentEvent::Result { .. }
                | AgentEvent::Thread(_)
                | AgentEvent::CodexTurnFinished(_)
                | AgentEvent::CodexTurnStarted(_)
                | AgentEvent::CodexStartRejected
                | AgentEvent::Steered(_)
                | AgentEvent::Failed(_)
                | AgentEvent::Compacted(..)
                | AgentEvent::Done
        );
        let Some((saved, completed, tab)) = self.with_agent_turn(id, |chat| {
            chat.update(event);
            let previous = checkpoint.then(|| chat.session_id().to_owned());
            let saved = if checkpoint {
                chat.save(visible)
            } else {
                Ok(())
            };
            let completed = (done && !visible).then(|| {
                (
                    chat.title(),
                    chat.stored()
                        .then(|| (chat.sessions.project.clone(), chat.session_id().to_owned())),
                )
            });
            let tab =
                previous.map(|previous| (previous, chat.session_id().to_owned(), chat.title()));
            (saved, completed, tab)
        }) else {
            return;
        };
        if let Err(error) = saved {
            self.agent_store_error(error);
            return;
        }
        if let Some((previous, session, title)) = tab {
            self.update_agent_tabs(&previous, &session, &title);
        }
        if visible && compacted {
            self.estimate_agent_history();
        }
        if let Some((title, saved)) = completed
            && !split_tab
        {
            if let Some((project, session)) = saved {
                self.link.shared.agent_chats.borrow_mut().retain(|c| {
                    c.running() || c.sessions.project != project || c.session_id() != session
                });
            }
            self.notify(
                crate::app::NoticeKind::Info,
                t!("agent-background-finished", title = title),
            );
        }
        if visible || open_tab || done {
            self.request_redraw();
        }
    }

    pub(in crate::app) fn refresh_agent_provider_usage(&mut self) {
        if self.agent.chat.codex.is_none() {
            self.agent.chat.usage = None;
            self.estimate_agent_history();
        }
    }

    pub(super) fn estimate_agent_history(&mut self) {
        if self.agent.chat.deferred_wire().is_some() {
            return;
        }
        self.agent.chat.estimate = if self.agent.chat.wire.is_empty() {
            0
        } else if self.agent.chat.codex.is_some() {
            self.agent.chat.wire.iter().map(transcript::cost).sum()
        } else {
            let tools = self.agent_tools(None);
            let endpoint = self.agent_service().and_then(Endpoint::from_service);
            let budget = transcript::Budget::new(endpoint.as_ref(), &tools);
            let history = self.agent_history_with_tools(None, &tools);
            let request = transcript::compact(&history, budget).unwrap_or(history);
            budget.usage(&request)
        };
    }

    fn agent_history_with_tools(
        &self,
        skill: Option<&Skill>,
        tools: &[ToolDef],
    ) -> Vec<ChatMessage> {
        let prompt = system_prompt(locale(), self.agent_root(), skill, tools);
        let mut messages = vec![ChatMessage::new("system", prompt)];
        messages.extend_from_slice(&self.agent.chat.wire);
        messages
    }
}
