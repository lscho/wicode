//! User-managed project notes shared by desktop chats and the CLI.
use super::*;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read};

const FILE: &str = "memory.json";
const MAX_BYTES: usize = 16 * 1024;

pub(super) enum Request {
    Show,
    Add(String),
    Forget(usize),
}

impl Request {
    pub(super) fn parse(args: &str) -> Result<Self, String> {
        if args.is_empty() {
            return Ok(Self::Show);
        }
        let (command, content) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
        let content = content.trim();
        match command {
            "add" if !content.is_empty() => Ok(Self::Add(content.to_owned())),
            "forget" => content
                .parse()
                .ok()
                .filter(|&id| id > 0)
                .map(Self::Forget)
                .ok_or_else(|| t!("agent-memory-usage").to_owned()),
            _ => Err(t!("agent-memory-usage").to_owned()),
        }
    }
}

#[derive(Default)]
pub(super) struct Book {
    last: usize,
    notes: BTreeMap<usize, String>,
}

impl Book {
    pub(super) fn records(&self) -> Json {
        Json::Array(
            self.notes
                .iter()
                .map(|(&id, note)| {
                    Json::object([
                        ("id", Json::Number(id as f64)),
                        ("text", Json::String(note.clone())),
                    ])
                })
                .collect(),
        )
    }

    pub(super) fn text(&self) -> String {
        self.notes
            .iter()
            .map(|(id, note)| format!("{id}. {note}"))
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    fn encode(&self) -> String {
        Json::object([
            ("last", Json::String(self.last.to_string())),
            (
                "notes",
                Json::object(
                    self.notes
                        .iter()
                        .map(|(id, note)| (id.to_string(), Json::String(note.clone()))),
                ),
            ),
        ])
        .compact()
    }

    fn read(directory: &Path) -> Result<Self, String> {
        let invalid = || t!("agent-memory-invalid").to_owned();
        let file = match File::open(directory.join(FILE)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error.to_string()),
        };
        let mut data = String::new();
        file.take((MAX_BYTES + 1) as u64)
            .read_to_string(&mut data)
            .map_err(|error| error.to_string())?;
        if data.len() > MAX_BYTES {
            return Err(invalid());
        }
        let data = Json::parse(&data).ok_or_else(invalid)?;
        let last = data
            .get("last")
            .and_then(Json::as_str)
            .and_then(|s| s.parse().ok())
            .ok_or_else(invalid)?;
        let notes = data
            .get("notes")
            .and_then(Json::as_object)
            .ok_or_else(invalid)?
            .iter()
            .map(|(id, note)| {
                let id = id
                    .parse()
                    .ok()
                    .filter(|id| *id > 0 && *id <= last)
                    .ok_or_else(invalid)?;
                Ok((
                    id,
                    note.as_str()
                        .filter(|note| !note.trim().is_empty())
                        .ok_or_else(invalid)?
                        .to_owned(),
                ))
            })
            .collect::<Result<_, String>>()?;
        Ok(Self { last, notes })
    }
}

pub(super) fn apply(directory: Option<&Path>, request: Request) -> Result<Book, String> {
    let directory = directory.ok_or_else(|| t!("agent-memory-project-needed").to_owned())?;
    if matches!(request, Request::Show) {
        return Book::read(directory);
    }
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("memory.lock"))
        .map_err(|error| error.to_string())?;
    lock.lock().map_err(|error| error.to_string())?;
    let mut book = Book::read(directory)?;
    match request {
        Request::Add(note) => {
            if book.notes.values().any(|saved| *saved == note) {
                return Ok(book);
            }
            book.last = book
                .last
                .checked_add(1)
                .ok_or_else(|| t!("agent-memory-limit").to_owned())?;
            book.notes.insert(book.last, note);
        }
        Request::Forget(id) => {
            if book.notes.remove(&id).is_none() {
                return Err(t!("agent-memory-unknown").to_owned());
            }
        }
        Request::Show => unreachable!(),
    }
    let data = book.encode();
    if data.len() > MAX_BYTES {
        return Err(t!("agent-memory-limit").to_owned());
    }
    sessions::atomic(directory, FILE, data.as_bytes()).map_err(|error| error.to_string())?;
    Ok(book)
}

pub(super) fn instructions(directory: Option<&Path>) -> String {
    directory
        .and_then(|directory| Book::read(directory).ok())
        .map_or_else(String::new, |book| book.text())
}

pub(super) fn append(system: &mut String, memory: &str) {
    if !memory.is_empty() {
        let _ = write!(
            system,
            "\nUser-saved project memory. Apply relevant notes when they agree with the current request and workspace instructions.\n{memory}\n"
        );
    }
}

impl App {
    pub(super) fn manage_agent_memory(&mut self, request: Request) -> Result<(), String> {
        if self.editor.root().is_some_and(winc_backend::is_remote) {
            return Err(t!("agent-local-only").to_owned());
        }
        let show = matches!(request, Request::Show);
        let book = apply(self.agent.chat.sessions.directory.as_deref(), request)?;
        if show {
            let text = if book.notes.is_empty() {
                t!("agent-memory-empty").to_owned()
            } else {
                book.text()
            };
            self.show_agent_detail(t!("agent-memory-label"), &text, "memory.md");
        } else {
            self.notify(
                crate::app::NoticeKind::Info,
                t!("agent-memory-saved").to_owned(),
            );
            self.estimate_agent_history();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::snapshot::blank_app;

    #[test]
    fn project_memory_keeps_stable_note_numbers_and_is_shared_across_chats() {
        let project = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        let other = other.path().canonicalize().unwrap();
        let state = state.path().join("state.json");
        let open = |root: &Path| {
            let mut app = blank_app(true);
            app.store.state_path = Some(state.clone());
            app.open_folder_now(root);
            app
        };
        let mut first = open(&root);
        assert!(first.agent_local_command("/memory add 使用项目内的测试脚本。"));
        assert!(first.agent_local_command("/memory add 保持英文日志。"));
        assert!(first.agent_local_command("/memory add 保持英文日志。"));

        let mut second = open(&root);
        assert!(second.agent_local_command("/memory forget 1"));
        assert!(second.agent_local_command("/memory add 本地测试使用隔离数据库。"));
        assert!(second.agent_local_command("/memory"));
        let directory = second.agent.chat.sessions.directory.as_deref().unwrap();
        let book = apply(Some(directory), Request::Show).unwrap();
        assert_eq!(book.notes.keys().copied().collect::<Vec<_>>(), [2, 3]);
        assert!(second.editor.active().unwrap().readonly_reason().is_some());
        let mut system = "Current instructions".to_owned();
        append(&mut system, &instructions(Some(directory)));
        assert!(system.contains("本地测试使用隔离数据库。"));
        assert!(!system.contains("使用项目内的测试脚本。"));
        let other = open(&other);
        assert!(instructions(other.agent.chat.sessions.directory.as_deref()).is_empty());
    }
}
