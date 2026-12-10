//! User-initiated chat actions. The model cannot dispatch these commands.
use super::*;

pub(super) enum Request {
    Review(review::Target),
    Mcp,
    ReloadMcp,
    McpLogin(String),
    McpLogout(String),
    McpResource(resources::Action),
    Goal(goals::Request),
    Memory(memory::Request),
    Hooks(hooks::Request),
    Compact,
}

pub(super) fn request(text: &str) -> Result<Option<Request>, String> {
    let (name, args) = text
        .trim()
        .split_once(char::is_whitespace)
        .unwrap_or((text.trim(), ""));
    let args = args.trim();
    let request = match (name, args) {
        ("/goal", args) => Request::Goal(goals::Request::parse(args)?),
        ("/memory", args) => Request::Memory(memory::Request::parse(args)?),
        ("/hooks", args) => Request::Hooks(hooks::Request::parse(args)?),
        ("/review", args) => Request::Review(review::Target::parse(args)?),
        ("/mcp", "") => Request::Mcp,
        ("/mcp", "reload") => Request::ReloadMcp,
        ("/mcp", args) => match args.split_once(char::is_whitespace) {
            Some(("login", name)) if resources::valid_name(name.trim()) => {
                Request::McpLogin(name.trim().to_owned())
            }
            Some(("logout", name)) if resources::valid_name(name.trim()) => {
                Request::McpLogout(name.trim().to_owned())
            }
            _ => match resources::Action::parse(args) {
                Some(action) => Request::McpResource(action?),
                None => return Err(t!("agent-mcp-help").to_owned()),
            },
        },
        ("/compact", "") => Request::Compact,
        _ => return Ok(None),
    };
    Ok(Some(request))
}

impl App {
    pub(crate) fn agent_actions(&self) -> Vec<(&'static str, String)> {
        let mut actions = vec![
            ("/changes", t!("agent-changes-action").to_owned()),
            ("/review", t!("agent-review-action").to_owned()),
            ("/plan ", t!("agent-plan-action").to_owned()),
        ];
        if self.agent.chat.retry_row().is_some() {
            actions.insert(0, ("/retry", t!("agent-retry").to_owned()));
        }
        if !self.agent.chat.messages.is_empty() {
            actions.push(("/find", t!("agent-find-message").to_owned()));
            if !self.agent.chat.running() {
                actions.push(("/compact", t!("agent-summary-tool").to_owned()));
            }
        }
        if self.agent.chat.diff_comment_count() > 0 {
            actions.push((
                "/comments",
                t!(
                    "agent-diff-comments",
                    count = self.agent.chat.diff_comment_count()
                ),
            ));
        }
        actions.push(("/tasks", t!("agent-running-tasks").to_owned()));
        if !self.agent_child_choices().is_empty() {
            actions.push(("/subagents", t!("agent-delegation-list").to_owned()));
        }
        if self.editor.root().is_some() {
            actions.push(("/permissions", t!("agent-permissions-action").to_owned()));
            actions.push(("/memory", t!("agent-memory-label").to_owned()));
            actions.push(("/hooks", t!("agent-hooks-label").to_owned()));
        }
        if !self.agent.chat.running() {
            if self.config.ai_web_search.is_some()
                || self
                    .agent_service()
                    .is_some_and(|service| web_search::hosted(service.protocol()))
            {
                actions.push(("/web ", t!("agent-web-search").to_owned()));
            }
            actions.push(("/mcp", t!("agent-mcp-action").to_owned()));
            actions.push(("/mcp config", t!("agent-mcp-configure").to_owned()));
            if !self.config.ai_mcp_servers.is_empty() {
                actions.push(("/mcp resources", t!("agent-mcp-resource-list").to_owned()));
            }
            if self.config.ai_mcp_servers.values().any(|server| {
                matches!(
                    server.transport,
                    winc_config::McpTransport::Http {
                        bearer_token_env_var: None,
                        ..
                    }
                )
            }) {
                actions.push(("/mcp login ", t!("agent-mcp-login-label").to_owned()));
                actions.push(("/mcp logout ", t!("agent-mcp-logout-label").to_owned()));
            }
        }
        if !self.agent.chat.running() || self.agent.chat.goal_commands.is_some() {
            actions.push(("/goal", t!("agent-goal-label").to_owned()));
            if let Some(goal) = self.agent.chat.goal_progress() {
                if goal.active() && self.agent.chat.running() {
                    actions.push(("/goal pause", t!("agent-goal-pause").to_owned()));
                } else if goal.resumable()
                    && !self.agent.chat.running()
                    && goal.budget.is_none_or(|limit| goal.tokens < limit)
                {
                    actions.push(("/goal resume", t!("agent-goal-resume").to_owned()));
                }
                if !self.agent.chat.running() {
                    if goal.resumable() {
                        actions.push(("/goal budget ", t!("agent-goal-change-budget").to_owned()));
                    }
                    actions.push(("/goal clear", t!("agent-goal-clear").to_owned()));
                }
            } else if !self.agent.chat.running() {
                actions.push(("/goal ", t!("agent-goal-new").to_owned()));
            }
        }
        let checkout_exists = self
            .agent
            .chat
            .worktree
            .as_ref()
            .map(|tree| winc_backend::fs::is_dir(&tree.checkout));
        if let Some(exists) = checkout_exists {
            actions.push(if exists {
                ("/worktree archive", t!("agent-worktree-archive").to_owned())
            } else {
                ("/worktree restore", t!("agent-worktree-restore").to_owned())
            });
        }
        if self.agent.chat.active_worktree().is_some() && checkout_exists == Some(true) {
            actions.extend([
                ("/handoff local", t!("agent-handoff-local").to_owned()),
                ("/worktree diff", t!("agent-worktree-preview").to_owned()),
                ("/worktree apply", t!("agent-worktree-apply").to_owned()),
            ]);
        } else if self.agent.chat.active_worktree().is_none()
            && checkout_exists != Some(false)
            && self
                .editor
                .root()
                .is_some_and(|p| !winc_backend::is_remote(p))
        {
            actions.push(("/handoff worktree", t!("agent-handoff-worktree").to_owned()));
        }
        if self
            .editor
            .root()
            .is_some_and(|p| !winc_backend::is_remote(p))
        {
            actions.push(("/worktree new ", t!("agent-worktree-named").to_owned()));
        }
        actions.extend([
            ("/worktree", t!("agent-worktree-action").to_owned()),
            ("/terminal", t!("agent-terminal-action").to_owned()),
            ("/help", t!("agent-help-action").to_owned()),
        ]);
        actions
    }

