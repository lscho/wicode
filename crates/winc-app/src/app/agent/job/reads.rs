//! Only contiguous independent reads can overlap. All reporting and guidance
//! discovery stays in model order on the owning turn.
use super::*;
use std::collections::VecDeque;

pub(super) fn independent(
    calls: &[ai::ToolCall],
    allowed: impl Fn(&ai::ToolCall) -> bool,
) -> &[ai::ToolCall] {
    let mut n = 0;
    for call in calls.iter().take(4) {
        if !files::is_read(&call.name)
            || !allowed(call)
            || calls[..n].iter().any(|prior| {
                prior.id == call.id
                    || (prior.name == call.name && prior.arguments == call.arguments)
            })
        {
            break;
        }
        n += 1;
    }
    &calls[..n]
}

pub(super) fn ordered(
    calls: &[ai::ToolCall],
    read: impl Fn(&ai::ToolCall) -> Result<String, String> + Sync,
) -> VecDeque<Result<String, String>> {
    std::thread::scope(|scope| {
        let handles = calls
            .iter()
            .map(|call| std::thread::Builder::new().spawn_scoped(scope, || read(call)))
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .zip(calls)
            .map(|(handle, call)| match handle {
                Ok(h) => h
                    .join()
                    .unwrap_or_else(|_| Err("File read interrupted".to_owned())),
                Err(_) => read(call),
            })
            .collect()
    })
}

#[cfg(test)]
#[test]
fn independent_reads_overlap_in_order_and_stop_at_barriers() {
    let calls = ["read_file", "list_files", "edit_file", "search_files"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| ai::ToolCall {
            id: i.to_string(),
            name: name.into(),
            arguments: "{}".into(),
        })
        .collect::<Vec<_>>();
    let batch = independent(&calls, |_| true);
    assert_eq!(batch.len(), 2);
    assert_eq!(independent(&calls, |c| c.id != "1").len(), 1);
    let (tx, rx) = std::sync::mpsc::channel();
    let rx = Mutex::new(rx);
    let out = ordered(batch, |c| {
        if c.id == "0" {
            rx.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(2))
                .unwrap();
        } else {
            tx.send(()).unwrap();
        }
        Ok(c.id.clone())
    });
    assert_eq!(out, [Ok("0".into()), Ok("1".into())]);
}
