//! Some Codex versions send an early unified-exec failure only to the model.
//! Recover the paired call and result from the current turn of the local rollout.
use super::*;
use std::fs;
use std::io::{self, Seek, SeekFrom};

const TAIL_LIMIT: u64 = 4 << 20;

pub(super) struct Commands {
    path: PathBuf,
    offset: u64,
    seen: BTreeSet<String>,
}

impl Commands {
    pub(super) fn new(path: &str) -> Option<Self> {
        let path = PathBuf::from(path);
        if !path.is_absolute() || path.extension().is_none_or(|ext| ext != "jsonl") {
            return None;
        }
        let offset = fs::metadata(&path).map_or(0, |meta| meta.len());
        Some(Self {
            path,
            offset,
            seen: BTreeSet::new(),
        })
    }

    pub(super) fn observe(&mut self, item: &Json) {
        if get(item, "type") == "commandExecution" {
            self.seen.insert(get(item, "id").to_owned());
        }
    }

    pub(super) fn recover(&mut self, turn: &str, emit: &dyn Fn(AgentEvent)) {
        if let Ok(log) = tail(&self.path, self.offset) {
            self.recover_from(turn, log, emit);
        }
        self.seen.clear();
    }

    fn recover_from(&self, turn: &str, lines: impl BufRead, emit: &dyn Fn(AgentEvent)) {
        let mut active = false;
        let mut calls = BTreeMap::new();
        for line in lines.lines().map_while(Result::ok) {
            let Some(entry) = Json::parse(&line) else {
                continue;
            };
            let Some(payload) = entry.get("payload") else {
                continue;
            };
            let kind = get(payload, "type");
            if get(&entry, "type") == "event_msg" {
                if matches!(kind, "task_started" | "turn_started") {
                    if active {
                        break;
                    }
                    active = get(payload, "turn_id") == turn;
                }
                if active && matches!(kind, "task_complete" | "turn_aborted" | "turn_complete") {
                    break;
                }
            }
            if !active || get(&entry, "type") != "response_item" {
                continue;
            }
            let id = get(payload, "call_id");
            if id.is_empty() || self.seen.contains(id) {
                continue;
            }
            match kind {
                "function_call"
                    if matches!(get(payload, "name"), "exec_command" | "shell_command") =>
                {
                    if let Some(args) = Json::parse(get(payload, "arguments")) {
                        let command = get(&args, "cmd");
                        let command = if command.is_empty() {
                            get(&args, "command")
                        } else {
                            command
                        };
                        if !command.is_empty() {
                            let args = Json::object([
                                ("command", s(command)),
                                ("cwd", s(get(&args, "workdir"))),
                            ]);
                            calls.insert(id.to_owned(), truncate(&args.compact()));
                        }
                    }
                }
                "function_call_output" if let Some(arguments) = calls.remove(id) => {
                    if let Some(output) = failed_output(get(payload, "output")) {
                        emit(AgentEvent::Started(ai::ToolCall {
                            id: id.into(),
                            name: "run_command".into(),
                            arguments,
                        }));
                        let result = logs::CommandResult {
                            id: id.into(),
                            status: ToolStatus::Failed,
                            wire: ChatMessage::tool_result(id, ""),
                            output,
                        };
                        emit(if result.output.len() > FILE_LIMIT {
                            AgentEvent::CommandResult(result)
                        } else {
                            result.inline()
                        });
                    }
                }
                _ => {}
            }
        }
    }
}

fn tail(path: &Path, offset: u64) -> io::Result<impl BufRead> {
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("Expected a Codex rollout file"));
    }
    let mut file = fs::File::open(path)?;
    let end = file.metadata()?.len();
    let start = end.saturating_sub(TAIL_LIMIT).max(offset.min(end));
    file.seek(SeekFrom::Start(start))?;
    let mut lines = BufReader::new(file.take(end - start));
    if start > offset {
        // The first line may start before the tail window.
        lines.skip_until(b'\n')?;
    }
    Ok(lines)
}

fn failed_output(text: &str) -> Option<String> {
    let (header, output) = text.split_once("\nOutput:\n")?;
    let code = header.lines().find_map(|line| {
        line.strip_prefix("Process exited with code ")?
            .parse::<i32>()
            .ok()
    })?;
    (code != 0).then(|| format!("{}\nexit {code}", output.trim_end()))
}

#[cfg(test)]
#[test]
fn only_unreported_failures_from_the_current_turn_are_recovered() {
    let text = r#"
{"type":"event_msg","payload":{"type":"task_started","turn_id":"before"}}
{"type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":"other","arguments":"{\"cmd\":\"previous command\"}"}}
{"type":"response_item","payload":{"type":"function_call_output","call_id":"other","output":"Process exited with code 1\nOutput:\nprevious failure"}}
{"type":"event_msg","payload":{"type":"task_complete","turn_id":"before"}}
{"type":"event_msg","payload":{"type":"task_started","turn_id":"current"}}
{"type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":"missing","arguments":"{\"cmd\":\"current command\"}"}}
{"type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":"seen","arguments":"{\"cmd\":\"reported command\"}"}}
{"type":"response_item","payload":{"type":"function_call_output","call_id":"missing","output":"Process exited with code 7\nOutput:\npermission denied\n"}}
{"type":"response_item","payload":{"type":"function_call_output","call_id":"seen","output":"Process exited with code 1\nOutput:\nreported failure"}}
{"type":"event_msg","payload":{"type":"task_complete","turn_id":"current"}}
"#;
    let mut history = Commands {
        path: PathBuf::new(),
        offset: 0,
        seen: BTreeSet::new(),
    };
    history.observe(&Json::object([
        ("type", s("commandExecution")),
        ("id", s("seen")),
    ]));
    let events = std::cell::RefCell::new(Vec::new());
    history.recover_from("current", text.as_bytes(), &|event| {
        events.borrow_mut().push(event.inline_command_result())
    });
    let events = events.into_inner();
    assert!(
        matches!(&events[..], [AgentEvent::Started(call), AgentEvent::Result { id, status: ToolStatus::Failed, output, .. }]
        if call.id == "missing" && call.arguments.contains("current command") && *id == call.id && output == "permission denied\nexit 7")
    );
}
