//! Explicit per-project commands at the boundaries of a local model turn.
use super::*;
use std::fs::{self, File};
use std::io::{self, Read};

const FILE: &str = "hooks.json";
const LIMIT: usize = 16 * 1024;
pub(super) const BEFORE: &str = "agent_before_turn";
pub(super) const AFTER: &str = "agent_after_turn";

pub(super) enum Request {
    Show,
    Set {
        before: bool,
        command: Option<String>,
    },
}

impl Request {
    pub(super) fn parse(args: &str) -> Result<Self, String> {
        if args.is_empty() {
            return Ok(Self::Show);
        }
        let (verb, command) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
        let command = command.trim();
        match (verb, command) {
            ("clear", "before" | "after") => Ok(Self::Set {
                before: command == "before",
                command: None,
            }),
            ("before" | "after", command) if !command.is_empty() => Ok(Self::Set {
                before: verb == "before",
                command: Some(command.to_owned()),
            }),
            _ => Err(t!("agent-hooks-usage").to_owned()),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Plan {
    pub before: Option<String>,
    pub after: Option<String>,
    pub after_ready: bool,
}

impl Plan {
    pub(super) fn encode(&self) -> Json {
        let value = |command: &Option<String>| command.clone().map_or(Json::Null, Json::String);
        Json::object([
            ("before", value(&self.before)),
            ("after", value(&self.after)),
        ])
    }

    pub(super) fn decode(value: &Json) -> Option<Self> {
        let command = |name| match value.get(name)? {
            Json::String(cmd) if !cmd.trim().is_empty() => Some(Some(cmd.clone())),
            Json::Null => Some(None),
            _ => None,
        };
        Some(Self {
            before: command("before")?,
            after: command("after")?,
            after_ready: false,
        })
    }

    fn read(directory: &Path) -> Result<Self, String> {
        let invalid = || t!("agent-hooks-invalid").to_owned();
        let file = match File::open(directory.join(FILE)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error.to_string()),
        };
        let mut data = String::new();
        file.take((LIMIT + 1) as u64)
            .read_to_string(&mut data)
            .map_err(|error| error.to_string())?;
        if data.len() > LIMIT {
            return Err(invalid());
        }
        Json::parse(&data)
            .and_then(|value| Self::decode(&value))
            .ok_or_else(invalid)
    }

    pub(super) fn load(directory: Option<&Path>) -> Self {
        directory
            .and_then(|dir| Self::read(dir).ok())
            .unwrap_or_default()
    }

    pub(super) fn text(&self) -> String {
        let entries = [
            (self.before.as_deref(), t!("agent-hooks-before")),
            (self.after.as_deref(), t!("agent-hooks-after")),
        ];
        let text = entries
            .into_iter()
            .filter_map(|(command, label)| Some(format!("{label}\n{}\n", command?)))
            .collect::<Vec<_>>()
            .join("\n");
        if text.is_empty() {
            t!("agent-hooks-empty").to_owned()
        } else {
            text
        }
    }
}

pub(super) fn apply(directory: Option<&Path>, request: Request) -> Result<Plan, String> {
    let directory = directory.ok_or_else(|| t!("agent-memory-project-needed").to_owned())?;
    let Request::Set { before, command } = request else {
        return Plan::read(directory);
    };
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("hooks.lock"))
        .map_err(|error| error.to_string())?;
    lock.lock().map_err(|error| error.to_string())?;
    let mut plan = Plan::read(directory)?;
    if before {
        plan.before = command;
    } else {
        plan.after = command;
    }
    let data = plan.encode().compact();
    if data.len() > LIMIT {
        return Err(t!("agent-hooks-limit").to_owned());
    }
    sessions::atomic(directory, FILE, data.as_bytes()).map_err(|error| error.to_string())?;
    Ok(plan)
}

pub(super) struct Runner<'a> {
    pub shell: &'a Shell,
    pub scope: permissions::Scope,
    pub cancel: &'a Cancel,
    pub receipts: &'a [recovery::Receipt],
    pub emit: &'a job::Events,
    pub ask: &'a dyn Fn(ApprovalRequest) -> Decision,
}

impl Runner<'_> {
    pub(super) fn after(&self, files: Option<&mut Files>, command: &str) {
        let error = if self.scope.read_only() {
            self.scope.blocked_reason()
        } else if let Some(files) = files {
            self.run(files, AFTER, command);
            return;
        } else {
            t!("agent-workspace-needed")
        };
        (self.emit)(AgentEvent::Failed(error.to_owned()));
    }

    pub(super) fn run(
        &self,
        files: &mut Files,
        name: &str,
        command: &str,
    ) -> (ToolStatus, String, bool) {
        let mut call = ai::ToolCall {
            id: sessions::new_id(),
            name: name.into(),
            arguments: Json::object([("command", Json::String(command.to_owned()))]).compact(),
        };
        (self.emit)(AgentEvent::Started(call.clone()));
        let receipt = recovery::Receipt::find(self.receipts, &call);
        let (status, text) = if let Some(receipt) = receipt {
            if let Some((record, preview)) = &receipt.log {
                (self.emit)(AgentEvent::CommandOutput {
                    id: call.id.clone(),
                    preview: preview.clone(),
                    record: Some(record.clone()),
                });
            }
            (receipt.status, receipt.output.clone())
        } else {
            let emit = self.emit.clone();
            let id = call.id.clone();
            let log = Arc::new(move |text| emit(AgentEvent::Log(id.clone(), text)));
            call.name = "run_command".into();
            match execute(
                files,
                self.shell,
                &call,
                self.cancel,
                self.scope.command_policy(),
                &|request| (self.ask)(request),
                log,
                &|event| (self.emit)(event),
            ) {
                Ok(Some((text, _))) => (ToolStatus::Done, text),
                Ok(None) => (ToolStatus::Denied, t!("agent-tool-denied").to_owned()),
                Err(error) => (ToolStatus::Failed, error),
            }
        };
        let wire = ChatMessage::new("assistant", "");
        (self.emit)(if text.len() > FILE_LIMIT {
            AgentEvent::CommandResult(logs::CommandResult {
                id: call.id,
                status,
                wire,
                output: text.clone(),
            })
        } else {
            AgentEvent::Result {
                id: call.id,
                status,
                wire,
                output: text.clone(),
            }
        });
        (status, text, receipt.is_some())
    }
}

impl App {
    pub(super) fn manage_agent_hooks(&mut self, request: Request) -> Result<(), String> {
        if self.editor.root().is_some_and(winc_backend::is_remote) {
            return Err(t!("agent-local-only").to_owned());
        }
        let show = matches!(request, Request::Show);
        let plan = apply(self.agent.chat.sessions.directory.as_deref(), request)?;
        if show {
            self.show_agent_detail(t!("agent-hooks-label"), &plan.text(), "hooks.txt");
        } else {
            self.notify(
                crate::app::NoticeKind::Info,
                t!("agent-hooks-saved").to_owned(),
            );
        }
        Ok(())
    }
}
