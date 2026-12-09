//! Keep command deltas on the worker. Desktop events carry brief previews and
//! saved objects, while provider history keeps its existing output budget.
use super::*;
use std::time::Instant;

#[derive(Default)]
struct Stream {
    prefix: String,
    tail: String,
    bytes: usize,
    updated: Option<Instant>,
}

impl Stream {
    fn append(&mut self, text: &str) {
        self.bytes = self.bytes.saturating_add(text.len());
        // Once a character crosses the cap, all further bytes belong to the tail.
        let split = if self.tail.is_empty() {
            prefix_end(text, PREFIX_LIMIT - self.prefix.len())
        } else {
            0
        };
        self.prefix.push_str(&text[..split]);
        let rest = &text[split..];
        if rest.len() >= EDGE {
            self.tail.clear();
            self.tail.push_str(tail(rest));
        } else if !rest.is_empty() {
            let start = self.tail.len().saturating_sub(EDGE - rest.len());
            self.tail.drain(..suffix_start(&self.tail, start));
            self.tail.push_str(rest);
        }
    }

    fn live_preview(&mut self) -> Option<String> {
        let now = Instant::now();
        if self
            .updated
            .is_some_and(|last| now - last < Duration::from_millis(80))
        {
            return None;
        }
        self.updated = Some(now);
        Some(if self.tail.is_empty() {
            preview(&self.prefix)
        } else {
            excerpt(&self.prefix, &self.tail)
        })
    }

    fn finish(mut self, diagnostic: &str) -> (String, bool) {
        if !diagnostic.is_empty() {
            let recent = if self.tail.is_empty() {
                &self.prefix
            } else {
                &self.tail
            };
            if recent.lines().last() != Some(diagnostic) {
                if !recent.is_empty() && !recent.ends_with('\n') {
                    // Built-in commands normally provide the fully separated streams.
                    // Only interrupted commands and native short replies use this path.
                    self.append("\n");
                }
                self.append(diagnostic);
            }
        }
        let limited = !self.tail.is_empty();
        if limited {
            self.prefix.push('\n');
            self.prefix.push_str(t!("agent-log-limit-marker"));
            self.prefix.push('\n');
            self.prefix.push_str(&self.tail);
        }
        (self.prefix, limited)
    }
}

fn tail(text: &str) -> &str {
    &text[suffix_start(text, text.len().saturating_sub(EDGE))..]
}

fn excerpt(head: &str, end: &str) -> String {
    let prefix = &head[..prefix_end(head, EDGE)];
    format!(
        "{}\n…\n{}",
        prefix.trim_end_matches('\n'),
        tail(end).trim_start_matches('\n')
    )
}

fn preview(text: &str) -> String {
    if text.len() <= INLINE {
        text.to_owned()
    } else {
        excerpt(text, text)
    }
}

/// A native completion can contain only an exit status or a shorter aggregate
/// than the deltas. Use the more complete stream and keep the terminal status.
fn complete(stream: Stream, output: String, status: ToolStatus, native: bool) -> (String, bool) {
    if stream.bytes > 0 && output.is_empty() {
        return stream.finish("");
    }
    if stream.bytes > 0
        && !output.trim().contains('\n')
        && (exit_code(&output).is_some() || status == ToolStatus::Failed && output.len() < 1024)
    {
        return stream.finish(output.trim());
    }
    if native && stream.bytes > 0 {
        let (body, exit) = output
            .rsplit_once('\n')
            .filter(|(_, last)| exit_code(last).is_some())
            .unwrap_or((&output, ""));
        if stream.bytes > body.trim_end_matches('\n').len().saturating_add(1) {
            return stream.finish(exit);
        }
    }
    cap(output)
}

fn cap(output: String) -> (String, bool) {
    if output.len() > LIMIT {
        let mut capped = Stream::default();
        capped.append(&output);
        return capped.finish("");
    }
    (output, false)
}

fn archive(
    store: Option<&checkpoint::Store>,
    output: &str,
    limited: bool,
) -> (String, Option<Record>) {
    let record = (output.len() > INLINE || limited).then(|| Record {
        object: store.and_then(|store| Object::save(store, output).ok()),
        limited,
    });
    (preview(output), record)
}

pub(in crate::app::agent) fn snapshot(
    store: Option<&checkpoint::Store>,
    output: String,
) -> Option<(String, Record)> {
    if output.len() <= INLINE {
        return None;
    }
    let (output, limited) = cap(output);
    let (preview, record) = archive(store, &output, limited);
    Some((preview, record?))
}

fn update(
    store: Option<&checkpoint::Store>,
    id: String,
    output: &str,
    limited: bool,
) -> AgentEvent {
    let (preview, record) = archive(store, output, limited);
    AgentEvent::CommandOutput {
        id,
        preview,
        record,
    }
}

pub(in crate::app::agent) fn capture(
    store: Option<checkpoint::Store>,
    native: bool,
    emit: impl Fn(AgentEvent) + Send + Sync,
) -> impl Fn(AgentEvent) + Send + Sync {
    let streams = Mutex::new(BTreeMap::<String, Stream>::new());
    move |event| {
        let mut streams = streams.lock().unwrap_or_else(PoisonError::into_inner);
        let result = match event {
            AgentEvent::Started(ref call) if call.name == "run_command" => {
                streams.entry(call.id.clone()).or_default();
                emit(event);
                return;
            }
            AgentEvent::Log(id, text) if streams.contains_key(&id) => {
                let stream = streams.get_mut(&id).unwrap();
                stream.append(&text);
                if let Some(preview) = stream.live_preview() {
                    emit(AgentEvent::CommandOutput {
                        id,
                        preview,
                        record: None,
                    });
                }
                return;
            }
            AgentEvent::CommandResult(result) => result,
            AgentEvent::Result {
                id,
                status,
                wire,
                output,
            } if streams.contains_key(&id) => CommandResult {
                id,
                status,
                wire,
                output,
            },
            AgentEvent::CommandOutput {
                ref id,
                record: Some(_),
                ..
            } => {
                // A replay can reuse the previous command's existing object.
                streams.remove(id);
                emit(event);
                return;
            }
            AgentEvent::Done => {
                for (id, stream) in std::mem::take(&mut *streams) {
                    if stream.bytes != 0 {
                        let (output, limited) = stream.finish("");
                        emit(update(store.as_ref(), id, &output, limited));
                    }
                }
                emit(event);
                return;
            }
            _ => {
                emit(event);
                return;
            }
        };
        let stream = streams.remove(&result.id).unwrap_or_default();
        let (output, limited) = complete(stream, result.output, result.status, native);
        emit(update(store.as_ref(), result.id.clone(), &output, limited));
        emit(AgentEvent::Result {
            id: result.id,
            status: result.status,
            wire: result.wire,
            output: String::new(),
        });
    }
}
