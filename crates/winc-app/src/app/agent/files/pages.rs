//! Deterministic, bounded pages. Look ahead one item to distinguish a full last
//! page from a page with more results. Keep the continuation inside the wire cap.
use super::*;
use std::fmt::Write as _;

const PAGE: usize = FILE_LIMIT - 384;

pub(in crate::app::agent) fn is_read(name: &str) -> bool {
    matches!(name, "read_file" | "list_files" | "search_files")
}

pub(in crate::app::agent) fn page(
    files: &Files,
    call: &ai::ToolCall,
    cancel: &Cancel,
) -> Result<String, String> {
    if cancel.is_cancelled() {
        return Err("Cancelled".into());
    }
    let args = ToolArgs::parse(call);
    let offset = args.number("offset", 0, usize::MAX);
    match call.name.as_str() {
        "read_file" => {
            let rel = args.string("path").ok_or("Missing path")?;
            let text = files.read(&rel)?;
            let column = args.number("byte_offset", 0, MAX_TEXT);
            let page = read(
                &text,
                offset,
                column,
                args.number("limit", 400, 4000).max(1),
            )?;
            files.observe(&relative(&rel)?, &text);
            Ok(page)
        }
        "list_files" | "search_files" => {
            walk(files, &args, call.name == "search_files", offset, cancel)
        }
        _ => Err("Unknown read tool".to_owned()),
    }
}

