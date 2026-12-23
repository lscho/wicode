//! History text shared by the Markdown renderer and the in-chat search index.
use super::delegation;
use super::images::attachment_blocks;
use super::{Message, Role, ToolStatus};
use winc_preview::markdown::{self, Block, Inline, Run};
pub(crate) mod details;
mod find;
mod search;
pub(crate) mod text;
pub(crate) use search::matcher;
pub(crate) use search::{HistorySearch, MatchPart, Occurrence, extra_block, nth_match};

pub(crate) fn literal(text: &str) -> Block {
    Block::Paragraph(Inline {
        text: text.to_owned(),
        runs: vec![Run {
            end: text.len(),
            style: Default::default(),
        }],
        ..Inline::default()
    })
}

pub(crate) fn output(text: &str, lang: &str) -> Block {
    Block::Code {
        lang: lang.to_owned(),
        text: text.to_owned(),
        map: Default::default(),
    }
}

pub(crate) fn error_line(text: &str) -> std::borrow::Cow<'_, str> {
    let mut last = "";
    let mut diagnostic = "";
    for line in text.lines().rev().map(str::trim) {
        if line.is_empty() || line == "[stderr]" || crate::app::agent::exit_code(line).is_some() {
            continue;
        }
        if last.is_empty() {
            last = line;
        }
        // Browser automation often logs the exception as one long JSON line.
        // Prefer its actual diagnostic over the envelope and call frames.
        if line.len() <= 64 * 1024
            && let Some((_, raw)) = line.split_once('{')
            && raw.contains("\"exception\"")
            && let Some(data) = winc_config::Json::parse(&line[line.len() - raw.len() - 1..])
            && let Some(description) = data
                .get("exceptionDetails")
                .unwrap_or(&data)
                .get("exception")
                .and_then(|e| e.get("description")?.as_str())
            && let Some(reason) = description
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
        {
            return reason.to_owned().into();
        }
        let lower = line.to_ascii_lowercase();
        if lower.contains("error:")
            || lower.starts_with("error[")
            || lower.contains("error ts")
            || lower.contains("exception:")
            || lower.contains("fatal:")
            || lower.contains("panicked at")
            || lower.contains("permission denied")
            || lower.contains("command not found")
            || line.contains("错误")
        {
            if diagnostic.is_empty() {
                diagnostic = line;
            }
            if !lower.contains("could not compile")
                && !lower.contains("test failed")
                && !lower.contains("command failed")
                && !lower.contains("errors emitted")
                && !lower.starts_with("error: aborting")
            {
                return line.into();
            }
        }
    }
    if diagnostic.is_empty() {
        last.into()
    } else {
        diagnostic.into()
    }
}

