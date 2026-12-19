//! Preflight a contiguous set of independent file changes before the first
//! approval. Each actual commit still has its own permission and revision check.
use super::*;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Batch {
    pending: VecDeque<Result<Arc<Edit>, String>>,
}

pub(super) fn is_edit(call: &ai::ToolCall) -> bool {
    matches!(call.name.as_str(), "write_file" | "edit_file")
}

impl Batch {
    pub(super) fn empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub(super) fn prepare(
        &mut self,
        files: &mut Files,
        calls: &[ai::ToolCall],
        eligible: impl Fn(&ai::ToolCall) -> bool,
        cancel: &Cancel,
    ) {
        let mut seen = BTreeSet::new();
        let mut group = Vec::new();
        for call in calls.iter().take(16) {
            if !is_edit(call) || !eligible(call) {
                break;
            }
            let path = ToolArgs::parse(call)
                .string("path")
                .and_then(|s| files::relative(&s).ok());
            if path.is_some_and(|p| !seen.insert(p)) {
                break;
            }
            group.push(call);
        }
        let count = group.len();
        for call in group {
            let result = (|| {
                if cancel.is_cancelled() {
                    return Err("Cancelled".to_owned());
                }
                let guide = tool_guidance(files, &ToolArgs::parse(call))?;
                if !guide.is_empty() {
                    return Err(format!(
                        "Read these newly discovered project instructions and resubmit if appropriate.\n{guide}"
                    ));
                }
                files.prepare(call)
            })();
            match result {
                Ok(edit) => self.pending.push_back(Ok(edit)),
                Err(error) => {
                    let msg = if count > 1 {
                        format!(
                            "Change {} failed preflight. Nothing in this batch was written. {error}",
                            self.pending.len() + 1
                        )
                    } else {
                        error
                    };
                    self.pending.clear();
                    self.pending.push_back(Err(msg));
                    self.pending.resize_with(count, || {
                        Err("Skipped. Resolve the failed preflight first.".into())
                    });
                    break;
                }
            }
        }
    }

    pub(super) fn apply(
        &mut self,
        files: &mut Files,
        call: &ai::ToolCall,
        cancel: &Cancel,
        ask: &impl Fn(ApprovalRequest) -> Decision,
    ) -> Execution {
        let edit = self.pending.pop_front().ok_or("Edit is unavailable")??;
        let result = apply_edit(files, call, edit, cancel, ask);
        if !matches!(result, Ok(Some(_))) {
            for remaining in &mut self.pending {
                let skipped = "Skipped after an earlier edit failed or was denied. Check already applied files before continuing.";
                *remaining = Err(skipped.to_owned());
            }
        }
        result
    }
}

#[cfg(test)]
#[test]
fn batch_preflight_denial_and_revision_checks_protect_each_target() {
    let root = tempfile::tempdir().unwrap();
    let mut files = Files::open(root.path(), Buffers::new()).unwrap();
    let call = |i: &str, name: &str, args: &str| ai::ToolCall {
        id: i.into(),
        name: name.into(),
        arguments: args.into(),
    };
    let a = call("1", "write_file", r#"{"path":"a","content":"first"}"#);
    let b = call(
        "2",
        "edit_file",
        r#"{"path":"b","old_text":"old","new_text":"second"}"#,
    );
    let cancel = Cancel::default();
    let mut batch = Batch::default();
    let calls = [a, b];
    batch.prepare(&mut files, &calls, |_| true, &cancel);
    for call in &calls {
        assert!(
            batch
                .apply(&mut files, call, &cancel, &|_| panic!("no approval"))
                .is_err()
        );
    }
    assert!(!root.path().join("a").exists());
    std::fs::write(root.path().join("b"), "old").unwrap();
    batch.prepare(&mut files, &calls, |_| true, &cancel);
    assert!(
        batch
            .apply(&mut files, &calls[0], &cancel, &|_| Decision::Deny)
            .unwrap()
            .is_none()
    );
    assert!(
        batch
            .apply(&mut files, &calls[1], &cancel, &|_| panic!())
            .is_err()
    );
    batch.prepare(&mut files, &calls, |_| true, &cancel);
    batch
        .apply(&mut files, &calls[0], &cancel, &|_| Decision::Allow)
        .unwrap();
    std::fs::write(root.path().join("b"), "user").unwrap();
    assert!(
        batch
            .apply(&mut files, &calls[1], &cancel, &|_| Decision::Allow)
            .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("b")).unwrap(),
        "user"
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join("a")).unwrap(),
        "first"
    );
}
