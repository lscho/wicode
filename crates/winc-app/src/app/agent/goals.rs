//! Goal commands and progress used by both Agent engines.
use super::*;

pub(super) mod builtin;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::agent) enum Request {
    Status,
    Set {
        objective: String,
        budget: Option<u64>,
    },
    Budget(u64),
    Pause,
    Resume,
    Clear,
}

const MAX_BUDGET: u64 = (1 << 53) - 1;
const MAX_OBJECTIVE: usize = 4000;

impl Request {
    pub(in crate::app::agent) fn parse(input: &str) -> Result<Self, String> {
        let help = || t!("agent-goal-help").to_owned();
        let budget = |s: &str| {
            s.parse::<u64>()
                .ok()
                .filter(|n| (1..=MAX_BUDGET).contains(n))
                .ok_or_else(help)
        };
        let (objective, limit) = match input {
            "" => return Ok(Self::Status),
            "pause" => return Ok(Self::Pause),
            "resume" => return Ok(Self::Resume),
            "clear" => return Ok(Self::Clear),
            "budget" | "--budget" => return Err(help()),
            _ => match input.split_once(char::is_whitespace) {
                Some(("budget", value)) => return budget(value.trim()).map(Self::Budget),
                Some(("--budget", value)) => {
                    let (limit, objective) = value
                        .trim_start()
                        .split_once(char::is_whitespace)
                        .ok_or_else(help)?;
                    (objective.trim(), Some(budget(limit)?))
                }
                _ => (input, None),
            },
        };
        if objective.is_empty() || objective.chars().count() > MAX_OBJECTIVE {
            return Err(help());
        }
        Ok(Self::Set {
            objective: objective.to_owned(),
            budget: limit,
        })
    }

    pub(in crate::app::agent) fn starts_run(&self) -> bool {
        matches!(self, Self::Set { .. } | Self::Resume)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Progress {
    pub(crate) objective: String,
    pub(super) status: String,
    pub(super) tokens: u64,
    pub(super) budget: Option<u64>,
    pub(super) seconds: u64,
    updated: u64,
    estimated: bool,
    note: Option<String>,
}

impl Progress {
    pub(in crate::app::agent) fn decode(value: &Json, thread: &str) -> Option<Self> {
        if value.get("threadId")?.as_str()? != thread {
            return None;
        }
        let number = |key| {
            value
                .get(key)?
                .as_number()
                .filter(|n| (0.0..=MAX_BUDGET as f64).contains(n) && n.fract() == 0.0)
                .map(|n| n as u64)
        };
        let objective = value.get("objective")?.as_str()?;
        if objective.is_empty() || objective.chars().count() > MAX_OBJECTIVE {
            return None;
        }
        let status = value.get("status")?.as_str()?;
        Some(Self {
            objective: objective.to_owned(),
            status: status.to_owned(),
            tokens: number("tokensUsed")?,
            budget: number("tokenBudget"),
            seconds: number("timeUsedSeconds")?,
            updated: number("updatedAt").unwrap_or(0),
            estimated: value.get("estimatedUsage").and_then(Json::as_bool) == Some(true),
            note: value
                .get("note")
                .and_then(Json::as_str)
                .map(|note| note.chars().take(builtin::MAX_NOTE).collect()),
        })
    }

    pub(in crate::app::agent) fn encode(&self, thread: &str) -> Json {
        Json::object([
            ("threadId", Json::String(thread.to_owned())),
            ("objective", Json::String(self.objective.clone())),
            ("status", Json::String(self.status.clone())),
            ("tokensUsed", Json::Number(self.tokens as f64)),
            ("timeUsedSeconds", Json::Number(self.seconds as f64)),
            (
                "tokenBudget",
                self.budget.map_or(Json::Null, |n| Json::Number(n as f64)),
            ),
            ("updatedAt", Json::Number(self.updated as f64)),
            ("estimatedUsage", Json::Bool(self.estimated)),
            ("note", self.note.clone().map_or(Json::Null, Json::String)),
        ])
    }

    pub(crate) fn active(&self) -> bool {
        self.status == "active"
    }

    pub(in crate::app::agent) fn resumable(&self) -> bool {
        matches!(
            self.status.as_str(),
            "active" | "paused" | "blocked" | "budgetLimited" | "usageLimited"
        )
    }

    pub(crate) fn status_label(&self) -> &'static str {
        match self.status.as_str() {
            "active" => t!("agent-goal-active"),
            "paused" => t!("agent-goal-paused"),
            "complete" => t!("agent-goal-complete"),
            "blocked" => t!("agent-goal-blocked"),
            "budgetLimited" => t!("agent-goal-budget-limited"),
            "usageLimited" => t!("agent-goal-usage-limited"),
            _ => t!("agent-goal-unknown"),
        }
    }

    pub(crate) fn usage_label(&self) -> String {
        let amount = self.budget.map_or_else(
            || format!("{} tokens", self.tokens),
            |budget| format!("{} / {budget} tokens", self.tokens),
        );
        if self.estimated {
            format!("≈{amount}")
        } else {
            amount
        }
    }

    pub(in crate::app::agent) fn report(&self) -> String {
        self.render(true)
    }

    pub(super) fn details(&self) -> String {
        self.render(false)
    }

    fn render(&self, markdown: bool) -> String {
        let render = |content: &str| {
            if markdown {
                review::plain(content)
            } else {
                content.to_owned()
            }
        };
        let mut body = format!(
            "{}\n\n{} · {}\n{}",
            render(&self.objective),
            self.status_label(),
            self.usage_label(),
            t!("agent-goal-accounting", seconds = self.seconds)
        );
        if let Some(note) = &self.note {
            body.push_str("\n\n");
            body.push_str(&render(note));
        }
        body
    }
}

impl AgentChat {
    pub(super) fn report_goal(&mut self) {
        let text = self
            .goal
            .as_ref()
            .map_or_else(|| t!("agent-goal-empty").to_owned(), Progress::report);
        self.messages.push(Message {
            role: Role::Assistant,
            text: text.into(),
        });
    }
}