    pub(in crate::app) fn choose_agent_action(&mut self, index: usize) {
        if let Some((cmd, _)) = self.agent_actions().get(index) {
            self.agent.menu = None;
            if cmd.ends_with(' ') {
                self.agent.chat.input.set_text(cmd);
                self.agent.chat.input.set_caret(cmd.len(), false);
                self.set_focus(crate::app::Focus::AgentInput);
            } else if !self.agent_local_command(cmd) {
                self.start_agent_action(cmd);
            }
            self.request_redraw();
        }
    }

    pub(crate) fn agent_local_command(&mut self, input: &str) -> bool {
        let mut parts = input.split_whitespace();
        let name = parts.next().unwrap_or_default();
        if name == "/mcp" && parts.clone().eq(["config"]) {
            if self.agent.chat.input.text().trim() == input {
                self.agent.chat.input.set_text("");
            }
            if let Err(error) = self.open_mcp_config() {
                self.notify(crate::app::NoticeKind::Warning, error);
            }
            return true;
        }
        if !is_local_command(name) {
            return false;
        }
        if self.agent.chat.input.text().trim() == input {
            self.agent.chat.input.set_text("");
        }
        let args = parts.collect::<Vec<_>>();
        let result = match (name, args.as_slice()) {
            ("/memory", _) => memory::Request::parse(input.trim_start()[name.len()..].trim())
                .and_then(|request| self.manage_agent_memory(request)),
            ("/hooks", _) => hooks::Request::parse(input.trim_start()[name.len()..].trim())
                .and_then(|request| self.manage_agent_hooks(request)),
            ("/help", []) => {
                self.agent_notice(t!("agent-command-help").to_owned());
                Ok(())
            }
            ("/sessions", []) => {
                self.toggle_agent_menu(AgentMenuKind::Sessions);
                Ok(())
            }
            ("/sessions", terms) => {
                self.find_agent_chats(&terms.join(" "), false);
                Ok(())
            }
            ("/find", []) => {
                self.prompt_agent_search();
                Ok(())
            }
            ("/find", _) => {
                self.find_agent_message(input.trim_start()[name.len()..].trim());
                Ok(())
            }
            ("/archived", terms) => {
                self.find_agent_chats(&terms.join(" "), true);
                Ok(())
            }
            ("/tasks", terms) => {
                self.list_agent_tasks(&terms.join(" "));
                Ok(())
            }
            ("/subagents", []) => {
                if self.agent_child_choices().is_empty() {
                    self.notify(
                        crate::app::NoticeKind::Info,
                        t!("agent-delegation-no-results").to_owned(),
                    );
                } else {
                    self.toggle_agent_menu(AgentMenuKind::Subagents);
                }
                Ok(())
            }
            ("/subagents", ["stop"]) => {
                for control in self.agent.chat.child_controls.values() {
                    control.stop();
                }
                Ok(())
            }
            ("/subagents", ["stop", id]) => {
                if let Some(control) = self.agent.chat.child_controls.get(*id) {
                    control.stop();
                    Ok(())
                } else {
                    Err(t!("agent-delegation-finished").to_owned())
                }
            }
            ("/subagents", ["send", id, ..]) => {
                let action = input.trim_start()[name.len()..].trim_start();
                let target = action["send".len()..].trim_start();
                self.send_child_guidance(id, &target[id.len()..])
            }
            ("/subagents", [action @ ("diff" | "apply"), id]) => {
                self.review_child_worktree(id, *action == "apply")
            }
            ("/context", []) => {
                self.toggle_agent_menu(AgentMenuKind::Context);
                Ok(())
            }
            ("/context", [value]) => self.set_agent_context_window(value),
            ("/permissions", args) => self.permission_command(args),
            ("/comments", []) => {
                if self.agent.chat.diff_comment_count() > 0 {
                    self.toggle_agent_menu(AgentMenuKind::DiffComments);
                } else {
                    self.notify(
                        crate::app::NoticeKind::Info,
                        t!("agent-diff-comment-empty").to_owned(),
                    );
                }
                Ok(())
            }
            ("/comments", [number]) => {
                let index = number
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .filter(|&i| i < self.agent.chat.diff_comment_count())
                    .ok_or_else(|| t!("agent-diff-comment-empty").to_owned());
                index.map(|i| self.choose_agent_diff_comment(i))
            }
            ("/rename", [_, ..]) => self.rename_agent_chat(&args.join(" ")),
            ("/archive", []) => self.archive_agent_chat(),
            ("/new", []) => {
                self.new_agent_chat(false);
                Ok(())
            }
            ("/fork", []) => {
                self.new_agent_chat(true);
                Ok(())
            }
            ("/fork", [n]) => self.edit_agent_prompt_number(n),
            ("/retry", []) => self.retry_agent(),
            ("/changes", []) => {
                let mut list = Vec::new();
                for (i, c) in self.agent.chat.changes.iter().enumerate() {
                    list.push(format!("{}  {}  ·  {}", i + 1, c.path, c.description()));
                }
                if !self.agent.chat.patch.is_empty() {
                    list.push(t!("agent-saved-patch").to_owned());
                }
                self.agent_notice(if list.is_empty() {
                    t!("agent-no-changes").to_owned()
                } else {
                    format!("{}\n\n{}", list.join("\n"), t!("agent-change-commands"))
                });
                Ok(())
            }
            ("/diff", []) if self.agent.chat.approval.is_some() => {
                self.review_agent_approval();
                Ok(())
            }
            ("/diff", []) if !self.agent.chat.patch.is_empty() => {
                self.show_agent_detail(
                    t!("agent-saved-patch"),
                    &self.agent.chat.patch.clone(),
                    "patch.diff",
                );
                Ok(())
            }
            ("/diff", ["turn"]) => self.review_agent_turn(),
            ("/diff", [] | [_]) => {
                let at = args
                    .first()
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(if args.is_empty() {
                        self.agent.chat.changes.len()
                    } else {
                        0
                    });
                match at
                    .checked_sub(1)
                    .and_then(|i| self.agent.chat.changes.get(i))
                    .cloned()
                {
                    Some(c) => self.review_saved_change(&c),
                    None => Err(t!("agent-no-changes").to_owned()),
                }
            }
            ("/undo", ["turn", selection @ ..]) => self.undo_agent_turn(selection),
            ("/undo", [index]) => self.undo_agent_change(index, None),
            ("/undo", [index, hunk]) => self.undo_agent_change(index, Some(hunk)),
            ("/worktree", ["diff"]) => self.review_agent_worktree(false),
            ("/worktree", ["apply"]) => self.review_agent_worktree(true),
            ("/worktree", ["open"]) => self.open_agent_worktree(),
            ("/worktree", ["archive"]) => self.relocate_agent_worktree(true),
            ("/worktree", ["restore"]) => self.relocate_agent_worktree(false),
            ("/worktree", ["new", branch]) => self.create_agent_worktree(None, false, Some(branch)),
            ("/worktree", ["new", branch, revision]) => {
                self.create_agent_worktree(Some(revision), false, Some(branch))
            }
            ("/worktree", ["new"]) => Err(t!("agent-worktree-name-needed").to_owned()),
            ("/worktree", [] | ["changes"]) => self.create_agent_worktree(None, false, None),
            ("/worktree", [revision]) => self.create_agent_worktree(Some(revision), false, None),
            ("/handoff", ["local"]) => self.handoff_agent_chat(ChatCheckout::Local),
            ("/handoff", ["worktree"]) => self.handoff_agent_chat(ChatCheckout::Worktree),
            ("/terminal", []) => self.open_agent_terminal(),
            ("/compact", []) => self.compact_agent_chat(),
            _ => Err(t!("agent-command-help").to_owned()),
        };
        if let Err(e) = result {
            self.notify(crate::app::NoticeKind::Warning, e);
        }
        self.save_agent_chat();
        self.request_redraw();
        true
    }

