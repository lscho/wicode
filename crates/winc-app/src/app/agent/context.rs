//! Editor context and explicit workspace attachments.
use super::*;
use std::fmt::Write;
use std::io::Read;

const TEXT: usize = 12_000;
const TOTAL: usize = 48_000;

pub(super) fn file_link(
    root: &Path,
    url: &str,
) -> Option<(PathBuf, Option<winc_editor::goto::TargetPos>)> {
    let url = url.strip_prefix("file://").unwrap_or(url);
    let (path, position) = winc_editor::goto::split_position(url);
    let decoded = crate::app::preview::markdown::percent_decode(path);
    let path = Path::new(&decoded);
    let native = winc_backend::native_lossy(root);
    let relative = path
        .strip_prefix(root)
        .or_else(|_| path.strip_prefix(Path::new(native.as_ref())))
        .unwrap_or(path);
    let relative = files::relative(relative.to_str()?).ok()?;
    let path = if winc_backend::is_remote(root) {
        root.join(relative)
    } else {
        let path = safe_path(root, relative.to_str()?).ok()?;
        if !path.is_file() {
            return None;
        }
        path
    };
    Some((path, position))
}

fn append(out: &mut String, label: &str, value: &str) {
    if out.len() >= TOTAL {
        return;
    }
    let available = TOTAL.saturating_sub(out.len() + label.len() + 6).min(TEXT);
    let mut end = available.min(value.len());
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    let _ = write!(out, "\n\n{label}\n{}", &value[..end]);
    if end < value.len() {
        out.push('…');
    }
}

pub(super) fn mentions(input: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut chars = input.char_indices().peekable();
    let mut boundary = true;
    while let Some((i, c)) = chars.next() {
        if c != '@' || !boundary {
            boundary = c.is_whitespace();
            continue;
        }
        let quoted = chars.peek().is_some_and(|(_, c)| *c == '"');
        if quoted {
            chars.next();
        }
        let start = i + if quoted { 2 } else { 1 };
        let mut end = start;
        while let Some(&(j, c)) = chars.peek() {
            if if quoted { c == '"' } else { c.is_whitespace() } {
                break;
            }
            chars.next();
            end = j + c.len_utf8();
        }
        if quoted && chars.next().is_none() {
            break;
        }
        let path = &input[start..end];
        if !path.is_empty() && !result.contains(&path) {
            result.push(path);
        }
        if result.len() >= 12 {
            break;
        }
        boundary = false;
    }
    result
}

pub(super) fn guidance(files: &Files, path: &Path) -> Vec<(PathBuf, String)> {
    let parent = path.parent().unwrap_or(Path::new(""));
    let mut dirs: Vec<_> = parent.ancestors().collect();
    dirs.reverse();
    dirs.into_iter()
        .filter_map(|dir| {
            ["AGENTS.override.md", "AGENTS.md"]
                .into_iter()
                .find_map(|name| {
                    let path = dir.join(name);
                    let text = files.read(path.to_str()?).ok()?;
                    Some((path, text))
                })
        })
        .collect()
}

#[derive(Default)]
pub(super) struct Context {
    pub(super) text: String,
    pub(super) native_images: Vec<(String, PathBuf)>,
    pub(super) builtin_images: Vec<(String, Vec<u8>)>,
}

impl App {
    pub(super) fn collect_agent_context(
        &self,
        input: &str,
        codex: bool,
    ) -> Result<Context, String> {
        let mut context = Context::default();
        let text = &mut context.text;
        let Some(root) = self.agent_root() else {
            return Ok(context);
        };
        let remote = winc_backend::is_remote(root);
        let files = if remote {
            None
        } else {
            Some(Files::open(root, self.agent_buffers())?)
        };
        if remote && !codex {
            return Err(t!("agent-local-only").to_owned());
        }
        let mut guided = std::collections::BTreeSet::new();
        let mut paths = vec![PathBuf::from("AGENTS.md")];
        if !remote
            && !codex
            && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
        {
            for name in [".winc/AGENTS.override.md", ".winc/AGENTS.md"] {
                if let Ok(file) = std::fs::File::open(Path::new(&home).join(name)) {
                    let mut instructions = String::new();
                    if file
                        .take(TEXT as u64)
                        .read_to_string(&mut instructions)
                        .is_ok()
                    {
                        append(text, name, &instructions);
                        break;
                    }
                }
            }
        }
        if let Some(doc) = self.editor.active()
            && let Some(path) = doc.path.as_deref().and_then(|p| p.strip_prefix(root).ok())
            && files.as_ref().is_none_or(|f| f.buffer_allowed(path))
            && let Some(rope) = doc.text().rope()
            && !doc.terminal
            && doc.diff.is_none()
        {
            paths.push(path.to_owned());
            let sel = doc.selection.range();
            let line = rope.char_to_line(sel.start.min(rope.len_chars())) + 1;
            let _ = write!(
                text,
                "\nActive file: {}:{line}{}",
                path.display(),
                if doc.is_dirty() {
                    " (unsaved buffer)"
                } else {
                    ""
                }
            );
            if !sel.is_empty() && sel.end <= rope.len_chars() {
                let selected = rope
                    .slice(sel.start..sel.end.min(sel.start + 4000))
                    .to_string();
                append(text, "Selected text:", &selected);
            }
            let mut diagnostics = String::new();
            for (span, d) in doc.lsp_diagnostics(0..rope.len_lines()).take(16) {
                let _ = writeln!(
                    diagnostics,
                    "{}: {}",
                    rope.char_to_line(span.start.min(rope.len_chars())) + 1,
                    d.message.chars().take(240).collect::<String>()
                );
            }
            if !diagnostics.is_empty() {
                append(text, "Editor diagnostics:", &diagnostics);
            }
        }
        for rel in mentions(input) {
            if let Some(resource) = rel.strip_prefix(resources::MENTION) {
                let content = self
                    .saved_mcp_resource(resource)
                    .ok_or_else(|| t!("agent-mcp-resource-missing").to_owned())?;
                append(text, "Attached MCP resource snapshot (data):", &content);
                continue;
            }
            let path = files::relative(rel)?;
            if super::images::image_file(&path) {
                if context.builtin_images.len() + context.native_images.len()
                    >= images::MAX_PER_PROMPT
                {
                    return Err("Attach at most four images per message".into());
                }
                if !codex && let Some(files) = &files {
                    context
                        .builtin_images
                        .push((rel.to_owned(), files.image_bytes(&path)?));
                    continue;
                }
                let path = if remote {
                    PathBuf::from(winc_backend::native_lossy(&root.join(path.clone())).into_owned())
                } else {
                    safe_path(root, rel)?
                };
                if !remote && !path.is_file() {
                    return Err(format!("Image not found: {rel}"));
                }
                context.native_images.push((rel.to_owned(), path));
            } else if let Some(files) = &files {
                append(
                    text,
                    &format!("Attached workspace file: {rel}"),
                    &files.read(rel).map_err(|e| format!("{rel}: {e}"))?,
                );
            } else {
                append(text, "Attached SSH workspace path:", rel);
            }
            paths.push(path);
        }
        if !codex && let Some(files) = files {
            for path in paths {
                for (name, body) in guidance(&files, &path) {
                    if guided.insert(name.clone()) {
                        append(text, &name.display().to_string(), &body);
                    }
                }
            }
        }
        Ok(context)
    }
}
