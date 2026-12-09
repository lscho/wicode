//! Project-scoped, private chat files. Each file starts with a small title/revision header
//! so opening the history picker does not parse every transcript.
use super::*;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
mod blocks;
pub(super) mod model_history;
mod prompts;
use blocks::Blocks;

#[derive(Default, Debug)]
pub(super) struct Sessions {
    pub(super) directory: Option<PathBuf>,
    pub(super) project: Option<PathBuf>,
    pub(super) root: Option<PathBuf>,
    id: String,
    revision: u64,
    name: Option<String>,
    archived: bool,
    show_archived: bool,
    entries: Vec<(String, String)>,
    query: String,
    wire_blocks: Blocks,
    archived_wire_blocks: Blocks,
    deferred_wire: Option<Arc<model_history::StoredModelHistory>>,
    history_blocks: Blocks,
    change_blocks: Blocks,
    page: usize,
}
const PAGE: usize = 5;

#[derive(Debug)]
pub(super) struct Search {
    id: u64,
    cancel: Cancel,
    query: String,
    archived: bool,
    matches: std::sync::mpsc::Receiver<Vec<(String, String)>>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(super) fn new_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    format!(
        "{:x}-{:x}-{:x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        std::process::id(),
        NEXT_TICKET.fetch_add(1, Ordering::Relaxed)
    )
}

fn json_text(s: &str) -> Json {
    Json::String(s.to_owned())
}
fn string<'a>(obj: &'a Json, key: &str) -> Option<&'a str> {
    obj.get(key)?.as_str()
}

fn write_call(call: &ai::ToolCall) -> Json {
    Json::object([
        ("id", json_text(&call.id)),
        ("name", json_text(&call.name)),
        ("args", json_text(&call.arguments)),
    ])
}
fn read_call(value: &Json) -> Option<ai::ToolCall> {
    Some(ai::ToolCall {
        id: string(value, "id")?.into(),
        name: string(value, "name")?.into(),
        arguments: string(value, "args")?.into(),
    })
}
fn write_message(m: &Message) -> Json {
    encode_message(m, false)
}
fn encode_message(m: &Message, with_expansion: bool) -> Json {
    let mut role = match &m.role {
        Role::User | Role::UserWithImages(_) => json_text("user"),
        Role::Assistant | Role::Review(_) => json_text("assistant"),
        Role::Partial => json_text("partial"),
        Role::Notice => json_text("notice"),
        Role::Tool(tool) => Json::object([
            ("call", write_call(&tool.call)),
            ("expanded", Json::Bool(with_expansion && tool.expanded)),
            (
                "status",
                json_text(match tool.status {
                    ToolStatus::Running => "running",
                    ToolStatus::Done => "done",
                    ToolStatus::Verified => "verified",
                    ToolStatus::Uncertain => "uncertain",
                    ToolStatus::Failed => "failed",
                    ToolStatus::Denied => "denied",
                    ToolStatus::Blocked => "blocked",
                    ToolStatus::Interrupted => "interrupted",
                }),
            ),
        ]),
    };
    if let (Role::Tool(tool), Json::Object(fields)) = (&m.role, &mut role) {
        if let Some(read) = &tool.history.command_read {
            fields.insert(
                "command_read".into(),
                Json::object([
                    ("kind", json_text(read.kind.key())),
                    ("target", json_text(&read.target)),
                ]),
            );
        }
        if let Some(label) = &tool.history.mcp {
            fields.insert(
                "mcp".into(),
                Json::object([
                    ("server", json_text(&label.server)),
                    ("tool", json_text(&label.name)),
                ]),
            );
        }
        if let Some(media) = &tool.history.media {
            fields.insert("media".into(), media.encode());
        }
        if tool.history.approved_automatically {
            fields.insert("automatic_approval".into(), Json::Bool(true));
        }
        if !tool.history.children.is_empty() {
            fields.insert(
                "children".into(),
                Json::Array(
                    tool.history
                        .children
                        .iter()
                        .map(codex::children::Link::encode)
                        .collect(),
                ),
            );
        }
        if let Some(child) = &tool.history.delegated {
            fields.insert("delegated".into(), child.encode());
        }
        if let Some(log) = &tool.history.log {
            fields.insert("command_log".into(), log.encode());
        }
        if with_expansion && let Some(open) = tool.history.group_open {
            fields.insert("group_open".into(), Json::Bool(open));
        }
    }
    let mut fields = vec![("role", role), ("text", json_text(&m.text))];
    if let Role::Review(report) = &m.role {
        fields.push(("review", report.encode()));
    }
    if let Role::UserWithImages(images) = &m.role {
        fields.push((
            "sent_images",
            Json::Array(images.iter().map(images::SentImage::encode).collect()),
        ));
    }
    Json::object(fields)
}
fn read_message(value: &Json) -> Option<Message> {
    let r = value.get("role")?;
    let role = match r.as_str() {
        Some("user") => images::SentImage::decode_role(value.get("sent_images")),
        Some("assistant") => value
            .get("review")
            .and_then(review::Report::decode)
            .map_or(Role::Assistant, |report| Role::Review(Arc::new(report))),
        Some("partial") => Role::Partial,
        Some("notice") => Role::Notice,
        None => Role::Tool(Activity {
            call: read_call(r.get("call")?)?,
            expanded: r.get("expanded")?.as_bool()?,
            history: ActivityHistory {
                group_open: r.get("group_open").and_then(Json::as_bool),
                command_read: r.get("command_read").and_then(|v| {
                    Some(ReadCommand {
                        kind: ReadKind::parse(string(v, "kind")?)?,
                        target: string(v, "target")?.to_owned(),
                    })
                }),
                mcp: r.get("mcp").and_then(|v| {
                    Some(mcp::ToolLabel {
                        server: string(v, "server")?.to_owned(),
                        name: string(v, "tool")?.to_owned(),
                    })
                }),
                media: r.get("media").map(mcp::media::Media::decode).map(Arc::new),
                approved_automatically: r.get("automatic_approval").and_then(Json::as_bool)
                    == Some(true),
                children: r
                    .get("children")
                    .map_or_else(Vec::new, codex::children::Link::decode),
                delegated: r
                    .get("delegated")
                    .and_then(delegation::Snapshot::decode)
                    .map(Arc::new),
                log: r
                    .get("command_log")
                    .and_then(logs::Record::decode)
                    .map(Arc::new),
            },
            status: match string(r, "status")? {
                "done" => ToolStatus::Done,
                "verified" => ToolStatus::Verified,
                "uncertain" => ToolStatus::Uncertain,
                "failed" => ToolStatus::Failed,
                "denied" => ToolStatus::Denied,
                "blocked" => ToolStatus::Blocked,
                "running" | "interrupted" => ToolStatus::Interrupted,
                _ => return None,
            },
        }),
        _ => return None,
    };
    Some(Message {
        role,
        text: string(value, "text")?.into(),
    })
}
fn write_change(c: &Change) -> Json {
    Json::object([
        ("path", json_text(&c.path)),
        (
            "disk",
            c.disk
                .as_ref()
                .map_or(Json::Null, checkpoint::DiskChange::json),
        ),
        ("before", c.before.as_deref().map_or(Json::Null, json_text)),
        ("after", json_text(&c.after)),
        (
            "turn",
            c.turn.map_or(Json::Null, |n| Json::Number(n as f64)),
        ),
    ])
}

