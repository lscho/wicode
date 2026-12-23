//! Translate the shared model loop's events into one child's transcript.
use super::*;

const MAX_REQUESTS: usize = 16;
const PARTIAL_BYTES: usize = 8 * 1024;

#[derive(Clone)]
pub(in crate::app::agent) struct Child {
    meter: Option<Meter>,
    pub(in crate::app::agent) retries: usize,
    pub(in crate::app::agent) control: Control,
}

impl Child {
    pub(super) fn new(meter: Option<Meter>, control: Control, retries: usize) -> Self {
        Self {
            meter,
            control,
            retries,
        }
    }

    pub(in crate::app::agent) fn allow_request(
        &self,
        requests: usize,
        emit: &dyn Fn(AgentEvent),
    ) -> bool {
        let message = if self.meter.as_ref().is_some_and(Meter::exhausted) {
            t!("agent-goal-budget-limited")
        } else if requests >= MAX_REQUESTS {
            t!("agent-delegation-request-limit")
        } else {
            return true;
        };
        emit(AgentEvent::Failed(message.to_owned()));
        false
    }

    pub(in crate::app::agent) fn account(
        &self,
        reported: Option<usize>,
        estimate: usize,
        emit: &dyn Fn(AgentEvent),
    ) {
        if let Some(meter) = &self.meter {
            meter.account(reported, estimate);
        }
        emit(AgentEvent::ChildUsage(
            reported.unwrap_or(estimate),
            reported.is_none(),
        ));
    }
}

pub(super) struct Recording {
    pub(super) state: Arc<Snapshot>,
    tools: BTreeMap<String, (String, String)>,
    failure: Option<String>,
    completed: Option<String>,
    partial: String,
}

impl Recording {
    pub(super) fn new(state: Arc<Snapshot>) -> Self {
        Self {
            state,
            tools: BTreeMap::new(),
            failure: None,
            completed: None,
            partial: String::new(),
        }
    }

    pub(super) fn fail(&mut self, error: &str) {
        let state = Arc::make_mut(&mut self.state);
        state.status = Status::Failed;
        state.activity = error.chars().take(360).collect();
    }

    fn update(&mut self, event: AgentEvent, cancel: &Cancel) -> bool {
        let final_answer = matches!(&event, AgentEvent::FinalAnswer(_));
        let state = Arc::make_mut(&mut self.state);
        match event.inline_command_result() {
            AgentEvent::Delta(delta) => {
                self.partial.push_str(snapshot::bounded(
                    &delta,
                    PARTIAL_BYTES.saturating_sub(self.partial.len()),
                ));
                return false;
            }
            AgentEvent::Answer(answer) | AgentEvent::FinalAnswer(answer) => {
                let content = visible_text(&answer.content, false);
                self.partial.clear();
                if !content.is_empty() {
                    state.entry(t!("agent-subagent"), &content, true);
                }
                if final_answer {
                    if !cancel.is_cancelled() && !content.trim().is_empty() {
                        self.completed = Some(content);
                    }
                    return false;
                }
                state.activity = t!("agent-delegation-checking").to_owned();
            }
            AgentEvent::Started(call) => {
                let heading = match call.name.as_str() {
                    "read_file" => t!("agent-read"),
                    "list_files" => t!("agent-list"),
                    "search_files" => t!("agent-search"),
                    "inspect_symbol" => t!("agent-symbols"),
                    "write_file" | "edit_file" => t!("agent-edit"),
                    "run_command" => t!("agent-run"),
                    _ => t!("agent-tool-running"),
                };
                let args = ToolArgs::parse(&call);
                state.activity =
                    if let Some(detail) = args.string("path").or_else(|| args.string("query")) {
                        let detail: String = detail
                            .split_whitespace()
                            .flat_map(|word| word.chars().chain(std::iter::once(' ')))
                            .take(120)
                            .collect();
                        format!("{heading} {}", detail.trim_end())
                    } else {
                        heading.to_owned()
                    };
                let arguments: String = call.arguments.chars().take(2048).collect();
                self.tools
                    .insert(call.id, (state.activity.clone(), arguments));
            }
            AgentEvent::Result {
                id, status, output, ..
            } => {
                if let Some((heading, arguments)) = self.tools.remove(&id) {
                    let heading = match status {
                        ToolStatus::Done => heading,
                        ToolStatus::Blocked | ToolStatus::Denied => {
                            format!("{heading} · {}", t!("agent-tool-blocked"))
                        }
                        _ => format!("{heading} · {}", t!("agent-tool-failed")),
                    };
                    state.entry(&heading, &format!("{arguments}\n\n{output}"), false);
                }
                state.activity = t!("agent-delegation-checking").to_owned();
            }
            AgentEvent::Failed(error) | AgentEvent::Notice(error) => {
                self.failure = Some(error);
                return false;
            }
            AgentEvent::ChildUsage(count, estimated) => {
                state.account(count, estimated);
                return false;
            }
            AgentEvent::Steered(note) => {
                state.entry(t!("agent-delegation-guidance"), &note, false);
            }
            AgentEvent::ChildGuidanceSkipped(note) => {
                state.entry(t!("agent-delegation-note-skipped"), &note, false);
                return false;
            }
            AgentEvent::Done => {
                if let Some(answer) = self.completed.take() {
                    state.complete(&answer);
                } else if cancel.is_cancelled() {
                    state.status = Status::Cancelled;
                    state.activity.clear();
                } else {
                    state.status = Status::Failed;
                    let error = self
                        .failure
                        .as_deref()
                        .unwrap_or(t!("agent-delegation-worker-failed"));
                    state.activity = error.chars().take(360).collect();
                    state.entry(t!("agent-tool-failed"), error, false);
                }
                let partial = visible_text(&self.partial, true);
                if !partial.trim().is_empty() {
                    state.entry(t!("agent-partial-reply"), &partial, true);
                }
            }
            _ => return false,
        }
        true
    }
}

pub(super) struct Launch {
    pub(super) call: String,
    pub(super) parent: job::Events,
    pub(super) current: Arc<Mutex<Recording>>,
    pub(super) signal: Sender<()>,
}

impl Launch {
    pub(super) fn fail(&self, error: &str) {
        let mut recording = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        recording.fail(error);
        (self.parent)(AgentEvent::Delegated {
            call: self.call.clone(),
            snapshot: recording.state.clone(),
            control: None,
        });
    }

    pub(super) fn run(self, job: job::Job) {
        let cancel = job.cancel.clone();
        let writable = !job.scope.read_only();
        let emit = Arc::new(move |event| {
            if matches!(
                event,
                AgentEvent::SymbolQuery(_) | AgentEvent::DiagnosticsQuery(_)
            ) {
                (self.parent)(event);
                return;
            }
            let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
            if current.update(event, &cancel) {
                (self.parent)(AgentEvent::Delegated {
                    call: self.call.clone(),
                    snapshot: current.state.clone(),
                    control: None,
                });
                if current.state.status != Status::Running {
                    let _ = self.signal.send(());
                }
            }
        });
        job::run(job, emit, &|_| {
            if writable {
                Decision::Allow
            } else {
                Decision::Deny
            }
        });
    }
}