pub(crate) fn row_blocks(message: &Message, streaming: bool, expand_tools: bool) -> Vec<Block> {
    let mut blocks = match &message.role {
        Role::User => {
            let mut blocks = markdown::parse(&message.text).blocks;
            blocks.extend(attachment_blocks(&message.text));
            blocks
        }
        Role::UserWithImages(images) => {
            let mut blocks = markdown::parse(&message.text).blocks;
            blocks.extend(images.iter().enumerate().map(|(i, image)| image.block(i)));
            blocks
        }
        Role::Assistant | Role::Partial => {
            markdown::parse(&crate::app::agent::visible_text(&message.text, streaming)).blocks
        }
        Role::Review(report) => markdown::parse(&report.text(true)).blocks,
        Role::Tool(tool) if tool.call.name == "task_plan" && (tool.expanded || expand_tools) => {
            markdown::parse(&message.text).blocks
        }
        Role::Tool(tool)
            if (tool.expanded || expand_tools)
                && let Some(child) = &tool.history.delegated =>
        {
            delegated_blocks(child, &tool.call.arguments, &message.text)
        }
        Role::Tool(tool)
            if let Some(child) = &tool.history.delegated
                && child.status == delegation::Status::Failed
                && !child.activity.is_empty() =>
        {
            vec![literal(
                &child.activity.chars().take(140).collect::<String>(),
            )]
        }
        Role::Tool(tool)
            if (tool.expanded || expand_tools)
                && tool.status == ToolStatus::Done
                && matches!(
                    tool.call.name.as_str(),
                    delegation::WAIT | delegation::LIST | delegation::CANCEL
                )
                && let Some(blocks) = delegated_results(&tool.call.arguments, &message.text) =>
        {
            blocks
        }
        Role::Tool(tool)
            if (tool.expanded || expand_tools) && tool.call.name == "request_user_input" =>
        {
            let mut blocks = vec![literal(&tool.detail())];
            if !message.text.is_empty() {
                blocks.extend(markdown::parse(&message.text).blocks);
            }
            blocks
        }
        Role::Tool(tool)
            if (tool.expanded || expand_tools)
                && matches!(
                    tool.call.name.as_str(),
                    super::elicitation::FORM | super::elicitation::URL
                )
                && let Some(args) = winc_config::Json::parse(&tool.call.arguments) =>
        {
            let mut blocks = Vec::new();
            if let Some(prompt) = args.get("message").and_then(winc_config::Json::as_str) {
                blocks.push(literal(prompt));
            }
            let fields = args
                .get("fields")
                .and_then(winc_config::Json::as_array)
                .unwrap_or_default()
                .iter()
                .filter_map(winc_config::Json::as_str)
                .collect::<Vec<_>>()
                .join(" · ");
            if !fields.is_empty() {
                blocks.push(literal(&fields));
            }
            if let Some(origin) = args.get("origin").and_then(winc_config::Json::as_str) {
                blocks.push(literal(origin));
            }
            if !message.text.is_empty() {
                blocks.push(literal(&message.text));
            }
            blocks
        }
        Role::Tool(tool)
            if (tool.expanded || expand_tools) && tool.call.name == "compact_context" =>
        {
            markdown::parse(&message.text).blocks
        }
        Role::Tool(tool)
            if (tool.expanded || expand_tools)
                && super::review::evidence_tool(&tool.call.name)
                && tool.status == ToolStatus::Done
                && let Some(diff) = super::review::preview(&message.text) =>
        {
            vec![output(&diff, "diff")]
        }
        Role::Tool(tool)
            if (tool.expanded || expand_tools)
                && tool.call.name == super::review::READ_SOURCE
                && tool.status == ToolStatus::Done
                && let Some((heading, text, language)) =
                    super::review::related_source_preview(&message.text) =>
        {
            vec![literal(&heading), output(&text, language)]
        }
        Role::Tool(tool)
            if (tool.expanded || expand_tools) && tool.call.name == super::resources::FOLLOW =>
        {
            super::resources::blocks(tool, &message.text).unwrap_or_default()
        }
        Role::Tool(tool)
            if (tool.expanded || expand_tools)
                && tool.status == ToolStatus::Done
                && matches!(
                    tool.call.name.as_str(),
                    super::resources::LIST | super::resources::READ | super::resources::WATCH
                )
                && let Some(blocks) = super::resources::blocks(tool, &message.text) =>
        {
            return blocks;
        }
        Role::Tool(tool)
            if (tool.expanded || expand_tools)
                && tool.call.name == "inspect_symbol"
                && tool.status == ToolStatus::Done
                && let Some(mut locations) = symbol_locations(&message.text) =>
        {
            let mut blocks = vec![output(&tool.call.arguments, "json")];
            blocks.append(&mut locations);
            blocks
        }
        Role::Tool(tool) if tool.status == ToolStatus::Blocked => {
            let mut blocks = vec![literal(&message.text)];
            if tool.expanded || expand_tools {
                let args = winc_config::Json::parse(&tool.call.arguments)
                    .map_or_else(|| tool.call.arguments.clone(), |v| v.write(0));
                blocks.push(output(&args, "json"));
            }
            blocks
        }
        Role::Tool(tool) if tool.expanded || expand_tools => {
            let args = winc_config::Json::parse(&tool.call.arguments)
                .map_or_else(|| tool.call.arguments.clone(), |v| v.write(0));
            let mut payload = vec![output(&args, "json")];
            if !message.text.is_empty() {
                let language = match tool.call.name.as_str() {
                    "apply_patch" => "diff",
                    "read_file" if tool.status == ToolStatus::Done => {
                        let path = tool.detail();
                        winc_syntax::detect(path.rsplit(['/', '\\']).next().unwrap_or(&path)).id
                    }
                    _ if tool.history.mcp.is_some()
                        && winc_config::Json::parse(&message.text).is_some() =>
                    {
                        "json"
                    }
                    _ => "",
                };
                payload.push(output(&message.text, language));
            }
            payload
        }
        Role::Tool(tool) if tool.shows_output_when_collapsed() => {
            let line = match tool.unread_after_listing(&message.text) {
                Some(path) => winc_i18n::t!("agent-listed-unread", path = path).into(),
                None => error_line(&message.text),
            };
            if line.is_empty() {
                Vec::new()
            } else if let Some((end, _)) = line.char_indices().nth(140) {
                vec![literal(&format!("{}…", &line[..end]))]
            } else {
                vec![literal(&line)]
            }
        }
        Role::Tool(_) => Vec::new(),
        _ => vec![literal(&message.text)],
    };
    if let Role::Tool(tool) = &message.role
        && let Some(media) = &tool.history.media
    {
        blocks.extend(media.blocks(tool.expanded || expand_tools));
    }
    blocks
}

