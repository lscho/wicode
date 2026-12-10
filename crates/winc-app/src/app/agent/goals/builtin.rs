//! A desktop goal uses the same model, tools, and approvals as an ordinary turn.
use super::*;
use std::sync::mpsc::Receiver;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub(in crate::app::agent) const TOOL: &str = "report_goal";
pub(super) const MAX_NOTE: usize = 1000;
const MAX_REQUESTS: usize = 48;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Progress {
    pub(in crate::app::agent) fn start_builtin(
        request: &Request,
        previous: Option<&Self>,
    ) -> Result<Self, String> {
        let mut goal = match request {
            Request::Set { objective, budget } => {
                if let Some(previous) =
                    previous.filter(|p| p.objective == *objective && p.resumable())
                {
                    let mut goal = previous.clone();
                    goal.budget = budget.or(goal.budget);
                    goal
                } else {
                    Self {
                        objective: objective.clone(),
                        status: "active".into(),
                        tokens: 0,
                        budget: *budget,
                        seconds: 0,
                        updated: now(),
                        estimated: false,
                        note: None,
                    }
                }
            }
            Request::Resume => {
                let goal = previous.ok_or_else(|| t!("agent-goal-empty").to_owned())?;
                if !goal.resumable() {
                    return Err(t!("agent-goal-resume-unavailable").to_owned());
                }
                goal.clone()
            }
            _ => unreachable!("only start and resume activate a goal"),
        };
        if goal.exhausted() {
            return Err(t!("agent-goal-raise-budget").to_owned());
        }
        goal.set_status("active", None);
        Ok(goal)
    }

    fn set_status(&mut self, status: &str, note: Option<String>) {
        self.status = status.to_owned();
        self.note = note;
        self.updated = now();
    }

    fn exhausted(&self) -> bool {
        self.budget.is_some_and(|budget| self.tokens >= budget)
    }

    pub(in crate::app::agent) fn limit(&mut self, budget: u64) {
        self.budget = Some(budget);
        self.updated = now();
        if self.resumable() && self.exhausted() {
            self.reach_budget();
        } else if self.status == "budgetLimited" {
            self.set_status("paused", None);
        }
    }

    fn reach_budget(&mut self) {
        self.set_status(
            "budgetLimited",
            Some(t!("agent-goal-raise-budget").to_owned()),
        );
    }

    pub(in crate::app::agent) fn pause(&mut self) {
        if self.active() {
            self.set_status("paused", None);
        }
    }

    pub(in crate::app::agent) fn block(&mut self, note: &str) {
        self.set_status("blocked", Some(note.to_owned()));
    }

    pub(in crate::app::agent) fn instruction(&self, continuing: bool) -> String {
        let step = if continuing {
            "Continue the authorized goal from the work and results above. Take the next useful step without repeating completed work."
        } else {
            "Work toward the following authorized goal. Inspect the project and verify the requested outcome."
        };
        format!(
            "{step}\n\n{}\n\nUse {TOOL} only after you have verified completion or identified a specific blocker that needs the user's help. Call it alone, with brief evidence or the missing prerequisite.",
            self.objective
        )
    }
}

