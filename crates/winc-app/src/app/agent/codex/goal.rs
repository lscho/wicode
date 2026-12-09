//! The installed Codex runtime owns persistent goals and automatic continuation.
use super::*;

use super::super::goals::{Progress, Request};

#[cfg(all(test, unix))]
mod tests;

impl Request {
    pub(super) fn send(
        &self,
        rpc: &mut Connection,
        id: u32,
        thread: &str,
        user: bool,
    ) -> Result<(), String> {
        let mut fields = vec![("threadId", s(thread))];
        if *self != Self::Status {
            fields.push(("origin", s(if user { "user" } else { "automatic" })));
        }
        let method = match self {
            Self::Status => "thread/goal/get",
            Self::Clear => "thread/goal/clear",
            other => {
                match other {
                    Self::Set { objective, budget } => {
                        fields.push(("objective", s(objective)));
                        fields.push(("status", s("active")));
                        if let Some(budget) = budget {
                            fields.push(("tokenBudget", Json::Number(*budget as f64)));
                        }
                    }
                    Self::Resume => fields.push(("status", s("active"))),
                    Self::Pause => fields.push(("status", s("paused"))),
                    Self::Budget(budget) => {
                        fields.push(("tokenBudget", Json::Number(*budget as f64)))
                    }
                    _ => unreachable!(),
                }
                "thread/goal/set"
            }
        };
        rpc.request(id, method, Json::object(fields))
    }

    pub(super) fn result(&self, message: &Json, thread: &str) -> Result<Option<Progress>, String> {
        if let Some(error) = message.get("error") {
            if error.get("code").and_then(Json::as_number) == Some(-32601.0) {
                return Err(t!("agent-goal-unavailable").to_owned());
            }
            let message = get(error, "message");
            return Err(if message.is_empty() {
                t!("agent-goal-unavailable").to_owned()
            } else {
                truncate(message)
            });
        }
        let result = message.get("result").ok_or_else(invalid)?;
        if *self == Self::Clear {
            result
                .get("cleared")
                .and_then(Json::as_bool)
                .ok_or_else(invalid)?;
            return Ok(None);
        }
        let result = decode(result, thread)?;
        if result.is_none() && *self != Self::Status {
            return Err(invalid());
        }
        Ok(result)
    }
}

fn invalid() -> String {
    t!("agent-goal-invalid").to_owned()
}

pub(super) fn decode(value: &Json, thread: &str) -> Result<Option<Progress>, String> {
    match value.get("goal") {
        Some(Json::Null) => Ok(None),
        Some(value) => Progress::decode(value, thread)
            .map(Some)
            .ok_or_else(invalid),
        None => Err(invalid()),
    }
}

pub(super) fn direct(
    rpc: &mut Connection,
    thread: &str,
    request: &Request,
    user: bool,
    cancel: &Cancel,
) -> Result<Option<Progress>, String> {
    const ID: u32 = 15;
    request.send(rpc, ID, thread, user)?;
    let until = Instant::now() + Duration::from_secs(30);
    while !cancel.is_cancelled() && Instant::now() < until {
        if let Some(message) = rpc.poll()?
            && message.get("id").and_then(Json::as_number) == Some(f64::from(ID))
            && message.get("method").is_none()
        {
            return request.result(&message, thread);
        }
    }
    Err(if cancel.is_cancelled() {
        t!("agent-turn-interrupted")
    } else {
        t!("agent-goal-timeout")
    }
    .to_owned())
}