fn read_change(c: &Json) -> Option<Change> {
    let disk = match c.get("disk") {
        None | Some(Json::Null) => None,
        Some(d) => Some(checkpoint::DiskChange::parse(d)?),
    };
    Some(Change {
        path: disk.as_ref().map_or_else(
            || string(c, "path").map(str::to_owned),
            |d| Some(d.path.display().to_string()),
        )?,
        disk,
        before: string(c, "before").map(str::to_owned),
        after: string(c, "after")?.into(),
        turn: c.get("turn").and_then(Json::as_number).map(|n| n as usize),
    })
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid Winc chat file")
}

fn matches_message(row: &Message, query: &str) -> bool {
    let contains = |s: &str| s.to_lowercase().contains(query);
    contains(&row.text)
        || matches!(&row.role, Role::Tool(activity)
        if contains(&activity.call.name) || contains(&activity.call.arguments))
}

fn saved_matches(dir: &Path, id: &str, index: &mut blocks::MatchIndex<'_>) -> bool {
    fs::read_to_string(dir.join(format!("{id}.jsonl")))
        .ok()
        .and_then(|s| Json::parse(s.split_once('\n')?.1))
        .is_some_and(|body| index.matches(&body))
}
fn header(path: &Path) -> io::Result<(String, u64, bool)> {
    let mut line = String::new();
    BufReader::new(File::open(path)?).read_line(&mut line)?;
    let h = Json::parse(&line).ok_or_else(invalid)?;
    Ok((
        string(&h, "title").ok_or_else(invalid)?.into(),
        h.get("revision")
            .and_then(Json::as_number)
            .ok_or_else(invalid)? as u64,
        h.get("archived").and_then(Json::as_bool).unwrap_or(false),
    ))
}
pub(super) fn atomic(parent: &Path, name: &str, data: &[u8]) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist(parent.join(name))?;
    Ok(())
}
pub(super) fn project_directory(state: &Path, project: &Path) -> Option<PathBuf> {
    let key = if winc_backend::is_remote(project) {
        project.to_owned()
    } else {
        project
            .canonicalize()
            .unwrap_or_else(|_| project.to_owned())
    };
    let hash = Sha256::digest(key.as_os_str().as_encoded_bytes());
    Some(
        state
            .parent()?
            .join("agent-chats")
            .join(format!("{hash:x}")),
    )
}

impl Sessions {
    pub(super) fn same_project(&self, other: &Self) -> bool {
        self.project == other.project && self.directory == other.directory
    }

    fn scan(&mut self) {
        self.entries = self.directory.as_deref().map_or_else(Vec::new, |dir| {
            Self::scan_files(dir, self.show_archived, "", &Cancel::default())
        });
        self.page = 0;
    }