    pub(super) fn agent_notice(&mut self, text: String) {
        self.agent.chat.messages.push(Message {
            role: Role::Notice,
            text: text.into(),
        });
        self.agent.chat.scroll = 0.0;
    }

    fn set_agent_context_window(&mut self, value: &str) -> Result<(), String> {
        let limit = if value == "auto" {
            None
        } else {
            Some(
                value
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| t!("agent-context-setting").to_owned())?,
            )
        };
        let Some(model) = self
            .agent_service()
            .and_then(|service| service.model())
            .map(str::to_owned)
        else {
            return Err(t!("agent-not-configured").to_owned());
        };
        let windows = if let Some(provider) = self.agent_provider_mut() {
            &mut provider.context_windows
        } else {
            &mut self.config.ai_context_windows
        };
        if let Some(limit) = limit {
            windows.insert(model, limit);
        } else {
            windows.remove(&model);
        }
        self.refresh_agent_provider_usage();
        self.save_config();
        self.agent.menu = Some(AgentMenu {
            kind: AgentMenuKind::Context,
        });
        Ok(())
    }

    pub(in crate::app) fn review_agent_approval(&mut self) {
        if let Some(approval) = self.agent.chat.approval.as_mut()
            && let Some(request) = &mut approval.elicitation
        {
            if let Some(browser) = request.browser_mut() {
                browser.reviewed = true;
                let address = browser.address().to_owned();
                let title = format!("{} · {}", t!("agent-form-full-url"), approval.title);
                self.show_agent_detail(&title, &address, "address.txt");
            } else if let Some(form) = request.form() {
                let title = format!("{} · {}", t!("agent-form-fields"), approval.title);
                let detail = format!(
                    "{}\n\n{}",
                    review::plain(&approval.detail),
                    form.form.description()
                );
                self.editor
                    .show_reading(&title, winc_editor::Reading::Ready(detail.into()));
                self.set_focus(crate::app::Focus::Editor);
                self.relayout();
                self.request_redraw();
            }
            return;
        }
        if let Some(a) = self
            .agent
            .chat
            .approval
            .clone()
            .filter(|a| !a.browser_login())
        {
            if let Some(edit) = a.edit {
                self.show_agent_change(&edit.change);
            } else {
                let name = if a.tool == "item/fileChange/requestApproval" {
                    "patch.diff"
                } else if mcp::is_tool(&a.tool) {
                    "arguments.json"
                } else {
                    "command.txt"
                };
                self.show_agent_detail(&a.title, &questions::detail(&a.detail, &a.choices), name);
            }
        }
    }

    fn open_mcp_config(&mut self) -> Result<(), String> {
        let path = self
            .store
            .config_path
            .clone()
            .or_else(winc_config::config_path)
            .ok_or_else(|| t!("agent-permissions-storage").to_owned())?;
        if !path.exists() {
            self.config
                .save_to(&path, &self.store.saved_config)
                .map_err(|e| e.to_string())?;
        }
        self.open_path(&path);
        Ok(())
    }

    pub(super) fn show_agent_detail(&mut self, title: &str, text: &str, name: &str) {
        let index = self.editor.show_output(title, text);
        self.editor.documents[index].set_language(name);
        self.set_focus(crate::app::Focus::Editor);
        self.relayout();
        self.request_redraw();
    }

    fn open_agent_terminal(&mut self) -> Result<(), String> {
        self.check_agent_worktree()?;
        let root = self
            .agent_root()
            .ok_or_else(|| t!("agent-workspace-needed").to_owned())?
            .to_owned();
        if winc_backend::is_remote(&root) || !self.open_in_builtin_terminal(&root) {
            return Err(t!("agent-local-only").to_owned());
        }
        Ok(())
    }
}

pub(super) fn is_local_command(name: &str) -> bool {
    matches!(
        name,
        "/help"
            | "/new"
            | "/fork"
            | "/retry"
            | "/sessions"
            | "/find"
            | "/tasks"
            | "/subagents"
            | "/rename"
            | "/archive"
            | "/archived"
            | "/changes"
            | "/diff"
            | "/undo"
            | "/worktree"
            | "/handoff"
            | "/terminal"
            | "/compact"
            | "/context"
            | "/permissions"
            | "/memory"
            | "/hooks"
            | "/comments"
    )
}
