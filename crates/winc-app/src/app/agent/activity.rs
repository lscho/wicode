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

impl ReadCommand {
    /// Only the runtime's structured classification can count a shell command as a read.
    pub(super) fn from_actions(actions: &Json) -> Option<Self> {
        let actions = actions.as_array()?;
        let action = actions.first()?;
        let name = action.get("type")?.as_str()?;
        let kind = ReadKind::parse(name)?;
        if !actions
            .iter()
            .all(|a| a.get("type").and_then(Json::as_str) == Some(name))
        {
            return None;
        }
        let field = if kind == ReadKind::Search {
            "query"
        } else {
            "path"
        };
        let target = action
            .get(field)
            .and_then(Json::as_str)
            .or_else(|| action.get("command").and_then(Json::as_str))
            .unwrap_or_default()
            .to_owned();
        Some(Self { kind, target })
    }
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
    pub(crate) children: Vec<codex::children::Link>,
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

    pub(crate) fn tool_heading(&self) -> std::borrow::Cow<'_, str> {
        if let Some(child) = &self.history.delegated {
            return child.name.as_str().into();
        }
        self.history.mcp.as_ref().map_or_else(
            || self.call.name.as_str().into(),
            |label| label.heading().into(),
        )
    }

    pub(crate) fn shows_output_when_collapsed(&self) -> bool {
        matches!(self.status, ToolStatus::Failed | ToolStatus::Blocked)
            || self.call.name == resources::WATCH && self.status == ToolStatus::Running
            || self.call.name == codex::APPROVAL_REVIEW && self.status == ToolStatus::Denied
            || self.history.mcp.is_some()
                && matches!(
                    self.status,
                    ToolStatus::Running | ToolStatus::Uncertain | ToolStatus::Denied
                )
    }

    pub(crate) fn step_kind(&self, native: bool) -> Option<StepKind> {
        if self.status != ToolStatus::Done
            || self
                .history
                .delegated
                .as_ref()
                .is_some_and(|child| child.status != delegation::Status::Completed)
            || matches!(
                self.call.name.as_str(),
                "request_user_input" | elicitation::FORM | elicitation::URL
            )
        {
            return None;
        }
        if self.history.mcp.is_some() {
            return Some(StepKind::Mcp);
        }
        if native && let Some(read) = &self.history.command_read {
            return Some(match read.kind {
                ReadKind::File => StepKind::Read,
                ReadKind::Directory => StepKind::List,
                ReadKind::Search => StepKind::Search,
            });
        }
        Some(match self.call.name.as_str() {
            "read_file" => StepKind::Read,
            "list_files" => StepKind::List,
            "search_files" | "inspect_symbol" => StepKind::Search,
            "write_file" | "edit_file" | "apply_patch" => StepKind::Edit,
            "run_command" => StepKind::Command,
            "web_search" => StepKind::Web,
            resources::LIST | resources::READ | resources::WATCH => StepKind::Mcp,
            delegation::SPAWN
            | delegation::WAIT
            | delegation::LIST
            | delegation::CANCEL
            | "collabAgentToolCall"
            | "subAgentActivity" => StepKind::Child,
            _ => StepKind::Other,
        })
    }
}

impl Message {
    pub(crate) fn step_kind(&self, native: bool) -> Option<StepKind> {
        match &self.role {
            Role::Tool(tool) => tool.step_kind(native),
            _ => None,
        }
    }
}

impl AgentChat {
    pub(crate) fn uses_codex(&self) -> bool {
        self.codex.is_some()
    }

    /// This also runs when opening a search result from disk, before the first frame.
    pub(super) fn reveal_step_group(&mut self, row: usize) {
        let native = self.codex.is_some();
        if self.messages[row].step_kind(native).is_none() {
            return;
        }
        let start = self.messages[..row]
            .iter()
            .rposition(|m| m.step_kind(native).is_none())
            .map_or(0, |i| i + 1);
        if (start < row
            || self
                .messages
                .get(row + 1)
                .is_some_and(|m| m.step_kind(native).is_some()))
            && let Role::Tool(t) = &mut self.messages[start].role
        {
            t.history.group_open = Some(true);
            self.layout.folds_changed(start);
        }
    }
}