    fn scan_files(
        dir: &Path,
        show_archived: bool,
        query: &str,
        cancel: &Cancel,
    ) -> Vec<(String, String)> {
        let Ok(files) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        let mut index = blocks::MatchIndex::new(dir, query, cancel);
        for file in files.flatten() {
            if cancel.is_cancelled() {
                break;
            }
            let path = file.path();
            if path.extension().is_none_or(|ext| ext != "jsonl") {
                continue;
            }
            if let Some(id) = path.file_stem().and_then(|s| s.to_str())
                && let Ok((title, _, archived)) = header(&path)
                && archived == show_archived
                && (query.is_empty()
                    || title.to_lowercase().contains(query)
                    || saved_matches(dir, id, &mut index))
            {
                entries.push((
                    file.metadata().and_then(|m| m.modified()).ok(),
                    id.to_owned(),
                    title,
                ));
            }
        }
        entries.sort_by(|a, b| b.cmp(a));
        entries
            .into_iter()
            .map(|(_, id, title)| (id, title))
            .collect()
    }
}

impl AgentChat {
    pub(crate) fn title(&self) -> String {
        if let Some(name) = &self.sessions.name {
            return name.clone();
        }
        self.messages
            .iter()
            .find(|m| m.is_user())
            .map(|m| {
                let text = m
                    .text
                    .split_once(comments::FEEDBACK_START)
                    .map_or(m.text.as_str(), |(text, _)| text);
                let goal =
                    text.strip_prefix("/goal ").and_then(|args| {
                        match goals::Request::parse(args).ok()? {
                            goals::Request::Set { objective, .. } => Some(objective),
                            _ => None,
                        }
                    });
                goal.as_deref()
                    .unwrap_or(text)
                    .split_whitespace()
                    .flat_map(|word| word.chars().chain(std::iter::once(' ')))
                    .take(65)
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .unwrap_or_else(|| t!("agent-new-chat").to_owned())
    }

    pub(super) fn workspace_title(&self) -> String {
        let title = self.title();
        if self.active_worktree().is_some() {
            t!("agent-worktree-title", title = title)
        } else {
            title
        }
    }

    fn write(&mut self, current: bool) -> io::Result<()> {
        let Some(dir) = self.sessions.directory.clone() else {
            return Ok(());
        };
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(&dir)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(".lock"))?;
        lock.lock()?;
        let title = self.title();
        let in_progress = self.running() && !self.final_reply;
        let stable = if in_progress {
            self.turn_start
        } else {
            self.messages.len()
        };
        let diff_comments = self.saved_diff_comments();
        let book = &mut self.sessions;
        let name = format!("{}.jsonl", book.id);
        // Another window continued the same chat. Preserve both continuations.
        if dir.join(&name).exists() && header(&dir.join(&name))?.1 != book.revision {
            book.id = new_id();
            book.revision = 0;
            if let Some(session) = &mut self.codex {
                session.fork = session.thread.is_some();
            }
        }
        let revision = book.revision + 1;
        let h = Json::object([
            ("title", json_text(&title)),
            ("revision", Json::Number(revision as f64)),
            ("archived", Json::Bool(book.archived)),
        ]);
        let (history_blocks, messages) = book.history_blocks.save(
            &dir,
            &self.messages,
            stable,
            blocks::visible_bytes,
            write_message,
        )?;
        let [(wire_blocks, wire), (archived_blocks, archived_wire)] =
            model_history::save_records(book, &dir, &self.wire, &self.branches.archived)?;
        let (change_blocks, changes) = book.change_blocks.save(
            &dir,
            &self.changes,
            self.changes.len(),
            |c| c.before.as_ref().map_or(0, String::len) + c.after.len(),
            write_change,
        )?;
        let body = Json::object([
            ("version", Json::Number(2.0)),
            ("in_progress", Json::Bool(in_progress)),
            (
                "streaming",
                self.streaming
                    .map_or(Json::Null, |row| Json::Number(row as f64)),
            ),
            (
                "pending_input",
                Json::Array(self.pending.iter().map(|s| json_text(s)).collect()),
            ),
            ("diff_comments", diff_comments),
            (
                "recovery",
                self.recovery
                    .as_ref()
                    .map_or(Json::Null, recovery::Recovery::encode),
            ),
            ("history_blocks", history_blocks),
            ("wire_blocks", wire_blocks),
            ("archived_wire_blocks", archived_blocks),
            ("archived_wire", archived_wire),
            ("branch_points", self.branches.metadata()),
            ("change_blocks", change_blocks),
            ("folded_code", prompts::write_folds(&self.folded_code)),
            (
                "review_annotations",
                Json::object(
                    self.messages
                        .iter()
                        .filter_map(|message| match &message.role {
                            Role::Review(report) => report.annotations(),
                            _ => None,
                        }),
                ),
            ),
            (
                "toggled_details",
                prompts::write_folds(&self.toggled_details),
            ),
            (
                "group_folds",
                Json::Object(
                    self.messages
                        .iter()
                        .enumerate()
                        .filter_map(|(i, m)| {
                            let Role::Tool(t) = &m.role else { return None };
                            Some((i.to_string(), Json::Bool(t.history.group_open?)))
                        })
                        .collect(),
                ),
            ),
            (
                "preview",
                self.worktree_preview
                    .as_ref()
                    .map_or(Json::Null, |(base, tip)| {
                        Json::Array(vec![json_text(base), json_text(tip)])
                    }),
            ),
            (
                "expanded",
                Json::Array(
                    self.messages
                        .iter()
                        .enumerate()
                        .filter_map(|(i, m)| {
                            matches!(&m.role, Role::Tool(t) if t.expanded)
                                .then_some(Json::Number(i as f64))
                        })
                        .collect(),
                ),
            ),
            (
                "draft",
                json_text(self.reply_draft.as_ref().unwrap_or(&self.input).text()),
            ),
            (
                "worktree",
                match &self.worktree {
                    None => Json::Null,
                    Some(tree) => Json::object([
                        (
                            "checkout",
                            json_text(tree.checkout.to_str().ok_or_else(invalid)?),
                        ),
                        ("cwd", json_text(tree.cwd.to_str().ok_or_else(invalid)?)),
                        ("id", json_text(&tree.id)),
                        ("local", Json::Bool(self.checkout == ChatCheckout::Local)),
                    ]),
                },
            ),
            ("name", book.name.as_deref().map_or(Json::Null, json_text)),
            (
                "codex_goal",
                self.goal
                    .as_ref()
                    .zip(
                        self.codex
                            .as_ref()
                            .filter(|c| !c.fork)
                            .and_then(|c| c.thread.as_deref()),
                    )
                    .map_or(Json::Null, |(goal, thread)| goal.encode(thread)),
            ),
            (
                "builtin_goal",
                self.goal
                    .as_ref()
                    .filter(|_| self.codex.is_none())
                    .map_or(Json::Null, |goal| goal.encode(&book.id)),
            ),
            (
                "codex",
                self.codex.as_ref().map_or(Json::Null, |c| {
                    Json::object([
                        ("thread", c.thread.as_deref().map_or(Json::Null, json_text)),
                        ("fork", Json::Bool(c.fork)),
                        (
                            "through",
                            c.through.as_deref().map_or(Json::Null, json_text),
                        ),
                        ("replay", Json::Array(c.replay.clone())),
                        (
                            "legacy_fork",
                            c.legacy.as_ref().map_or(Json::Null, |l| {
                                Json::object([
                                    ("thread", json_text(&l.thread)),
                                    (
                                        "inputs",
                                        Json::Array(
                                            l.inputs.iter().map(|s| json_text(s)).collect(),
                                        ),
                                    ),
                                ])
                            }),
                        ),
                        ("model", c.model.as_deref().map_or(Json::Null, json_text)),
                        (
                            "reasoning_effort",
                            c.effort.as_deref().map_or(Json::Null, json_text),
                        ),
                    ])
                }),
            ),
            ("patch", json_text(&self.patch)),
            (
                "usage",
                self.usage.map_or(Json::Null, |(n, l)| {
                    Json::Array(vec![
                        Json::Number(n as f64),
                        l.map_or(Json::Null, |v| Json::Number(v as f64)),
                    ])
                }),
            ),
            ("changes", changes),
            ("messages", messages),
            ("wire", wire),
        ]);
        atomic(
            &dir,
            &format!("{}.jsonl", book.id),
            format!("{}\n{}", h.compact(), body.compact()).as_bytes(),
        )?;
        book.revision = revision;
        if current {
            atomic(&dir, "current", book.id.as_bytes())?;
        }
        Ok(())
    }

    fn load(&mut self, id: &str) -> io::Result<()> {
        if Path::new(id).file_name().is_none_or(|name| name != id) {
            return Err(invalid());
        }
        let path = self
            .sessions
            .directory
            .as_ref()
            .ok_or_else(invalid)?
            .join(format!("{id}.jsonl"));
        let content = fs::read_to_string(path)?;
        let (h, body) = content.split_once('\n').ok_or_else(invalid)?;
        let h = Json::parse(h).ok_or_else(invalid)?;
        let revision = h
            .get("revision")
            .and_then(Json::as_number)
            .ok_or_else(invalid)? as u64;
        let mut body = Json::parse(body).ok_or_else(invalid)?;
        let version = body.get("version").and_then(Json::as_number);
        if !matches!(version, Some(1.0 | 2.0)) {
            return Err(invalid());
        }
        let dir = self.sessions.directory.as_deref().ok_or_else(invalid)?;
        let (history_blocks, mut messages) =
            Blocks::load(dir, &body, "history_blocks", "messages", read_message)?;
        self.branches = branching::Branches::read_metadata(body.get("branch_points"))?;
        self.sessions.history_blocks = history_blocks;
        self.folded_code = prompts::read_folds(body.get("folded_code"), messages.len());
        self.toggled_details = prompts::read_folds(body.get("toggled_details"), messages.len());
        if let Some(notes) = body.get("review_annotations").and_then(Json::as_object) {
            for message in &mut messages {
                if let Role::Review(report) = &mut message.role
                    && let Some(annotations) = notes.get(report.id())
                {
                    Arc::make_mut(report).load_annotations(annotations);
                }
            }
        }
        if let Some(folds) = body.get("group_folds").and_then(Json::as_object) {
            for (row, value) in folds {
                if let Ok(i) = row.parse::<usize>()
                    && let Some(Message {
                        role: Role::Tool(t),
                        ..
                    }) = messages.get_mut(i)
                {
                    t.history.group_open = value.as_bool();
                }
            }
        }
        if version == Some(2.0) {
            for value in body
                .get("expanded")
                .and_then(Json::as_array)
                .ok_or_else(invalid)?
            {
                let at = value.as_number().ok_or_else(invalid)? as usize;
                if let Some(Message {
                    role: Role::Tool(t),
                    ..
                }) = messages.get_mut(at)
                {
                    t.expanded = true;
                }
            }
        }
        self.recovery = recovery::Recovery::decode(body.get("recovery"), &messages)?;
        if let Some(r) = &self.recovery {
            r.mark_uncertain(&mut messages);
        }
        if body.get("in_progress").and_then(Json::as_bool) == Some(true)
            && self.recovery.as_ref().is_none_or(|r| r.notice.is_none())
        {
            let text = t!("agent-turn-interrupted").to_owned();
            let text = if let Some(r) = &mut self.recovery {
                r.notice = Some(messages.len());
                r.failure_text(&messages, text)
            } else {
                text
            };
            messages.push(Message {
                role: Role::Notice,
                text,
            });
        }
        self.worktree = match body.get("worktree") {
            None | Some(Json::Null) => None,
            Some(v) => Some(winc_editor::git::ChatWorktree {
                checkout: string(v, "checkout").ok_or_else(invalid)?.into(),
                cwd: string(v, "cwd").ok_or_else(invalid)?.into(),
                id: string(v, "id").ok_or_else(invalid)?.into(),
            }),
        };
        self.checkout = match body.get("worktree") {
            Some(tree)
                if self.worktree.is_some()
                    && tree.get("local").and_then(Json::as_bool) != Some(true) =>
            {
                ChatCheckout::Worktree
            }
            _ => ChatCheckout::Local,
        };
        self.sessions.name = string(&body, "name").map(str::to_owned);
        self.sessions.archived = h.get("archived").and_then(Json::as_bool).unwrap_or(false);
        self.codex = body
            .get("codex")
            .filter(|v| v.as_object().is_some())
            .map(|c| codex::Session {
                thread: string(c, "thread").map(str::to_owned),
                fork: c.get("fork").and_then(Json::as_bool).unwrap_or(false),
                through: string(c, "through").map(str::to_owned),
                legacy: c.get("legacy_fork").and_then(|l| {
                    Some(codex::LegacyFork {
                        thread: string(l, "thread")?.to_owned(),
                        inputs: l
                            .get("inputs")?
                            .as_array()?
                            .iter()
                            .map(|i| i.as_str().map(str::to_owned))
                            .collect::<Option<_>>()?,
                    })
                }),
                replay: c
                    .get("replay")
                    .and_then(Json::as_array)
                    .unwrap_or(&[])
                    .to_vec(),
                model: string(c, "model").map(str::to_owned),
                effort: string(c, "reasoning_effort")
                    .or_else(|| {
                        string(c, "effort").filter(|key| !matches!(*key, "off" | "default"))
                    })
                    .filter(|key| !key.trim().is_empty())
                    .map(str::to_owned),
            });
        self.patch = string(&body, "patch").unwrap_or_default().into();
        self.usage = body.get("usage").and_then(Json::as_array).and_then(|a| {
            Some((
                a.first()?.as_number()? as usize,
                a.get(1)?.as_number().map(|v| v as usize),
            ))
        });
        (self.sessions.change_blocks, self.changes) = if body.get("changes").is_some() {
            Blocks::load(dir, &body, "change_blocks", "changes", read_change)?
        } else {
            (Blocks::default(), Vec::new())
        };
        self.worktree_preview = body.get("preview").and_then(Json::as_array).and_then(|v| {
            Some((
                v.first()?.as_str()?.to_owned(),
                v.get(1)?.as_str()?.to_owned(),
            ))
        });
        self.messages = messages;
        if body.get("in_progress").and_then(Json::as_bool) == Some(true) {
            self.streaming = body
                .get("streaming")
                .and_then(Json::as_number)
                .map(|n| n as usize)
                .filter(|&i| {
                    self.messages
                        .get(i)
                        .is_some_and(|m| m.role == Role::Assistant)
                });
            self.finish_partial_reply();
        }
        self.input
            .set_text(string(&body, "draft").unwrap_or_default());
        self.goal = match &self.codex {
            Some(session) if !session.fork => session
                .thread
                .as_deref()
                .and_then(|thread| AgentGoalProgress::decode(body.get("codex_goal")?, thread)),
            None => body.get("builtin_goal").and_then(|record| {
                let mut goal = AgentGoalProgress::decode(record, id)?;
                goal.pause();
                Some(goal)
            }),
            Some(_) => None,
        };
        self.load_diff_comments(body.get("diff_comments"));
        self.pending = body
            .get("pending_input")
            .and_then(Json::as_array)
            .unwrap_or(&[])
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        self.recover_steering();
        self.restore_model_history(&mut body)?;
        if self.deferred_wire().is_some() {
            self.estimate = self
                .messages
                .iter()
                .rev()
                .take(HISTORY_MESSAGES)
                .map(|m| estimate_tokens(&m.text))
                .sum();
        }
        self.sessions.id = id.into();
        self.sessions.revision = revision;
        Ok(())
    }

    pub(super) fn saved_sibling(&self, id: &str) -> io::Result<Self> {
        let mut next = self.sibling();
        next.load(id)?;
        Ok(next)
    }

    pub(crate) fn session_id(&self) -> &str {
        &self.sessions.id
    }

    pub(super) fn name_branch(&mut self, name: String) {
        self.sessions.name = Some(name);
    }

    pub(super) fn interrupt_on_exit(&mut self, deadline: std::time::Instant) {
        if self.running() {
            self.cancel();
            self.finish_file_events(deadline);
            if self.recovery.as_ref().is_none_or(|r| r.notice.is_none()) {
                self.record_failure(t!("agent-turn-interrupted").to_owned());
            }
        }
    }

    pub(super) fn replace_agent_wire(&mut self, wire: Vec<ChatMessage>) {
        debug_assert!(self.deferred_wire().is_none());
        self.sessions.wire_blocks = Blocks::default();
        self.wire = wire;
    }

    pub(super) fn invalidate_recovered_history(&mut self) {
        self.sessions.history_blocks = Blocks::default();
        self.sessions.wire_blocks = Blocks::default();
    }

    pub(super) fn invalidate_saved_changes(&mut self) {
        self.sessions.change_blocks = Blocks::default();
    }

    pub(super) fn stored(&self) -> bool {
        self.sessions.directory.is_some()
    }

    pub(super) fn has_content(&self) -> bool {
        self.running()
            || !self.messages.is_empty()
            || !self.input.text().is_empty()
            || !self.diff_comments.is_empty()
            || self.goal.is_some()
            || !self.changes.is_empty()
    }

    pub(super) fn save(&mut self, current: bool) -> io::Result<()> {
        if self.has_content() {
            self.write(current)?;
        }
        Ok(())
    }

    pub(super) fn sibling(&self) -> Self {
        Self {
            sessions: Sessions {
                project: self.sessions.project.clone(),
                root: self.sessions.root.clone(),
                directory: self.sessions.directory.clone(),
                id: new_id(),
                ..Sessions::default()
            },
            skills: self.skills.clone(),
            codex_models: self.codex_models.clone(),
            ..Self::default()
        }
    }

    pub(super) fn fork(&self) -> Self {
        let mut fork = self.sibling();
        fork.scratch_store = self.scratch_store.clone();
        fork.messages = self.messages.clone();
        fork.folded_code = self.folded_code.clone();
        fork.toggled_details = self.toggled_details.clone();
        fork.streaming = self.streaming;
        fork.wire = self.wire.clone();
        fork.branches = self.branches.clone();
        fork.sessions.history_blocks = self.sessions.history_blocks.clone();
        fork.sessions.wire_blocks = self.sessions.wire_blocks.clone();
        fork.sessions.archived_wire_blocks = self.sessions.archived_wire_blocks.clone();
        fork.sessions.deferred_wire = self.sessions.deferred_wire.clone();
        fork.sessions.change_blocks = self.sessions.change_blocks.clone();
        fork.changes = self.changes.clone();
        fork.patch = self.patch.clone();
        fork.sources = self.sources.clone();
        fork.usage = self.usage;
        fork.estimate = self.estimate;
        fork.input
            .set_text(self.reply_draft.as_ref().unwrap_or(&self.input).text());
        fork.codex = self.codex.clone();
        if let Some(codex) = &mut fork.codex {
            codex.fork = codex.thread.is_some();
        }
        // Only the source owns in-flight calls. Close their copies in the fork.
        fork.cancel();
        fork
    }
}

impl App {
    pub(crate) fn agent_title(&self) -> String {
        if self.agent.search.is_some() {
            return t!("agent-searching-history").to_owned();
        }
        let title = self.agent.chat.workspace_title();
        let (running, waiting) = self.other_agent_activity();
        if waiting > 0 {
            return t!("agent-background-waiting", count = waiting, title = title);
        }
        if running > 0 {
            return t!("agent-background-running", count = running, title = title);
        }
        title
    }

