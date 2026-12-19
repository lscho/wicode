//! Long turns may keep making progress, but should not spin on one failed operation.
use super::*;

#[derive(Default)]
pub(super) struct ToolBudget {
    used: usize,
    failed: Option<(String, String, usize)>,
}

impl ToolBudget {
    pub(super) fn reserve(&mut self, count: usize) -> bool {
        if count > MAX_TOOLS - self.used {
            return false;
        }
        self.used += count;
        true
    }

    pub(super) fn repeating_failure(&self, call: &ai::ToolCall) -> bool {
        self.failed.as_ref().is_some_and(|(name, args, count)| {
            *count >= 3 && *name == call.name && *args == call.arguments
        })
    }

    pub(super) fn record(&mut self, call: &ai::ToolCall, status: ToolStatus) {
        if !matches!(
            status,
            ToolStatus::Failed | ToolStatus::Blocked | ToolStatus::Denied
        ) {
            self.failed = None;
        } else if let Some((name, args, count)) = &mut self.failed
            && *name == call.name
            && *args == call.arguments
        {
            *count += 1;
        } else {
            self.failed = Some((call.name.clone(), call.arguments.clone(), 1));
        }
    }
}

#[cfg(test)]
#[test]
fn reserve_batches_without_partially_consuming_the_remaining_budget() {
    let mut budget = ToolBudget::default();
    assert!(budget.reserve(32));
    assert!(budget.reserve(12));
    assert!(!budget.reserve(MAX_TOOLS));
    assert!(budget.reserve(MAX_TOOLS - 44));
    assert!(!budget.reserve(1));
    let mut call = ai::ToolCall {
        name: "run_command".into(),
        arguments: "a".into(),
        id: "test".into(),
    };
    for _ in 0..3 {
        assert!(!budget.repeating_failure(&call));
        budget.record(&call, ToolStatus::Failed);
    }
    assert!(budget.repeating_failure(&call));
    call.arguments = "b".into();
    assert!(!budget.repeating_failure(&call));
    budget.record(&call, ToolStatus::Done);
    call.arguments = "a".into();
    assert!(!budget.repeating_failure(&call));
}