pub(in crate::app::agent) fn definition() -> ToolDef {
    ToolDef {
        name: TOOL.into(),
        description: "Report verified completion of the active goal or a concrete blocker. Call this alone.".into(),
        schema: Json::parse(r#"{"type":"object","properties":{"status":{"type":"string","enum":["complete","blocked"]},"evidence":{"type":"string","description":"What verified the result, or which prerequisite is missing"}},"required":["status","evidence"]}"#).unwrap(),
    }
}

pub(in crate::app::agent) fn outcome(call: &ai::ToolCall) -> Option<(&'static str, String)> {
    let args = Json::parse(&call.arguments)?;
    let status = match args.get("status")?.as_str()? {
        "complete" => "complete",
        "blocked" => "blocked",
        _ => return None,
    };
    let evidence = args.get("evidence")?.as_str()?.trim();
    (!evidence.is_empty()).then(|| (status, evidence.chars().take(MAX_NOTE).collect()))
}

#[derive(Clone)]
pub(in crate::app::agent) struct Meter(Arc<Mutex<Usage>>);

struct Usage {
    tokens: u64,
    budget: Option<u64>,
    estimated: bool,
}

impl Meter {
    pub(in crate::app::agent) fn exhausted(&self) -> bool {
        let usage = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        usage.budget.is_some_and(|budget| usage.tokens >= budget)
    }

    pub(in crate::app::agent) fn account(&self, reported: Option<usize>, estimate: usize) {
        let mut usage = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        usage.tokens = usage
            .tokens
            .saturating_add(reported.unwrap_or(estimate) as u64)
            .min(MAX_BUDGET);
        usage.estimated |= reported.is_none();
    }
}

pub(in crate::app::agent) struct Run {
    progress: Progress,
    meter: Meter,
    controls: Receiver<Request>,
    started: Instant,
    saved_seconds: u64,
    requests: usize,
    last_checkpoint: String,
    cleared: bool,
}

impl Run {
    pub(in crate::app::agent) fn new(progress: Progress, controls: Receiver<Request>) -> Self {
        Self {
            saved_seconds: progress.seconds,
            meter: Meter(Arc::new(Mutex::new(Usage {
                tokens: progress.tokens,
                budget: progress.budget,
                estimated: progress.estimated,
            }))),
            progress,
            controls,
            started: Instant::now(),
            requests: 0,
            last_checkpoint: String::new(),
            cleared: false,
        }
    }

    pub(in crate::app::agent) fn meter(&self) -> Meter {
        self.meter.clone()
    }

    fn refresh_usage(&mut self) -> bool {
        let usage = self.meter.0.lock().unwrap_or_else(PoisonError::into_inner);
        let changed =
            self.progress.tokens != usage.tokens || self.progress.estimated != usage.estimated;
        self.progress.tokens = usage.tokens;
        self.progress.estimated = usage.estimated;
        if changed {
            self.progress.updated = now();
        }
        changed
    }

    fn publish(&mut self, emit: &dyn Fn(AgentEvent), report: bool) {
        self.progress.seconds = self
            .saved_seconds
            .saturating_add(self.started.elapsed().as_secs());
        emit(AgentEvent::GoalProgress {
            progress: (!self.cleared).then(|| self.progress.clone()),
            report,
        });
    }

    /// Management commands are applied at request and tool boundaries. The UI
    /// also cancels pending streaming or approval when pausing or clearing.
    pub(in crate::app::agent) fn sync(
        &mut self,
        cancel: &Cancel,
        emit: &dyn Fn(AgentEvent),
    ) -> bool {
        let mut changed = self.refresh_usage();
        while let Ok(request) = self.controls.try_recv() {
            match request {
                Request::Clear => {
                    self.cleared = true;
                    self.publish(emit, true);
                    return false;
                }
                Request::Status => {}
                Request::Pause => self.progress.pause(),
                Request::Budget(budget) => {
                    self.meter
                        .0
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .budget = Some(budget);
                    self.progress.limit(budget);
                }
                Request::Set { .. } | Request::Resume => continue,
            }
            self.publish(emit, request == Request::Status);
            changed = false;
        }
        if cancel.is_cancelled() && self.progress.active() {
            self.progress.pause();
            changed = true;
        } else if self.progress.active() && self.progress.exhausted() {
            self.progress.reach_budget();
            changed = true;
        }
        if changed {
            self.publish(emit, false);
        }
        !self.cleared && self.progress.active()
    }

    pub(in crate::app::agent) fn before_request(&mut self, emit: &dyn Fn(AgentEvent)) -> bool {
        if self.requests >= MAX_REQUESTS {
            self.progress.block(t!("agent-goal-request-limit"));
            self.publish(emit, false);
            return false;
        }
        self.requests += 1;
        true
    }

    pub(in crate::app::agent) fn account(
        &mut self,
        reported: Option<usize>,
        estimate: usize,
        emit: &dyn Fn(AgentEvent),
    ) {
        self.meter.account(reported, estimate);
        self.refresh_usage();
        if self.progress.exhausted() {
            self.progress.reach_budget();
        }
        self.publish(emit, false);
    }

    pub(in crate::app::agent) fn checkpoint(
        &mut self,
        text: &str,
        emit: &dyn Fn(AgentEvent),
    ) -> Option<ChatMessage> {
        let text: String = text.trim().chars().take(MAX_NOTE).collect();
        if text.is_empty() || self.last_checkpoint == text {
            self.progress.block(t!("agent-goal-no-progress"));
            self.publish(emit, false);
            return None;
        }
        self.last_checkpoint = text;
        Some(ChatMessage::new("user", self.progress.instruction(true)))
    }

    pub(in crate::app::agent) fn conclude(
        &mut self,
        status: &str,
        evidence: String,
        emit: &dyn Fn(AgentEvent),
    ) {
        self.progress.set_status(status, Some(evidence));
        self.publish(emit, false);
    }

    pub(in crate::app::agent) fn finish(&mut self, cancel: &Cancel, emit: &dyn Fn(AgentEvent)) {
        if self.sync(cancel, emit) {
            self.progress.block(t!("agent-goal-stopped"));
            self.publish(emit, false);
        }
    }
}

impl App {
    pub(in crate::app::agent) fn manage_builtin_goal(&mut self, request: &Request, consume: bool) {
        if self.agent.chat.running() {
            let accepted = self
                .agent
                .chat
                .goal_commands
                .as_ref()
                .is_some_and(|commands| commands.send(request.clone()).is_ok());
            if !accepted {
                self.notify(
                    crate::app::NoticeKind::Warning,
                    t!("agent-action-busy").to_owned(),
                );
                return;
            }
            if matches!(request, Request::Pause | Request::Clear) {
                self.end_agent_session();
            }
        } else {
            match request {
                Request::Status => {}
                Request::Clear => self.agent.chat.goal = None,
                Request::Pause | Request::Budget(_) => {
                    let Some(goal) = &mut self.agent.chat.goal else {
                        self.notify(
                            crate::app::NoticeKind::Warning,
                            t!("agent-goal-empty").to_owned(),
                        );
                        return;
                    };
                    match request {
                        Request::Pause => goal.pause(),
                        Request::Budget(budget) => goal.limit(*budget),
                        _ => unreachable!(),
                    }
                }
                Request::Set { .. } | Request::Resume => unreachable!(),
            }
            if matches!(request, Request::Status | Request::Clear) {
                self.agent.chat.report_goal();
            }
        }
        if consume {
            self.agent.chat.input.set_text("");
        }
        self.save_agent_chat();
        self.request_redraw();
    }
}