    pub(in crate::app) fn sync_agent_project(&mut self) {
        let project = self
            .session_key()
            .or_else(|| self.editor.root().map(Path::to_path_buf));
        let directory = project
            .as_ref()
            .and_then(|p| project_directory(self.store.state_path.as_deref()?, p));
        let book = &self.agent.chat.sessions;
        if !book.id.is_empty() && book.project == project && book.directory == directory {
            return;
        }
        self.detach_agent_chat();
        self.agent.menu = None;
        self.agent.chat = AgentChat {
            sessions: Sessions {
                project,
                root: self.editor.root().map(Path::to_owned),
                directory,
                id: new_id(),
                ..Sessions::default()
            },
            ..AgentChat::default()
        };
        let book = &mut self.agent.chat.sessions;
        book.scan();
        let current = book
            .directory
            .as_ref()
            .and_then(|d| fs::read_to_string(d.join("current")).ok());
        let id = book
            .entries
            .iter()
            .find(|(id, _)| Some(id) == current.as_ref())
            .or_else(|| book.entries.first())
            .map(|(id, _)| id.clone())
            .or_else(|| {
                self.link
                    .shared
                    .agent_chats
                    .borrow()
                    .iter()
                    .rev()
                    .find(|chat| book.project.is_some() && chat.sessions.same_project(book))
                    .map(|chat| chat.session_id().to_owned())
            });
        if let Some(id) = id
            && let Err(error) = self.open_agent_chat(&id)
        {
            self.agent_store_error(error);
        }
    }