fn boundary(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn read(text: &str, offset: usize, column: usize, limit: usize) -> Result<String, String> {
    let mut out = String::new();
    let mut next = offset;
    for (index, line) in text.lines().enumerate().skip(offset) {
        let start = if index == offset { column } else { 0 };
        let line = line
            .get(start..)
            .ok_or("Use a valid UTF-8 byte_offset from the previous page")?;
        let label = format!("{}: ", index + 1);
        let left = PAGE.saturating_sub(out.len() + label.len() + 1);
        if index - offset >= limit || (line.len() > left && !out.is_empty()) {
            let _ = writeln!(
                out,
                "[Lines {}–{next}. More lines available. next_offset={next}]",
                offset + 1
            );
            return Ok(out);
        }
        if line.len() > left {
            let end = boundary(line, left);
            let _ = writeln!(out, "{label}{}", &line[..end]);
            let _ = writeln!(
                out,
                "[Line {} continues. next_offset={index} byte_offset={}]",
                index + 1,
                start + end
            );
            return Ok(out);
        }
        let _ = writeln!(out, "{label}{line}");
        next = index + 1;
    }
    if next == offset {
        return Ok(if text.is_empty() {
            "[Empty file]"
        } else {
            "[End of file]"
        }
        .to_owned());
    }
    Ok(out)
}

struct Matches {
    pattern: regex::Regex,
    file: Option<regex::Regex>,
}

impl Matches {
    fn new(args: &ToolArgs) -> Result<Self, String> {
        let query = args
            .string("query")
            .filter(|s| !s.is_empty())
            .ok_or("Missing query")?;
        let literal = args.0.get("regex").and_then(Json::as_bool) != Some(true);
        let pattern = if literal {
            regex::escape(&query)
        } else {
            query
        };
        let build = |s: &str, case_insensitive| {
            regex::RegexBuilder::new(s)
                .case_insensitive(case_insensitive)
                .size_limit(2 << 20)
                .build()
                .map_err(|e| e.to_string())
        };
        let pattern = build(
            &pattern,
            args.0.get("case_sensitive").and_then(Json::as_bool) == Some(false),
        )?;
        let file = args
            .string("path_regex")
            .map(|s| build(&s, false))
            .transpose()?;
        Ok(Self { pattern, file })
    }
}

fn walk(
    files: &Files,
    args: &ToolArgs,
    search: bool,
    offset: usize,
    cancel: &Cancel,
) -> Result<String, String> {
    let query = search.then(|| Matches::new(args)).transpose()?;
    let limit = if search {
        args.number("limit", 50, 200)
    } else {
        args.number("limit", 1000, 1000)
    }
    .max(1);
    let path = relative(&args.string("path").unwrap_or_default())?;
    let resolved = files.dir.canonicalize(&path).map_err(|e| e.to_string())?;
    let dir = files.root.join(resolved);
    let mut builder = winc_search::walker(&dir);
    builder.follow_links(false);
    builder.sort_by_file_name(|a, b| a.cmp(b));
    let mut result = String::new();
    let mut count = 0usize;
    let mut push = |row: String| {
        if count >= offset {
            if count - offset >= limit
                || (!result.is_empty() && result.len() + row.len() + 1 > PAGE)
            {
                let _ = writeln!(result, "[More results available. next_offset={count}]");
                return false;
            }
            result.push_str(&row);
            result.push('\n');
        }
        count += 1;
        true
    };
    'entries: for entry in builder.build().filter_map(Result::ok) {
        if cancel.is_cancelled() {
            return Err("Cancelled".into());
        }
        let Some(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() || (!kind.is_file() && !kind.is_dir()) {
            continue;
        }
        let Ok(relative) = entry.path().strip_prefix(&files.root) else {
            continue;
        };
        if relative.as_os_str().is_empty() {
            continue;
        }
        let rel = relative.to_string_lossy();
        if let Some(query) = &query {
            if !kind.is_file()
                || query
                    .file
                    .as_ref()
                    .is_some_and(|pattern| !pattern.is_match(&rel))
            {
                continue;
            }
            let Ok(text) = files.read(&rel) else { continue };
            for (i, line) in text.lines().enumerate() {
                if i % 256 == 0 && cancel.is_cancelled() {
                    return Err("Cancelled".into());
                }
                let Some(hit) = query.pattern.find(line) else {
                    continue;
                };
                let start = boundary(line, hit.start().saturating_sub(400));
                let mut chars = line[start..].chars();
                let snippet = chars.by_ref().take(1000).collect::<String>();
                let head = if start > 0 { "…" } else { "" };
                let tail = if chars.next().is_some() { "…" } else { "" };
                if !push(format!("{rel}:{}: {head}{snippet}{tail}", i + 1)) {
                    break 'entries;
                }
            }
        } else if !push(format!("{rel}{}", if kind.is_dir() { "/" } else { "" })) {
            break;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_continues_at_utf8_boundaries_and_reports_only_real_remainders() {
        let text = format!("first\n{}\nlast\n", "好".repeat(FILE_LIMIT));
        let initial = read(&text, 0, 0, 400).unwrap();
        assert!(initial.contains("next_offset=1"));
        let part = read(&text, 1, 0, 400).unwrap();
        let bytes = part
            .split_once("byte_offset=")
            .unwrap()
            .1
            .trim_end_matches("]\n")
            .parse::<usize>()
            .unwrap();
        assert!(part.len() < FILE_LIMIT && bytes > 0 && bytes % 3 == 0);
        assert!(read(&text, 1, bytes, 400).unwrap().starts_with("2: 好"));
        assert_eq!(read(&text, 2, 0, 1).unwrap(), "3: last\n");
        assert_eq!(read("", 0, 0, 400).unwrap(), "[Empty file]");
        assert!(read("a\nb", 0, 0, 1).unwrap().contains("next_offset=1"));
    }

    #[cfg(unix)]
    #[test]
    fn agent_listing_skips_linked_directories_and_files() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let dir = root.path().canonicalize().unwrap();
        std::fs::write(dir.join("inside.txt"), "inside").unwrap();
        std::fs::write(outside.path().join("external.txt"), "outside").unwrap();
        symlink(outside.path(), dir.join("linked-dir")).unwrap();
        symlink(outside.path().join("external.txt"), dir.join("linked-file")).unwrap();
        let files = Files::open(&dir, Buffers::new()).unwrap();
        let call = ai::ToolCall {
            id: "list".into(),
            name: "list_files".into(),
            arguments: "{}".into(),
        };
        assert_eq!(
            page(&files, &call, &Cancel::default()).unwrap(),
            "inside.txt\n"
        );
    }

    #[test]
    fn listing_and_filtered_search_have_stable_offsets() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().canonicalize().unwrap();
        for name in ["a.rs", "b.rs", "c.txt"] {
            std::fs::write(dir.join(name), "foo1\nFOO2\nfoo3\n").unwrap();
        }
        let files = Files::open(&dir, Buffers::new()).unwrap();
        let run = |name: &str, args: &str| {
            page(
                &files,
                &ai::ToolCall {
                    id: "call".into(),
                    name: name.into(),
                    arguments: args.into(),
                },
                &Cancel::default(),
            )
            .unwrap()
        };
        assert!(run("list_files", r#"{"limit":2}"#).ends_with("next_offset=2]\n"));
        assert_eq!(run("list_files", r#"{"offset":2}"#), "c.txt\n");
        assert!(run("search_files", r#"{"query":"foo","limit":3}"#).ends_with("next_offset=3]\n"));
        assert_eq!(
            run(
                "search_files",
                r#"{"query":"^foo[0-9]","regex":true,"path_regex":"rs$","case_sensitive":false,"limit":2,"offset":4}"#
            ),
            "b.rs:2: FOO2\nb.rs:3: foo3\n"
        );
    }
}