fn delegated_blocks(child: &delegation::Snapshot, args: &str, result: &str) -> Vec<Block> {
    use winc_i18n::t;
    let mut actions = vec![(t!("agent-child-open"), delegation::LINK)];
    if child.status == delegation::Status::Running {
        actions.extend([
            (t!("agent-delegation-guidance"), delegation::GUIDE_LINK),
            (t!("agent-delegation-stop"), delegation::STOP_LINK),
        ]);
    } else if child.has_worktree() {
        actions.extend([
            (t!("agent-delegation-preview-patch"), delegation::DIFF_LINK),
            (t!("agent-delegation-apply-patch"), delegation::APPLY_LINK),
        ]);
    }
    let mut inline = Inline::default();
    for (label, prefix) in actions {
        if !inline.text.is_empty() {
            inline.text.push_str(" · ");
            inline.runs.push(Run {
                end: inline.text.len(),
                style: Default::default(),
            });
        }
        inline.text.push_str(label);
        inline.links.push(format!("{prefix}{}", child.id));
        inline.runs.push(Run {
            end: inline.text.len(),
            style: markdown::Style {
                link: inline.links.len() as u16,
                ..Default::default()
            },
        });
    }
    let mut blocks = Vec::new();
    if child.task() != child.name {
        blocks.push(literal(child.task()));
    }
    if let Some(role) = child.role_label() {
        blocks.push(literal(&role));
    }
    blocks.push(Block::Paragraph(inline));
    if child.reused {
        blocks.push(literal(t!("agent-delegation-reused")));
    }
    if !child.activity.is_empty() {
        blocks.push(literal(&child.activity));
    }
    if !child.answer().is_empty() {
        blocks.extend(markdown::parse(child.answer()).blocks);
    }
    blocks.push(delegation_payload(args, result));
    blocks
}

fn delegation_payload(args: &str, result: &str) -> Block {
    let summary = winc_i18n::t!("agent-child-tool-details");
    Block::Details {
        open: false,
        summary: Inline {
            text: summary.to_owned(),
            runs: vec![Run {
                end: summary.len(),
                style: Default::default(),
            }],
            ..Default::default()
        },
        blocks: [args, result]
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(|s| {
                winc_config::Json::parse(s)
                    .map_or_else(|| output(s, "json"), |json| output(&json.write(0), "json"))
            })
            .collect(),
    }
}

fn delegated_results(args: &str, result: &str) -> Option<Vec<Block>> {
    use winc_i18n::t;
    let data = winc_config::Json::parse(result)?;
    let children = data
        .get("agents")
        .and_then(winc_config::Json::as_array)
        .or_else(|| data.as_array())
        .unwrap_or_else(|| std::slice::from_ref(&data));
    let mut blocks = Vec::new();
    for child in children.iter().take(8) {
        let id = child.get("id")?.as_str()?.trim();
        if !delegation::valid_id(id) {
            continue;
        }
        let name: String = child.get("name")?.as_str()?.chars().take(54).collect();
        let status = delegation::Status::from_key(child.get("status")?.as_str()?)?;
        let label = format!("{name} · {}", status.label());
        blocks.push(Block::Paragraph(Inline {
            runs: vec![Run {
                end: label.len(),
                style: markdown::Style {
                    link: 1,
                    ..Default::default()
                },
            }],
            text: label,
            links: vec![format!("{}{id}", delegation::LINK)],
            ..Inline::default()
        }));
    }
    if blocks.is_empty() {
        blocks.push(literal(t!("agent-delegation-no-results")));
    }
    if data.get("timedOut").and_then(winc_config::Json::as_bool) == Some(true) {
        blocks.push(literal(t!("agent-delegation-wait-timeout")));
    }
    blocks.push(delegation_payload(args, result));
    Some(blocks)
}

fn symbol_locations(text: &str) -> Option<Vec<Block>> {
    use winc_i18n::t;
    let notice = t!("agent-retry-reused");
    let reused = text.strip_prefix(notice).and_then(|s| s.strip_prefix('\n'));
    let text = reused.unwrap_or(text);
    let (json, guidance) = text.split_once('\n').unwrap_or((text, ""));
    let data = winc_config::Json::parse(json)?;
    let locations = data.get("locations")?.as_array()?;
    let source = match data.get("source")?.as_str()? {
        "language_server" => t!("agent-symbols-server"),
        "syntax" => t!("agent-symbols-syntax"),
        _ => return None,
    };
    let mut blocks = Vec::new();
    if reused.is_some() {
        blocks.push(literal(notice));
    }
    blocks.push(literal(&format!("{source} · {}", locations.len())));
    for item in locations {
        let path = item.get("path")?.as_str()?;
        let line = item.get("line")?.as_number()? as usize;
        let col = item.get("column")?.as_number()? as usize;
        let label = format!("{path}:{line}:{col}");
        let text = format!("{label}\n{}", item.get("detail")?.as_str()?);
        blocks.push(Block::Paragraph(Inline {
            runs: vec![
                Run {
                    end: label.len(),
                    style: markdown::Style {
                        link: 1,
                        ..Default::default()
                    },
                },
                Run {
                    end: text.len(),
                    style: Default::default(),
                },
            ],
            links: vec![format!("./{}:{line}:{col}", path.replace('%', "%25"))],
            text,
            ..Inline::default()
        }));
    }
    if data.get("truncated").and_then(winc_config::Json::as_bool) == Some(true) {
        blocks.push(literal(t!("agent-symbols-more")));
    }
    if !guidance.trim().is_empty() {
        blocks.push(literal(guidance.trim()));
    }
    Some(blocks)
}