    pub(in crate::app) fn detach_agent_chat(&mut self) {
        self.agent.search = None;
        self.agent.log_read = None;
        self.agent.model_loading = None;
        let previous = std::mem::take(&mut self.agent.chat);
        self.park_agent_chat(previous, true);
    }

    pub(super) fn end_agent_session(&mut self) {
        self.agent.chat.retry_reason = None;
        // Keep the worker routed to this chat until its filesystem observation
        // and Done arrive, even if the user switches windows in the meantime.
        if self.agent.chat.worktree_result.is_none()
            && let Some((_, cancel)) = &self.agent.chat.running
        {
            cancel.cancel();
            self.drop_approval();
        } else {
            self.agent.chat.cancel();
        }
        self.save_agent_chat();
    }

    pub(super) fn new_agent_chat(&mut self, fork: bool) {
        if fork
            && self.agent.chat.running()
            && self
                .agent
                .chat
                .codex
                .as_ref()
                .is_some_and(|s| s.thread.is_none())
        {
            self.notify(
                crate::app::NoticeKind::Info,
                t!("agent-wait-for-thread").to_owned(),
            );
            return;
        }
        let next = if fork {
            if self.agent.chat.active_worktree().is_some() {
                if let Err(e) = self.create_agent_worktree(None, true) {
                    self.notify(crate::app::NoticeKind::Warning, e);
                }
                return;
            }
            self.agent.chat.fork()
        } else {
            self.agent.chat.sibling()
        };
        self.switch_agent_chat(next);
        if let Err(error) = self.write_agent_chat() {
            self.agent_store_error(error);
        }
        self.request_redraw();
    }

