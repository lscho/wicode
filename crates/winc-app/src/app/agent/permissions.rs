//! Permission presets belong to the primary project folder and live in Winc's user data.
mod command;
mod download;
mod evidence;
pub(super) use evidence::Run;
mod inspection;
mod reviewer;
use super::*;
pub(crate) use command::CommandReview;
pub(super) use inspection::{apply_cleanup, preview_cleanup};
pub(super) use reviewer::{Candidate, Refusals};
use std::fs::{self, File};
use std::io::{self, Read};

const FILE: &str = "permissions";

#[cfg(test)]
mod tests;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Profile {
    #[default]
    Default,
    AutoReview,
    FullAccess,
    ReadOnly,
    WorkspaceWrite,
    WorkspaceNetwork,
}

impl Profile {
    pub(crate) const MODES: [Self; 3] = [Self::Default, Self::AutoReview, Self::FullAccess];
    pub(crate) const ALL: [Self; 6] = [
        Self::Default,
        Self::AutoReview,
        Self::FullAccess,
        Self::ReadOnly,
        Self::WorkspaceWrite,
        Self::WorkspaceNetwork,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::AutoReview => "auto-review",
            Self::FullAccess => "full-access",
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
            Self::WorkspaceNetwork => "workspace-network",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Default => t!("agent-permissions-default"),
            Self::AutoReview => t!("agent-permissions-auto-review"),
            Self::FullAccess => t!("agent-permissions-full-access"),
            Self::ReadOnly => t!("agent-permissions-read-only"),
            Self::WorkspaceWrite => t!("agent-permissions-workspace-write"),
            Self::WorkspaceNetwork => t!("agent-permissions-workspace-network"),
        }
    }

    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::Default => t!("agent-permissions-default-detail"),
            Self::AutoReview => t!("agent-permissions-auto-review-detail"),
            Self::FullAccess => t!("agent-permissions-full-access-detail"),
            Self::ReadOnly => t!("agent-permissions-read-only-detail"),
            Self::WorkspaceWrite => t!("agent-permissions-workspace-write-detail"),
            Self::WorkspaceNetwork => t!("agent-permissions-workspace-network-detail"),
        }
    }

    pub(super) fn load(state: Option<&Path>, project: Option<&Path>) -> Result<Self, String> {
        let Some(directory) = state
            .zip(project)
            .and_then(|(state, project)| sessions::project_directory(state, project))
        else {
            return Ok(Self::default());
        };
        let load = || match File::open(directory.join(FILE)) {
            Ok(file) => {
                let mut name = String::new();
                file.take(64).read_to_string(&mut name)?;
                Self::ALL
                    .into_iter()
                    .find(|p| p.name() == name.trim_end())
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, t!("agent-permissions-invalid"))
                    })
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        };
        load().map_err(|error| t!("agent-permissions-load-error", error = error.to_string()))
    }

    fn save(self, state: &Path, project: &Path) -> Result<(), String> {
        let directory = sessions::project_directory(state, project)
            .ok_or_else(|| t!("agent-permissions-storage").to_owned())?;
        fs::create_dir_all(&directory)
            .and_then(|()| sessions::atomic(&directory, FILE, self.name().as_bytes()))
            .map_err(|error| t!("agent-permissions-save-error", error = error.to_string()))
    }
}

/// A turn can further restrict a project preset, for example for planning and review.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Scope {
    profile: Profile,
    read_only_task: bool,
}

/// Automatic reads must be attributable to a regular file under this project.
/// Exclude hidden configuration, secret-like names and aliases (including hard links).
pub(super) fn project_asset(files: &Files, path: &Path) -> bool {
    if !(inspection::normal(path) || inspection::preview(path))
        || path.to_str().is_none_or(reviewer::sensitive)
        || files.check_write_path(path).is_err()
    {
        return false;
    }
    fs::symlink_metadata(files.root.join(path)).is_ok_and(|meta| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 {
                return false;
            }
        }
        meta.is_file()
    })
}

impl Scope {
    pub(super) fn new(profile: Profile, read_only_task: bool) -> Self {
        Self {
            profile,
            read_only_task,
        }
    }

