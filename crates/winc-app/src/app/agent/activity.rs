use super::*;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::toggle_group;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ReadKind {
    File,
    Directory,
    Search,
}

impl ReadKind {
    pub(super) fn parse(kind: &str) -> Option<Self> {
        match kind {
            "read" => Some(Self::File),
            "listFiles" => Some(Self::Directory),
            "search" => Some(Self::Search),
            _ => None,
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::File => "read",
            Self::Directory => "listFiles",
            Self::Search => "search",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadCommand {
    pub(super) kind: ReadKind,
    pub(super) target: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepKind {
    Read,
    List,
    Search,
    Edit,
    Command,
    Web,
    Mcp,
    Child,
    Other,
}

impl StepKind {
    pub(crate) const ALL: [Self; 9] = [
        Self::Read,
        Self::List,
        Self::Search,
        Self::Edit,
        Self::Command,
        Self::Web,
        Self::Mcp,
        Self::Child,
        Self::Other,
    ];
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ActivityHistory {
    pub(crate) group_open: Option<bool>,
    pub(super) command_read: Option<ReadCommand>,
    pub(crate) mcp: Option<mcp::ToolLabel>,
    pub(crate) media: Option<Arc<mcp::media::Media>>,
    pub(crate) approved_automatically: bool,
    pub(crate) model_approved: bool,
    pub(crate) delegated: Option<Arc<delegation::Snapshot>>,
    pub(crate) log: Option<Arc<logs::Record>>,
}

impl Activity {
    pub(crate) fn detail(&self) -> String {
        let args = ToolArgs::parse(&self.call);
        args.string("command")
            .or_else(|| args.string("path"))
            .or_else(|| args.string("query"))
            .or_else(|| args.string("question"))
            .or_else(|| args.string("agentPath"))
            .or_else(|| args.string("tool"))
            .unwrap_or_default()
    }

    pub(crate) fn verb(&self) -> &str {
        match self.call.name.as_str() {
            "read_file" | super::visual::IMAGE => t!("agent-read"),
            super::visual::PAGE => t!("agent-visual-preview"),
            "write_file" | "edit_file" | "apply_patch" => t!("agent-edit"),
            "list_files" => t!("agent-list"),
            "search_files" => t!("agent-search"),
            "inspect_symbol" => t!("agent-symbols"),
            "run_command" => t!("agent-run"),
            hooks::BEFORE => t!("agent-hooks-before"),
            hooks::AFTER => t!("agent-hooks-after"),
            "update_plan" => t!("agent-plan-action"),
            "task_plan" => t!("agent-checklist"),
            "report_goal" => t!("agent-goal-result"),
            "collabAgentToolCall" | "subAgentActivity" => t!("agent-subagent"),
            delegation::SPAWN => t!("agent-subagent"),
            delegation::WAIT => t!("agent-delegation-wait"),
            delegation::LIST => t!("agent-delegation-list"),
            delegation::CANCEL => t!("agent-delegation-stop"),
            delegation::SEND => t!("agent-delegation-guidance"),
            "compact_context" => t!("agent-summary-tool"),
            "request_user_input" => t!("agent-question"),
            "web_search" => t!("agent-web-search"),
            "worktree_create" => t!("agent-worktree-action"),
            "worktree_archive" => t!("agent-worktree-archive"),
            "worktree_restore" => t!("agent-worktree-restore"),
            "handoff_local" => t!("agent-handoff-local"),
            "handoff_worktree" => t!("agent-handoff-worktree"),
            "worktree_apply" => t!("agent-worktree-apply"),
            "worktree_diff" => t!("agent-worktree-preview"),
            "code_review" => t!("agent-review-label"),
            "review_changes" => t!("agent-review-changes"),
            review::READ_SOURCE => t!("agent-review-read-source"),
            "mcp_login" => t!("agent-mcp-login-label"),
            "mcp_logout" => t!("agent-mcp-logout-label"),
            resources::LIST => t!("agent-mcp-resource-list"),
            resources::READ => t!("agent-mcp-resource-read"),
            resources::WATCH => t!("agent-mcp-resource-watch"),
            resources::FOLLOW => t!("agent-mcp-follow-action"),
            "permissions" => t!("agent-permissions-action"),
            _ => &self.call.name,
        }
    }

    pub(crate) fn tool_heading(&self) -> std::borrow::Cow<'_, str> {
        if let Some(child) = &self.history.delegated {
            return child.name.as_str().into();
        }
        self.history.mcp.as_ref().map_or_else(
            || self.call.name.as_str().into(),
            |label| label.heading().into(),
        )
    }

    pub(crate) fn is_command(&self) -> bool {
        matches!(
            self.call.name.as_str(),
            "run_command" | hooks::BEFORE | hooks::AFTER
        )
    }

    /// Presentation only. A listing followed by a single unsuccessful read still
    /// has a non-zero shell status. Keep that status and the original log intact.
    pub(crate) fn unread_after_listing(&self, output: &str) -> Option<String> {
        if self.status != ToolStatus::Failed || self.call.name != "run_command" {
            return None;
        }
        let body = output.trim_end().strip_suffix("\nexit 1")?;
        let (listing, diagnostic) = body.split_once("\n[stderr]\n").unwrap_or((body, ""));
        if listing.trim().is_empty() {
            return None;
        }
        // Only accept a plain listing of the current directory. No other
        // operators, expansions, multiple files or redirected ls diagnostics.
        static LIST_READ: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(concat!(
                r"\Als(?:[ \t]+-[aAlh1]+)*(?:[ \t]+\./?)?[ \t]*&&[ \t]*cat[ \t]+",
                r#"(?:--[ \t]+)?(?<path>[\w./+-]+|'[\w./+ -]+'|"[\w./+ -]+")"#,
                r"(?<quiet>[ \t]+2>[ \t]*/dev/null)?\z"
            ))
            .unwrap()
        });
        let command = ToolArgs::parse(&self.call).string("command")?;
        let parts = LIST_READ.captures(command.trim())?;
        let path = parts["path"].trim_matches(['\'', '"']);
        if path.starts_with('-') || path.trim().is_empty() {
            return None;
        }
        match parts.name("quiet") {
            Some(_) if diagnostic.is_empty() => Some(path.to_owned()),
            None if diagnostic.starts_with("cat: ") => Some(path.to_owned()),
            _ => None,
        }
    }

    pub(crate) fn shows_output_when_collapsed(&self) -> bool {
        matches!(self.status, ToolStatus::Failed | ToolStatus::Blocked)
            || matches!(
                self.call.name.as_str(),
                resources::WATCH | resources::FOLLOW
            ) && self.status == ToolStatus::Running
            || self.history.mcp.is_some()
                && matches!(
                    self.status,
                    ToolStatus::Running | ToolStatus::Uncertain | ToolStatus::Denied
                )
    }

    pub(crate) fn step_kind(&self) -> Option<StepKind> {
        if self.status != ToolStatus::Done
            || self.call.name == "task_plan"
            || self.history.delegated.as_ref().is_some_and(|child| {
                !matches!(
                    child.status,
                    delegation::Status::Running | delegation::Status::Completed
                )
            })
            || matches!(
                self.call.name.as_str(),
                "request_user_input" | elicitation::FORM | elicitation::URL
            )
        {
            return None;
        }
        Some(self.kind())
    }

    pub(super) fn kind(&self) -> StepKind {
        if self.call.name == web_search::TOOL {
            return StepKind::Web;
        }
        if self.history.mcp.is_some() {
            return StepKind::Mcp;
        }
        if let Some(read) = &self.history.command_read {
            return match read.kind {
                ReadKind::File => StepKind::Read,
                ReadKind::Directory => StepKind::List,
                ReadKind::Search => StepKind::Search,
            };
        }
        match self.call.name.as_str() {
            "read_file"
            | super::review::READ_SOURCE
            | super::visual::IMAGE
            | super::visual::PAGE => StepKind::Read,
            "list_files" => StepKind::List,
            "search_files" | "inspect_symbol" => StepKind::Search,
            "write_file" | "edit_file" | "apply_patch" => StepKind::Edit,
            "run_command" | hooks::BEFORE | hooks::AFTER => StepKind::Command,
            resources::LIST | resources::READ | resources::WATCH => StepKind::Mcp,
            delegation::SPAWN
            | delegation::WAIT
            | delegation::LIST
            | delegation::CANCEL
            | delegation::SEND
            | "collabAgentToolCall"
            | "subAgentActivity" => StepKind::Child,
            _ => StepKind::Other,
        }
    }
}

impl Message {
    pub(crate) fn child_status(&self) -> Option<delegation::Status> {
        match &self.role {
            Role::Tool(tool) => tool.history.delegated.as_ref().map(|s| s.status),
            _ => None,
        }
    }

    pub(crate) fn groups_with(&self, other: &Message) -> bool {
        self.step_kind().is_some()
            && other.step_kind().is_some()
            && (self.step_kind() == Some(StepKind::Child))
                == (other.step_kind() == Some(StepKind::Child))
    }

    pub(crate) fn step_kind(&self) -> Option<StepKind> {
        match &self.role {
            Role::Tool(tool) => tool.step_kind(),
            _ => None,
        }
    }
}

impl AgentChat {
    /// This also runs when opening a search result from disk, before the first frame.
    pub(super) fn reveal_step_group(&mut self, row: usize) {
        if self.messages[row].step_kind().is_none() {
            return;
        }
        let start = self.messages[..row]
            .iter()
            .rposition(|m| !m.groups_with(&self.messages[row]))
            .map_or(0, |i| i + 1);
        if (start < row
            || self
                .messages
                .get(row + 1)
                .is_some_and(|m| m.groups_with(&self.messages[row])))
            && let Role::Tool(t) = &mut self.messages[start].role
        {
            t.history.group_open = Some(true);
            self.layout.folds_changed(start);
        }
    }
}