    pub(super) fn take_parked_agent_chat(&self, id: &str) -> Option<(usize, AgentChat)> {
        let mut parked = self.link.shared.agent_chats.borrow_mut();
        let index = parked.iter().position(|chat| {
            chat.session_id() == id && chat.sessions.same_project(&self.agent.chat.sessions)
        })?;
        Some((index, parked.remove(index)))
    }

    pub(super) fn open_agent_chat(&mut self, id: &str) -> io::Result<()> {
        if self.agent.chat.session_id() != id {
            if let Some((_, next)) = self.take_parked_agent_chat(id) {
                self.switch_agent_chat(next);
            } else {
                let next = self.agent.chat.saved_sibling(id)?;
                self.switch_agent_chat(next);
                self.estimate_agent_history();
            }
        }
        self.agent.menu = None;
        if self.agent.chat.sessions.archived {
            self.agent.chat.sessions.archived = false;
            self.write_agent_chat()
        } else if let Some(dir) = &self.agent.chat.sessions.directory {
            atomic(dir, "current", id.as_bytes())
        } else {
            Ok(())
        }
    }

    pub(super) fn save_agent_chat(&mut self) {
        if let Err(error) = self.save_in_agent_tab(|chat| chat.save(true)) {
            self.agent_store_error(error);
        }
    }

