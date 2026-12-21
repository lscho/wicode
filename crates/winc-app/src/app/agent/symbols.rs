//! Read-only navigation for the model. The worker formats and bounds results,
//! while the window owns the language server and its document revisions.
use super::*;
use ropey::Rope;
use std::sync::mpsc;
use winc_editor::{DocumentId, definition::Finder, symbols, usages};
use winc_lsp::{
    HierarchyDirection, HierarchyResult, InteractiveResponse, PositionEncoding, Response,
};
#[cfg(test)]
mod tests;

fn language_of(path: &Path, text: &Rope) -> &'static winc_syntax::Language {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let first: String = text
        .lines()
        .next()
        .map(|l| l.chars().take(256).collect())
        .unwrap_or_default();
    winc_syntax::detect_with_first_line(&name, &first)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum Operation {
    Outline,
    Definition,
    References,
    Hierarchy(HierarchyDirection),
}

#[derive(Clone, Debug)]
pub(crate) struct Query {
    pub(in crate::app) doc: DocumentId,
    pub(in crate::app) path: PathBuf,
    pub(in crate::app) revision: u64,
    pub(in crate::app) operation: Operation,
    pub(in crate::app) offset: usize,
    pub(in crate::app) reply: mpsc::Sender<(PositionEncoding, Response)>,
}

struct Locations {
    entries: Vec<Json>,
    limit: usize,
    bytes: usize,
    more: bool,
}

impl Locations {
    fn add(&mut self, path: &Path, line: usize, column: usize, detail: &str) -> bool {
        let entry = Json::object([
            ("path", Json::String(path.to_string_lossy().into_owned())),
            ("line", Json::Number((line + 1) as f64)),
            ("column", Json::Number((column + 1) as f64)),
            (
                "detail",
                Json::String(detail.trim().chars().take(180).collect()),
            ),
        ]);
        self.bytes += entry.compact().len() + 1;
        if self.entries.len() == self.limit || self.bytes + 128 > FILE_LIMIT {
            self.more = true;
            return false;
        }
        self.entries.push(entry);
        true
    }

    fn finish(self, source: &str) -> String {
        Json::object([
            ("source", Json::String(source.into())),
            ("locations", Json::Array(self.entries)),
            ("truncated", Json::Bool(self.more)),
        ])
        .compact()
    }
}

