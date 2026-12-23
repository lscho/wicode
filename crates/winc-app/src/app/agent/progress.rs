//! Per-turn UI state. None of these hints enter the transcript or the next model request.
use super::*;
use std::time::Instant;

const INTERVAL: u64 = 10;

#[derive(Debug)]
pub(super) struct Progress {
    started: Instant,
    running: Option<StepKind>,
    completed: Option<StepKind>,
    pub(super) model: Option<ai::ModelActivity>,
    pub(super) children: bool,
    pub(super) reviewing: bool,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            running: None,
            completed: None,
            model: None,
            children: false,
            reviewing: false,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct WaitingStatus {
    pub(crate) message: &'static str,
    pub(crate) elapsed: u64,
    pub(crate) next: Instant,
    pub(crate) visible: bool,
}

impl AgentChat {
    /// Only scan live rows when tools start or finish, never on animation frames.
    pub(super) fn refresh_tool_progress(&mut self) {
        let current = &self.messages[self.turn_start.min(self.messages.len())..];
        let mut tools = current
            .iter()
            .rev()
            .filter_map(|message| match &message.role {
                Role::Tool(tool) => Some(tool),
                _ => None,
            });
        self.progress.children = !self.child_controls.is_empty();
        self.progress.running = tools
            .clone()
            .find(|t| t.status == ToolStatus::Running)
            .map(Activity::kind);
        self.progress.completed = tools.next().and_then(Activity::step_kind);
        self.progress.model = None;
    }

    pub(crate) fn waiting_status(&self) -> Option<WaitingStatus> {
        if !self.output_pending
            || self.running.as_ref()?.1.is_cancelled()
            || self.approval.is_some()
            || self.retry_reason.is_some()
        {
            return None;
        }
        let progress = &self.progress;
        let elapsed = progress.started.elapsed().as_secs() / INTERVAL * INTERVAL;
        Some(WaitingStatus {
            // A command under review hasn't started executing yet.
            message: if elapsed == 0 || progress.reviewing {
                t!("agent-waiting-for-reply")
            } else {
                progress.message()
            },
            elapsed,
            next: progress.started + Duration::from_secs(elapsed + INTERVAL),
            // The tool card already signals activity for short operations.
            visible: elapsed > 0 || progress.running.is_none(),
        })
    }

    #[cfg(test)]
    pub(crate) fn advance_progress(&mut self, seconds: u64) {
        self.progress.started -= Duration::from_secs(seconds);
    }
}

impl Progress {
    fn message(&self) -> &'static str {
        use ai::ModelActivity::*;
        if let Some(kind) = self.running {
            return match kind {
                StepKind::Read => t!("agent-progress-reading"),
                StepKind::List => t!("agent-progress-listing"),
                StepKind::Search => t!("agent-progress-searching"),
                StepKind::Edit => t!("agent-progress-editing"),
                StepKind::Command => t!("agent-progress-command"),
                StepKind::Web => t!("agent-progress-web"),
                StepKind::Mcp => t!("agent-progress-mcp"),
                StepKind::Child => t!("agent-progress-children"),
                StepKind::Other => t!("agent-progress-tool"),
            };
        }
        if self.children {
            return t!("agent-progress-children");
        }
        if let Some(phase) = self.model {
            return match phase {
                Reasoning => t!("agent-progress-reasoning"),
                PreparingEdit => t!("agent-progress-prepare-edit"),
                PreparingCommand => t!("agent-progress-prepare-command"),
                PreparingTool => t!("agent-progress-prepare-tool"),
            };
        }
        match self.completed {
            Some(StepKind::List) => t!("agent-progress-after-list"),
            Some(StepKind::Read) => t!("agent-progress-after-read"),
            Some(StepKind::Search | StepKind::Web) => t!("agent-progress-after-search"),
            Some(StepKind::Edit) => t!("agent-progress-after-edit"),
            Some(StepKind::Command) => t!("agent-progress-after-command"),
            Some(_) => t!("agent-progress-after-tool"),
            None => t!("agent-progress-waiting"),
        }
    }
}