    pub(super) fn agent_store_error(&mut self, error: io::Error) {
        self.notify(
            crate::app::NoticeKind::Error,
            t!("agent-history-error", error = error.to_string()),
        );
    }

    pub(super) fn write_agent_chat(&mut self) -> io::Result<()> {
        self.save_in_agent_tab(|chat| chat.write(true))
    }

    pub(super) fn refresh_agent_chats(&mut self) {
        self.agent.search = None;
        self.list_agent_chats("", false, None);
    }

    fn list_agent_chats(
        &mut self,
        query: &str,
        archived: bool,
        disk: Option<Vec<(String, String)>>,
    ) {
        let query = query.trim().to_lowercase();
        let disk_matches: BTreeSet<_> = disk.iter().flatten().map(|(id, _)| id.as_str()).collect();
        let parked = self.link.shared.agent_chats.borrow();
        let mut live = parked
            .iter()
            .chain(std::iter::once(&self.agent.chat))
            .filter(|chat| {
                !archived
                    && chat.has_content()
                    && chat.sessions.same_project(&self.agent.chat.sessions)
            })
            .map(|chat| {
                (
                    chat.approval.is_none(),
                    !chat.running(),
                    chat.session_id().to_owned(),
                    chat.title(),
                    query.is_empty()
                        || disk_matches.contains(chat.session_id())
                        || chat.title().to_lowercase().contains(&query)
                        || chat.messages.iter().any(|m| matches_message(m, &query)),
                )
            })
            .collect::<Vec<_>>();
        live.sort_by_key(|(no_approval, idle, ..)| (*no_approval, *idle));
        let book = &mut self.agent.chat.sessions;
        book.show_archived = archived;
        if let Some(entries) = disk {
            book.entries = entries;
            book.page = 0;
        } else {
            book.scan();
        }
        book.entries
            .retain(|(id, _)| !live.iter().any(|(_, _, live_id, _, _)| live_id == id));
        book.entries.splice(
            0..0,
            live.into_iter()
                .filter(|v| v.4)
                .map(|(_, _, id, title, _)| (id, title)),
        );
        book.query = query;
    }