pub(super) fn inspect(
    files: &Files,
    args: &ToolArgs,
    cancel: &Cancel,
    emit: &impl Fn(AgentEvent),
) -> Result<String, String> {
    if args.string("operation").as_deref() == Some("diagnostics") {
        return diagnostics(files, args, cancel, emit);
    }
    let operation = match args.string("operation").as_deref() {
        Some("outline") => Operation::Outline,
        Some("definition") => Operation::Definition,
        Some("references") => Operation::References,
        Some("incoming_calls") => Operation::Hierarchy(HierarchyDirection::IncomingCalls),
        Some("outgoing_calls") => Operation::Hierarchy(HierarchyDirection::OutgoingCalls),
        Some("supertypes") => Operation::Hierarchy(HierarchyDirection::Supertypes),
        Some("subtypes") => Operation::Hierarchy(HierarchyDirection::Subtypes),
        _ => return Err("Expected outline, definition, references, diagnostics, incoming_calls, outgoing_calls, supertypes or subtypes".into()),
    };
    let path = files::relative(&args.string("path").ok_or("Missing path")?)?;
    let text = Rope::from_str(&files.read(path.to_str().ok_or("Invalid path")?)?);
    let language = language_of(&path, &text);
    let mut found = Locations {
        entries: Vec::new(),
        limit: args.number("limit", 40, 100).max(1),
        bytes: 0,
        more: false,
    };
    let (name, offset) = if operation == Operation::Outline {
        (None, 0)
    } else {
        source_position(args, &text, language)?
    };
    let absolute = files.root.join(&path);
    if let Some(&(doc, revision, _)) = files.buffers.get(&absolute) {
        let (reply, received) = mpsc::channel();
        emit(AgentEvent::SymbolQuery(Query {
            doc,
            revision,
            path: absolute,
            offset,
            operation,
            reply,
        }));
        // A detached view or unavailable server drops the sender. Cancellation
        // stays responsive even when a server is still indexing.
        let wait_seconds = if matches!(operation, Operation::Hierarchy(_)) {
            5
        } else {
            3
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(wait_seconds);
        while std::time::Instant::now() < deadline {
            if cancel.is_cancelled() {
                return Err("Cancelled".into());
            }
            match received.recv_timeout(Duration::from_millis(50)) {
                Ok((encoding, result)) => {
                    semantic(files, &path, &text, encoding, result, &mut found, cancel)?;
                    return Ok(found.finish("language_server"));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
    if matches!(operation, Operation::Hierarchy(_)) {
        return Err(t!("agent-symbols-hierarchy-unavailable").to_owned());
    }
    if operation == Operation::Outline {
        for s in symbols::symbols(&text, language) {
            let detail = match s.container {
                Some(container) => format!("{} · {container} · {}", s.kind.label(), s.name),
                None => format!("{} · {}", s.kind.label(), s.name),
            };
            if !found.add(&path, s.line, s.col, &detail) {
                break;
            }
        }
    } else {
        syntax_locations(
            files,
            &path,
            &text,
            operation,
            name.as_deref().ok_or("No identifier at this position")?,
            &mut found,
            cancel,
        )?;
    }
    Ok(found.finish("syntax"))
}

type DiagnosticReport = Result<Option<Vec<(usize, String)>>, String>;

/// Only the editor thread can read the live diagnostics index.
#[derive(Clone, Debug)]
pub(crate) struct DiagnosticsQuery {
    doc: DocumentId,
    path: PathBuf,
    revision: u64,
    limit: usize,
    reply: mpsc::Sender<DiagnosticReport>,
}

impl DiagnosticsQuery {
    pub(super) fn answer(self, app: &App) {
        let out = (|| {
            let doc = app
                .editor
                .document(self.doc)
                .filter(|d| d.path.as_ref() == Some(&self.path) && d.revision == self.revision)
                .ok_or("Document changed or closed. Inspect the new revision first.")?;
            if !doc.lsp_attached() {
                return Err("No language server attached to this document.".to_owned());
            }
            Ok(doc.current_lsp_diagnostics().map(|items| {
                items
                    .take(self.limit + 1)
                    .map(|(range, item)| {
                        let msg = item.message.chars().take(180).collect::<String>();
                        let detail = item
                            .severity
                            .map_or_else(|| msg.clone(), |s| format!("{s:?}: {msg}"));
                        (range.start, detail)
                    })
                    .collect()
            }))
        })();
        let _ = self.reply.send(out);
    }
}

fn diagnostics(
    files: &Files,
    args: &ToolArgs,
    cancel: &Cancel,
    emit: &impl Fn(AgentEvent),
) -> Result<String, String> {
    let path = files::relative(&args.string("path").ok_or("Missing path")?)?;
    let abs = files.root.join(&path);
    let (doc, revision, text) = files
        .buffers
        .get(&abs)
        .filter(|_| files.buffer_allowed(&path))
        .ok_or("Diagnostics require an open workspace file in the editor.")?;
    let limit = args.number("limit", 40, 100).max(1);
    let mut found = Locations {
        entries: vec![],
        limit,
        bytes: 0,
        more: false,
    };
    let deadline = std::time::Instant::now() + Duration::from_millis(850);
    while std::time::Instant::now() < deadline && !cancel.is_cancelled() {
        let (reply, rx) = mpsc::channel();
        emit(AgentEvent::DiagnosticsQuery(DiagnosticsQuery {
            doc: *doc,
            path: abs.clone(),
            revision: *revision,
            limit,
            reply,
        }));
        match rx.recv_timeout(Duration::from_millis(120)) {
            Ok(Ok(Some(items))) => {
                for (offset, detail) in items {
                    let offset = offset.min(text.len_chars());
                    let line = text.char_to_line(offset);
                    if !found.add(&path, line, offset - text.line_to_char(line), &detail) {
                        break;
                    }
                }
                return Ok(found.finish("current_editor_diagnostics"));
            }
            Ok(Ok(None)) => std::thread::sleep(Duration::from_millis(80)),
            Ok(Err(error)) => return Err(error),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("Editor unavailable.".into()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    Err("No diagnostic report for this revision yet. Do not assume a successful check.".into())
}

fn source_position(
    args: &ToolArgs,
    text: &Rope,
    language: &winc_syntax::Language,
) -> Result<(Option<String>, usize), String> {
    let coordinate = |key| {
        args.0
            .get(key)
            .and_then(Json::as_number)
            .filter(|n| n.is_finite() && n.fract() == 0.0 && *n >= 1.0 && *n < usize::MAX as f64)
            .map(|n| n as usize - 1)
            .ok_or("Expected a positive line and column")
    };
    let line = coordinate("line")?;
    let column = coordinate("column")?;
    let content = text
        .get_line(line)
        .ok_or("Line outside the file")?
        .to_string();
    let chars: Vec<_> = content.trim_end_matches(['\n', '\r']).chars().collect();
    if column > chars.len() {
        return Err("Column outside the line".into());
    }
    let name = language
        .name_range(&chars, column)
        .map(|range| chars[range].iter().collect());
    Ok((name, text.line_to_char(line) + column))
}

fn syntax_locations(
    files: &Files,
    path: &Path,
    origin: &Rope,
    operation: Operation,
    name: &str,
    found: &mut Locations,
    cancel: &Cancel,
) -> Result<(), String> {
    let language = language_of(path, origin);
    let filter = usages::Filter::new(name, language).ok_or("Invalid symbol name")?;
    let finder = Finder::new(name, true, filter.ignore_case()).ok_or("Invalid symbol name")?;
    let mut visit = |rel: &Path, text: &Rope, lang| {
        let positions = if operation == Operation::Definition {
            finder
                .in_text(text, lang)
                .into_iter()
                .filter(|(_, d)| rel == path || !d.is_local())
                .map(|(line, d)| (line, d.col))
                .collect()
        } else {
            let occurrences = filter.occurrences(text);
            let keep = filter.usages(lang, text, &occurrences);
            occurrences
                .into_iter()
                .zip(keep)
                .filter_map(|(p, keep)| keep.then_some(p))
                .collect::<Vec<_>>()
        };
        positions
            .into_iter()
            .all(|(line, col)| found.add(rel, line, col, &text.line(line).to_string()))
    };
    if visit(path, origin, language) {
        let mut walker = winc_search::walker(&files.root);
        walker.follow_links(false);
        walker.sort_by_file_name(|a, b| a.cmp(b));
        let needle = if filter.ignore_case() {
            name.to_lowercase()
        } else {
            name.to_owned()
        };
        for entry in walker.build().filter_map(Result::ok) {
            if cancel.is_cancelled() {
                return Err("Cancelled".into());
            }
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                continue;
            }
            let Ok(rel) = entry.path().strip_prefix(&files.root) else {
                continue;
            };
            if rel == path {
                continue;
            }
            let by_name = winc_syntax::detect(&entry.file_name().to_string_lossy());
            if by_name.id != "text" && !language.is_related(by_name) {
                continue;
            }
            let Some(rel_str) = rel.to_str() else {
                continue;
            };
            let Ok(body) = files.read(rel_str) else {
                continue;
            };
            let contains = if filter.ignore_case() {
                body.to_lowercase().contains(&needle)
            } else {
                body.contains(&needle)
            };
            if !contains {
                continue;
            }
            let text = Rope::from_str(&body);
            let lang = filter.language_of(rel, &text);
            if language.is_related(lang) && !visit(rel, &text, lang) {
                break;
            }
        }
    }
    Ok(())
}

fn semantic(
    files: &Files,
    path: &Path,
    text: &Rope,
    encoding: PositionEncoding,
    response: Response,
    found: &mut Locations,
    cancel: &Cancel,
) -> Result<(), String> {
    let position = |text: &Rope, at: winc_lsp::Position| {
        let offset = encoding.offset(text, at)?;
        Some((
            at.line,
            offset.checked_sub(text.try_line_to_char(at.line).ok()?)?,
        ))
    };
    match response {
        Response::Interactive(InteractiveResponse::Symbols(items)) => {
            let mut stack: Vec<_> = items.into_iter().rev().collect();
            while let Some(item) = stack.pop() {
                if cancel.is_cancelled() {
                    return Err("Cancelled".into());
                }
                if let Some((line, col)) = position(text, item.selection.start)
                    && !found.add(path, line, col, &item.name)
                {
                    break;
                }
                stack.extend(item.children.into_iter().rev());
            }
        }
        Response::Definition(items) | Response::References(items) => {
            let mut previous = None;
            let mut seen = BTreeSet::new();
            for item in items {
                if cancel.is_cancelled() {
                    return Err("Cancelled".into());
                }
                let Some(absolute) = winc_lsp::file_path(&item.uri) else {
                    continue;
                };
                let Ok(rel) = absolute.strip_prefix(&files.root) else {
                    continue;
                };
                let at = item.selection.start;
                if !seen.insert((rel.to_owned(), at.line, at.character)) {
                    continue;
                }
                let target = if rel == path {
                    text
                } else {
                    if previous.as_ref().is_none_or(|(p, _)| p != rel) {
                        let Some(body) = rel.to_str().and_then(|p| files.read(p).ok()) else {
                            continue;
                        };
                        previous = Some((rel.to_owned(), Rope::from_str(&body)));
                    }
                    &previous.as_ref().unwrap().1
                };
                if let Some((line, col)) = position(target, at)
                    && !found.add(rel, line, col, &target.line(line).to_string())
                {
                    break;
                }
            }
        }
        Response::Interactive(InteractiveResponse::Hierarchy(result)) => {
            hierarchy_locations(files, (path, text), encoding, result, found, cancel)?;
        }
        _ => return Err("Unexpected language server response".into()),
    }
    Ok(())
}

fn hierarchy_locations(
    files: &Files,
    (path, text): (&Path, &Rope),
    encoding: PositionEncoding,
    result: HierarchyResult,
    found: &mut Locations,
    cancel: &Cancel,
) -> Result<(), String> {
    found.more |= result.truncated;
    let mut documents = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut add = |uri: &str, at: winc_lsp::Position, detail: &str| {
        let Some(absolute) = winc_lsp::file_path(uri) else {
            return true;
        };
        let Ok(rel) = absolute.strip_prefix(&files.root) else {
            return true;
        };
        let target = if rel == path {
            text
        } else {
            let target = documents.entry(rel.to_owned()).or_insert_with(|| {
                let body = files.read(rel.to_str()?).ok()?;
                Some(Rope::from_str(&body))
            });
            let Some(target) = target else { return true };
            target
        };
        let Some(offset) = encoding.offset(target, at) else {
            return true;
        };
        let Ok(start) = target.try_line_to_char(at.line) else {
            return true;
        };
        let Some(column) = offset.checked_sub(start) else {
            return true;
        };
        let detail: String = detail.chars().take(180).collect();
        !seen.insert((rel.to_owned(), at.line, column, detail.clone()))
            || found.add(rel, at.line, column, &detail)
    };
    for entry in result.entries {
        if cancel.is_cancelled() {
            return Err(t!("agent-turn-interrupted").to_owned());
        }
        if !add(
            &entry.location.uri,
            entry.location.selection.start,
            &entry.name,
        ) {
            break;
        }
        if let Some(uri) = &entry.caller_uri {
            let label = t!("agent-symbols-call-site", symbol = entry.name);
            if !entry
                .call_sites
                .into_iter()
                .all(|site| add(uri, site.start, &label))
            {
                break;
            }
        }
    }
    Ok(())
}
