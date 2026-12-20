//! Create a child checkout and keep the origin of its reviewable patch.
use super::*;
use std::fmt::Write as _;
use std::fs::File;
use winc_editor::git::{ChatWorktree, Git};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app::agent) struct Workspace {
    pub origin: PathBuf,
    pub tree: ChatWorktree,
}

pub(super) struct Settings {
    parent: PathBuf,
    git_path: Option<String>,
    copy: Vec<String>,
    trust_all: bool,
}

pub(super) struct SpawnError {
    pub status: ToolStatus,
    pub text: String,
}

impl From<String> for SpawnError {
    fn from(text: String) -> Self {
        Self {
            status: ToolStatus::Failed,
            text,
        }
    }
}

pub(super) fn parameter() -> Json {
    Json::parse(r#"{
      "type": "string",
      "enum": ["read_only", "worktree"],
      "description": "Use worktree for independent edits that require user approval. The user can review and apply the child's patch afterward."
    }"#).unwrap()
}

pub(super) fn requested<'a>(
    args: &Json,
    scope: permissions::Scope,
    settings: Option<&'a Settings>,
) -> Result<Option<&'a Settings>, SpawnError> {
    let Some(value) = args.get("workspace") else {
        return Ok(None);
    };
    match value.as_str() {
        Some("read_only") => Ok(None),
        Some("worktree") if scope.read_only() => Err(SpawnError {
            status: ToolStatus::Blocked,
            text: scope.blocked_reason().to_owned(),
        }),
        Some("worktree") => settings.map(Some).ok_or_else(|| SpawnError {
            status: ToolStatus::Blocked,
            text: t!("agent-delegation-worktree-needed").to_owned(),
        }),
        _ => Err(t!("agent-delegation-workspace-invalid").to_owned().into()),
    }
}

pub(super) fn mutates(name: &str) -> bool {
    matches!(name, "write_file" | "edit_file" | "run_command")
}

impl Settings {
    pub(super) fn from_app(app: &App) -> Option<Self> {
        let parent = app.agent_checkout_parent(app.editor.root()?).ok()?;
        Some(Self {
            parent,
            git_path: app.config.git_path.clone(),
            copy: app.config.git_worktree_copy.clone(),
            trust_all: app.config.git_trust_all_repositories == Some(true),
        })
    }

    pub(super) fn plan(&self, origin: &Path, id: &str) -> Result<Workspace, String> {
        let origin = origin.canonicalize().map_err(|error| error.to_string())?;
        let tree = ChatWorktree::at(&origin, self.parent.join(format!("child-{id}")), id.into())?;
        if [&origin, &tree.checkout, &tree.cwd]
            .iter()
            .any(|path| path.to_str().is_none())
        {
            return Err(t!("agent-worktree-path-encoding").to_owned());
        }
        Ok(Workspace { origin, tree })
    }

    pub(super) fn prepare(
        &self,
        workspace: &Workspace,
        shell: &Shell,
        cancel: &Cancel,
    ) -> Result<(Files, File), String> {
        let git =
            Git::find_with(shell, self.git_path.as_deref()).map_err(|error| error.to_string())?;
        git.trust_all(self.trust_all);
        let Workspace { origin, tree } = workspace;
        git.create_chat_worktree(origin, tree, None, None, None, cancel)?;
        worktree::copy_worktree_files(&git, origin, tree, None, &self.copy, cancel)?;
        let reservation = tree.reserve(origin)?;
        let files = Files::open(&tree.cwd, Buffers::new())?;
        Ok((files, reservation))
    }
}

impl Workspace {
    pub(super) fn confirm(
        &self,
        call: &ai::ToolCall,
        child: &Snapshot,
        ask: &impl Fn(ApprovalRequest) -> Decision,
        cancel: &Cancel,
    ) -> Result<(), SpawnError> {
        let path = self.tree.cwd.display().to_string();
        match ask(ApprovalRequest {
            project_visual: false,
            command_review: None,
            call_id: call.id.clone(),
            tool: call.name.clone(),
            title: t!(
                "agent-delegation-worktree-approve",
                name = child.name.as_str()
            ),
            detail: format!(
                "{}\n{path}\n\n{}",
                t!("agent-delegation-worktree-permission"),
                child.task()
            ),
            choices: Vec::new(),
            diff: Vec::new(),
            edit: None,
            elicitation: None,
        }) {
            Decision::Allow if !cancel.is_cancelled() => Ok(()),
            Decision::Error(error) => Err(error.into()),
            _ => Err(SpawnError {
                status: ToolStatus::Denied,
                text: t!("agent-tool-denied").to_owned(),
            }),
        }
    }

    pub(super) fn encode(&self) -> Json {
        let path = |path: &Path| Json::String(path.to_string_lossy().into_owned());
        Json::object([
            ("origin", path(&self.origin)),
            ("checkout", path(&self.tree.checkout)),
            ("cwd", path(&self.tree.cwd)),
        ])
    }

    pub(super) fn decode(value: &Json, id: &str) -> Option<Self> {
        let path = |key| {
            let path = PathBuf::from(value.get(key)?.as_str()?);
            (path.is_absolute() && !winc_backend::is_remote(&path)).then_some(path)
        };
        let origin = path("origin")?;
        let checkout = path("checkout")?;
        let cwd = path("cwd")?;
        cwd.starts_with(&checkout).then_some(Self {
            origin,
            tree: ChatWorktree {
                checkout,
                cwd,
                id: id.to_owned(),
            },
        })
    }
}

pub(super) fn instructions(
    files: &Files,
    tools: &[ToolDef],
    notes: &str,
    writable: bool,
) -> String {
    let mut instructions = system_prompt(locale(), Some(&files.root), None, tools);
    memory::append(&mut instructions, notes);
    instructions.push_str(if writable {
        "\nYou are a delegated worker in an isolated worktree. Make the requested edits here. Run local checks when appropriate. Summarize the files changed and the tests you ran so the parent and user can review the patch.\n"
    } else {
        "\nYou are a delegated investigator. Work read-only on this independent task. Return concise findings, evidence and any limits. The parent agent coordinates changes.\n"
    });
    for (path, guidance) in context::guidance(files, Path::new(".")) {
        let guidance: String = guidance.chars().take(12000).collect();
        let _ = writeln!(instructions, "\n{}\n{guidance}", path.display());
    }
    instructions
}