    pub(super) fn find_agent_chats(&mut self, query: &str, archived: bool) {
        self.agent.search = None;
        if !query.is_empty()
            && let Some(dir) = self.agent.chat.sessions.directory.clone()
        {
            let query = query.trim().to_lowercase();
            let id = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
            let cancel = Cancel::default();
            let (sender, matches) = std::sync::mpsc::channel();
            self.agent.menu = None;
            self.agent.search = Some(Search {
                id,
                cancel: cancel.clone(),
                query: query.clone(),
                archived,
                matches,
            });
            self.spawn_then(UserEvent::AgentSearchReady(id), move || {
                let _ = sender.send(Sessions::scan_files(&dir, archived, &query, &cancel));
            });
            return;
        }
        self.list_agent_chats(query, archived, None);
        self.show_agent_matches();
    }

    pub(in crate::app) fn agent_search_ready(&mut self, id: u64) {
        if self.agent.search.as_ref().is_none_or(|s| s.id != id) {
            return;
        }
        let Some(search) = self.agent.search.take() else {
            return;
        };
        let matches = search.matches.try_recv().unwrap_or_default();
        self.list_agent_chats(&search.query, search.archived, Some(matches));
        self.show_agent_matches();
        self.request_redraw();
    }

    fn show_agent_matches(&mut self) {
        if self.agent.chat.sessions.entries.is_empty() {
            self.agent.menu = None;
            self.notify(
                crate::app::NoticeKind::Info,
                t!("agent-no-saved-matches").to_owned(),
            );
        } else {
            self.agent.menu = Some(AgentMenu {
                kind: AgentMenuKind::Sessions,
            });
        }
    }

    pub(super) fn rename_agent_chat(&mut self, name: &str) -> Result<(), String> {
        self.agent.chat.sessions.name = Some(name.chars().take(100).collect());
        self.write_agent_chat().map_err(|e| e.to_string())
    }

    pub(super) fn archive_agent_chat(&mut self) -> Result<(), String> {
        if self.agent.chat.sessions.directory.is_none() {
            return Err(t!("agent-workspace-needed").to_owned());
        }
        self.end_agent_session();
        self.agent.chat.sessions.archived = true;
        if let Err(error) = self.write_agent_chat() {
            self.agent.chat.sessions.archived = false;
            return Err(error.to_string());
        }
        self.new_agent_chat(false);
        Ok(())
    }

    pub(crate) fn selected_chat_row(&self) -> Option<usize> {
        let book = &self.agent.chat.sessions;
        book.entries
            .iter()
            .skip(book.page * PAGE)
            .take(PAGE)
            .position(|(id, _)| id == &book.id)
            .map(|row| row + 3)
    }

    pub(crate) fn agent_chat_choices(&self) -> Vec<String> {
        let book = &self.agent.chat.sessions;
        let mut rows = vec![
            t!("agent-new-chat").to_owned(),
            t!("agent-fork-chat").to_owned(),
            t!("agent-codex-chat").to_owned(),
        ];
        rows.extend(
            book.entries
                .iter()
                .skip(book.page * PAGE)
                .take(PAGE)
                .map(|(id, title)| {
                    let parked = self.link.shared.agent_chats.borrow();
                    let live = parked
                        .iter()
                        .chain(std::iter::once(&self.agent.chat))
                        .find(|chat| chat.session_id() == id && chat.running());
                    match live {
                        Some(chat) if chat.approval.is_some() => {
                            format!("{} · {title}", t!("agent-tool-waiting"))
                        }
                        Some(_) => format!("{} · {title}", t!("agent-tool-running")),
                        None => title.clone(),
                    }
                }),
        );
        if book.entries.len() > PAGE {
            rows.push(t!("agent-more-chats").to_owned());
        }
        rows
    }

    pub(in crate::app) fn choose_agent_chat(&mut self, row: usize) {
        match row {
            0 | 1 => self.new_agent_chat(row == 1),
            2 => self.new_codex_chat(),
            _ => {
                let book = &self.agent.chat.sessions;
                if let Some((id, _)) = book
                    .entries
                    .iter()
                    .skip(book.page * PAGE)
                    .take(PAGE)
                    .nth(row - 3)
                {
                    let id = id.clone();
                    let query = book.query.clone();
                    if let Err(error) = self.open_agent_chat(&id) {
                        self.agent_store_error(error);
                    } else if !query.is_empty() {
                        self.find_agent_message(&query);
                    }
                } else if !book.entries.is_empty() {
                    self.agent.chat.sessions.page =
                        (book.page + 1) % book.entries.len().div_ceil(PAGE);
                }
            }
        }
        self.request_redraw();
    }
}