    pub(super) fn as_read_only(self) -> Self {
        Self::new(self.profile, true)
    }

    pub(super) fn read_only(self) -> bool {
        self.read_only_task || self.profile == Profile::ReadOnly
    }

    pub(super) fn network_access(self) -> bool {
        !self.read_only_task && self.profile == Profile::WorkspaceNetwork
    }

    pub(super) fn can_escalate(self) -> bool {
        !self.read_only_task && matches!(self.profile, Profile::Default | Profile::AutoReview)
    }

    pub(super) fn auto_review(self) -> bool {
        !self.read_only_task && self.profile == Profile::AutoReview
    }

    pub(super) fn full_access(self) -> bool {
        !self.read_only_task && self.profile == Profile::FullAccess
    }

    pub(super) fn approves(self, request: &ApprovalRequest) -> bool {
        let tool = request.tool.as_str();
        let edit = request.edit.as_deref();
        if self.auto_review() && matches!(tool, visual::IMAGE | visual::PAGE) {
            return request.project_visual;
        }
        if self.auto_review() && tool == "run_command" {
            return request.command_review.is_some_and(|review| {
                matches!(
                    review,
                    CommandReview::Probe
                        | CommandReview::ProjectRead
                        | CommandReview::PreviewCleanup
                ) || review.model_approved()
            });
        }
        let file_edit = matches!(tool, "write_file" | "edit_file");
        if self.full_access() {
            return tool == "run_command" || file_edit && edit.is_some();
        }
        self.auto_review() && file_edit && edit.is_some_and(inspection::ordinary_edit)
    }

    pub(super) fn workspace_restricted(self) -> bool {
        !self.read_only_task
            && matches!(
                self.profile,
                Profile::WorkspaceWrite | Profile::WorkspaceNetwork
            )
    }

    pub(super) fn command_policy(self) -> AgentCommandPolicy {
        if self.full_access() {
            AgentCommandPolicy::FullAccess
        } else if self.workspace_restricted() {
            AgentCommandPolicy::Workspace {
                network_access: self.network_access(),
            }
        } else {
            AgentCommandPolicy::Default
        }
    }

    pub(super) fn tool_policy(
        self,
        call: &ai::ToolCall,
    ) -> Result<AgentCommandPolicy, &'static str> {
        if call.name != "run_command" {
            return Ok(self.command_policy());
        }
        let args = ToolArgs::parse(call);
        if self.auto_review() && CommandReview::classify(&args) == CommandReview::Probe {
            return Ok(AgentCommandPolicy::Probe);
        }
        match args.0.get("sandbox_permissions") {
            None => Ok(self.command_policy()),
            Some(value) if value.as_str() == Some("use_default") => Ok(self.command_policy()),
            Some(value) if value.as_str() == Some("require_escalated") => {
                if self.can_escalate() || self.full_access() {
                    Ok(AgentCommandPolicy::FullAccess)
                } else {
                    Err(self.blocked_reason())
                }
            }
            _ => Err(t!("agent-permissions-command-invalid")),
        }
    }

    pub(super) fn permits_tool(self, name: &str) -> bool {
        if name == visual::PAGE {
            return self.can_escalate() || self.full_access();
        }

        !self.read_only()
            || !mcp::is_tool(name) && !matches!(name, "write_file" | "edit_file" | "run_command")
    }

    pub(super) fn blocked_reason(self) -> &'static str {
        if self.read_only_task {
            t!("agent-permissions-task-read-only")
        } else if self.read_only() {
            t!("agent-permissions-project-read-only")
        } else {
            t!("agent-permissions-no-escalation")
        }
    }
}

