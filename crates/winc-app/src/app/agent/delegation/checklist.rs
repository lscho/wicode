//! A local checklist describes observable work. A model-issued plan supersedes
//! it, and is never checked off on the model's behalf.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Scope,
    Explore,
    Plan,
    Prepare(&'static str),
    Apply,
    Process,
    Review,
    Summary,
}

impl Stage {
    pub(super) fn title(self) -> String {
        match self {
            Self::Scope => t!("agent-stage-scope"),
            Self::Explore => t!("agent-stage-explore"),
            Self::Plan => t!("agent-stage-plan"),
            Self::Prepare(area) => {
                let domain = match area {
                    "frontend" => t!("agent-area-frontend"),
                    "backend" => t!("agent-area-backend"),
                    "database" => t!("agent-area-database"),
                    "mobile" => t!("agent-area-mobile"),
                    "admin" => t!("agent-area-admin"),
                    "tests" => t!("agent-area-tests"),
                    "documentation" => t!("agent-area-documentation"),
                    _ => area,
                };
                return format!("{} · {domain}", t!("agent-stage-implement"));
            }
            Self::Apply => t!("agent-stage-apply"),
            Self::Process => t!("agent-stage-process"),
            Self::Review => t!("agent-stage-review"),
            Self::Summary => t!("agent-stage-summarize"),
        }
        .into()
    }
}

#[derive(Default)]
pub(super) struct Checklist {
    stages: Vec<(Stage, bool)>,
    outline: Vec<String>,
}

fn plain(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(100)
        .filter(|ch| !ch.is_control() && !"`*[]<>_\\~|".contains(*ch))
        .collect()
}

impl Schedule {
    pub(super) fn begin(&mut self, automatic: bool, parts: &[&'static str], emit: &job::Events) {
        use Stage::*;
        if !self.checklist {
            return;
        }
        let stages = &mut self.progress.stages;
        if automatic {
            stages.extend([(Explore, false), (Plan, false)]);
            stages.extend(parts.iter().map(|area| (Prepare(area), false)));
        } else {
            stages.push((Scope, true));
        }
        let work = if self.implement { Apply } else { Process };
        stages.extend([(work, false), (Summary, false)]);
        self.display(emit);
    }

    pub(super) fn display(&self, emit: &job::Events) {
        if !self.checklist {
            return;
        }
        let mut lines = vec![format!("**{}**\n", plain(&self.task))];
        for (step, done) in &self.progress.stages {
            let check = if *done { 'x' } else { ' ' };
            lines.push(format!("- [{check}] {}", step.title()));
            if *step == Stage::Plan {
                for item in &self.progress.outline {
                    lines.push(format!("  - {item}"));
                }
            }
        }
        emit(AgentEvent::Plan(lines.join("\n")));
    }

    pub(super) fn returned(&mut self, stage: Stage, child: &Snapshot) {
        if !self.checklist || child.status != Status::Completed || child.answer.trim().is_empty() {
            return;
        }
        self.check(stage);
        if stage == Stage::Plan {
            // Only show short plain-text hints. They are proposed steps, never receipts.
            self.progress.outline = child
                .answer
                .lines()
                .filter_map(|line| line.trim().strip_prefix("- "))
                .map(plain)
                .filter(|item| !item.is_empty())
                .take(5)
                .collect();
        }
    }

    fn check(&mut self, stage: Stage) {
        if let Some((_, done)) = self.progress.stages.iter_mut().find(|(s, _)| *s == stage) {
            *done = true;
        }
    }

    pub(super) fn reviewing(&mut self, emit: &job::Events) {
        if self.checklist {
            self.progress
                .stages
                .insert(self.progress.stages.len() - 1, (Stage::Review, false));
            self.display(emit);
        }
    }

    pub(in crate::app::agent) fn manual_plan(&mut self) {
        self.checklist = false;
    }

    pub(in crate::app::agent) fn finish(
        &mut self,
        answered: bool,
        changed: bool,
        emit: &job::Events,
    ) {
        if !self.checklist || !answered {
            return;
        }
        self.check(Stage::Process);
        if changed {
            self.check(Stage::Apply);
        }
        self.check(Stage::Summary);
        self.display(emit);
    }
}
