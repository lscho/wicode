//! Only retry when the request could not connect or was explicitly rate limited.
//! In particular, never resubmit incomplete streams, tool results or timeouts here.
use super::*;
use winc_editor::http::SendError;

fn delay(error: &ai::AiError) -> Option<Duration> {
    match error {
        ai::AiError::Send(SendError::Curl {
            code: Some(5..=7), ..
        }) => Some(Duration::from_millis(250)),
        ai::AiError::Status(429, _) => Some(Duration::from_secs(2)),
        _ => None,
    }
}

pub(super) fn request(
    send: impl Fn() -> Result<ai::Reply, ai::AiError>,
    cancel: &Cancel,
    emit: &dyn Fn(AgentEvent),
) -> Result<ai::Reply, ai::AiError> {
    let first = send();
    let Err(error) = &first else { return first };
    let Some(wait) = delay(error).filter(|_| !cancel.is_cancelled()) else {
        return first;
    };
    emit(AgentEvent::ModelRetry(describe_ai_error(error)));
    let deadline = std::time::Instant::now() + wait;
    loop {
        if cancel.is_cancelled() {
            return Err(ai::AiError::Send(SendError::Cancelled));
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return send();
        }
        std::thread::sleep(left.min(Duration::from_millis(40)));
    }
}

#[cfg(test)]
#[test]
fn interruption_is_not_retried_and_cancellation_interrupts_backoff() {
    let cancel = Cancel::default();
    for error in [
        ai::AiError::Incomplete,
        ai::AiError::Send(SendError::Timeout),
        ai::AiError::Status(401, None),
        ai::AiError::Status(500, None),
    ] {
        assert!(delay(&error).is_none());
    }
    let result = request(|| Err(ai::AiError::Status(429, None)), &cancel, &|_| {
        cancel.cancel()
    });
    assert!(matches!(
        result,
        Err(ai::AiError::Send(SendError::Cancelled))
    ));
}