impl App {
    pub(super) fn answer_by_permission(
        &mut self,
        id: u64,
        approval: &ApprovalRequest,
        ticket: u64,
        visible: bool,
    ) -> bool {
        let authorized = self
            .with_agent_turn(id, |chat| {
                if !chat.turn_scope.approves(approval) {
                    return None;
                }
                if chat
                    .running
                    .as_ref()
                    .is_some_and(|(_, cancel)| cancel.is_cancelled())
                {
                    return Some(Ok(false));
                }
                if let Some(Message {
                    role: Role::Tool(tool),
                    ..
                }) = chat.running_tool(&approval.call_id)
                {
                    tool.history.approved_automatically = true;
                    tool.history.model_approved = approval.model_approved();
                }
                Some(
                    chat.authorize_effect(&approval.call_id, &approval.tool, visible)
                        .map(|()| true),
                )
            })
            .flatten();
        let Some(authorized) = authorized else {
            return false;
        };
        let decision = match authorized {
            Ok(true) => approval
                .edit
                .as_deref()
                .map_or_else(|| Decision::Allow, |edit| self.apply_open_agent_edit(edit)),
            Ok(false) => Decision::Deny,
            Err(error) => {
                let decision = Decision::Error(error.to_string());
                self.agent_store_error(error);
                decision
            }
        };
        settle_approval(ticket, decision);
        self.request_redraw();
        true
    }

    pub(crate) fn agent_permission(&self) -> Result<Profile, String> {
        Profile::load(self.store.state_path.as_deref(), self.editor.root())
    }

    pub(in crate::app) fn choose_agent_permission(&mut self, index: usize) {
        if let Some(profile) = Profile::ALL.get(index).copied() {
            if let Err(error) = self.set_agent_permission(profile) {
                self.notify(crate::app::NoticeKind::Warning, error);
            } else {
                self.agent.menu = None;
            }
        }
        self.request_redraw();
    }

    pub(super) fn permission_command(&mut self, args: &[&str]) -> Result<(), String> {
        match args {
            [] if self.editor.root().is_some() => {
                self.toggle_agent_menu(AgentMenuKind::Permissions);
                Ok(())
            }
            [] => Err(t!("agent-workspace-needed").to_owned()),
            [name] => {
                let profile = Profile::ALL
                    .into_iter()
                    .find(|p| p.name() == *name)
                    .ok_or_else(|| t!("agent-permissions-usage").to_owned())?;
                self.set_agent_permission(profile)
            }
            _ => Err(t!("agent-permissions-usage").to_owned()),
        }
    }

    fn set_agent_permission(&mut self, profile: Profile) -> Result<(), String> {
        let project = self.editor.root().ok_or(t!("agent-workspace-needed"))?;
        let state = self
            .store
            .state_path
            .as_deref()
            .ok_or(t!("agent-permissions-storage"))?;
        profile.save(state, project)?;
        self.notify(
            crate::app::NoticeKind::Info,
            t!("agent-permissions-saved", label = profile.label()),
        );
        Ok(())
    }
}

impl ApprovalRequest {
    pub(super) fn model_approved(&self) -> bool {
        self.command_review
            .is_some_and(CommandReview::model_approved)
    }
}

pub(super) fn approval_request(
    call: &ai::ToolCall,
    edit: Option<Arc<Edit>>,
) -> Option<ApprovalRequest> {
    if let Some(edit) = edit {
        return Some(ApprovalRequest {
            project_visual: false,
            command_review: None,
            call_id: call.id.clone(),
            tool: call.name.clone(),
            title: t!("agent-approve-write").to_owned(),
            detail: edit.change.path.clone(),
            choices: Vec::new(),
            diff: diff_lines(
                edit.change.before.as_deref().unwrap_or(""),
                &edit.change.after,
            ),
            edit: Some(edit),
            elicitation: None,
        });
    }
    if call.name != "run_command" {
        return None;
    }
    let args = ToolArgs::parse(call);
    let command = args.string("command")?;
    let cwd = args.string("cwd").unwrap_or_default();
    let mut detail = if cwd.is_empty() {
        command
    } else {
        format!("{cwd} $ {command}")
    };
    let escalated = args.string("sandbox_permissions").as_deref() == Some("require_escalated");
    if escalated {
        detail = format!("{}\n\n{detail}", t!("agent-permissions-command-expanded"));
    }
    Some(ApprovalRequest {
        project_visual: false,
        command_review: Some(CommandReview::classify(&args)),
        call_id: call.id.clone(),
        tool: call.name.clone(),
        title: t!("agent-approve-command").to_owned(),
        detail,
        diff: Vec::new(),
        choices: Vec::new(),
        edit: None,
        elicitation: None,
    })
}
