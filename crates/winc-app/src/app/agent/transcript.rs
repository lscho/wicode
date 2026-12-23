//! Text-tool fallback and context construction for the built-in providers.
use super::*;

pub(super) fn tool_blocks(reply: &str, streaming: bool) -> (String, Vec<ParsedCall>) {
    let mut clean = String::new();
    let mut calls = Vec::new();
    let mut fence = None;
    let mut lines = reply.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start_matches(' ');
        let indented = line.len() - trimmed.len() >= 4;
        let marker = trimmed.as_bytes().first().copied().unwrap_or(0);
        let count = trimmed.bytes().take_while(|&b| b == marker).count();
        if !indented && matches!(marker, 96 | b'~') && count >= 3 {
            match fence {
                Some((ch, len))
                    if ch == marker && count >= len && trimmed[count..].trim().is_empty() =>
                {
                    fence = None
                }
                None => fence = Some((marker, count)),
                _ => {}
            }
            clean.push_str(line);
            continue;
        }
        if indented || fence.is_some() || !trimmed.starts_with("<tool>") {
            clean.push_str(line);
            continue;
        }
        let mut block = line.to_owned();
        while !block.trim_end().ends_with("</tool>") && !block.contains("</tool>") {
            let Some(next) = lines.next() else { break };
            block.push_str(next);
        }
        let body = block
            .trim()
            .strip_prefix("<tool>")
            .and_then(|s| s.strip_suffix("</tool>"));
        if let Some(args) = body.and_then(|s| Json::parse(s.trim()))
            && let Some(name) = args.get("name").and_then(Json::as_str)
        {
            calls.push(ParsedCall {
                name: name.to_owned(),
                args,
            });
        } else if !streaming || block.contains("</tool>") {
            clean.push_str(&block);
        }
    }
    (clean.trim().to_owned(), calls)
}

/// Complete native call groups on stop, budget exhaustion, or recovery after a crash.
pub(super) fn close_pending(messages: &mut Vec<ChatMessage>) {
    let Some(last) = messages.iter().rposition(|m| m.role != "tool") else {
        return;
    };
    let missing: Vec<_> = messages[last]
        .calls
        .iter()
        .filter(|call| {
            !messages[last + 1..]
                .iter()
                .any(|m| m.tool_call_id.as_deref() == Some(&call.id))
        })
        .map(|c| c.id.clone())
        .collect();
    for id in missing {
        messages.push(ChatMessage::tool_result(
            id,
            "Interrupted before a result was recorded.",
        ));
    }
}

pub(super) const IMAGE_TOKENS: usize = 1024;

pub(super) fn cost(message: &ChatMessage) -> usize {
    message.images.len() * IMAGE_TOKENS
        + estimate_tokens(&message.content)
        + message
            .calls
            .iter()
            .map(|c| estimate_tokens(&c.arguments) + estimate_tokens(&c.name))
            .sum::<usize>()
        + message
            .response_items
            .iter()
            .map(|i| estimate_tokens(i))
            .sum::<usize>()
        + 4
}

fn excerpt(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// Budget for the serialized conversation. Tool definitions and generated output
/// share the model's window with the instructions, tool results and attachments.
#[derive(Clone, Copy)]
pub(super) struct Budget {
    tokens: usize,
    schema: usize,
    messages: usize,
}

impl Budget {
    pub(super) fn new(endpoint: Option<&Endpoint>, tools: &[ToolDef]) -> Self {
        let window = endpoint.and_then(|e| e.context_window);
        let tokens = window.map_or(HISTORY_TOKENS, |w| {
            w.saturating_sub(endpoint.map_or(0, Endpoint::output_allowance))
        });
        let schema = tools
            .iter()
            .map(|tool| {
                estimate_tokens(&tool.name)
                    + estimate_tokens(&tool.description)
                    + estimate_tokens(&tool.schema.compact())
                    + 8
            })
            .sum();
        Self {
            tokens: tokens.saturating_sub(schema),
            schema,
            messages: if window.is_some() {
                usize::MAX
            } else {
                HISTORY_MESSAGES
            },
        }
    }

    pub(super) fn usage(self, request: &[ChatMessage]) -> usize {
        self.schema + request.iter().map(cost).sum::<usize>()
    }

    pub(super) fn needs_compaction(self, messages: &[ChatMessage]) -> bool {
        messages.len().saturating_sub(1) > self.messages
            || messages.iter().map(cost).sum::<usize>() > self.tokens
    }
}

pub(super) fn user_intent(message: &ChatMessage) -> bool {
    message.role == "user"
        && message.tool_call_id.is_none()
        && message.content != job::completion::RESUME
        && message.content != job::completion::RECHECK
        && !visual::is_result(message)
        && !delegation::is_report(message)
}

/// Keep the latest user instruction and the complete most recent call/result
/// group. An instruction or tool result that cannot fit gets an explicit error.
pub(super) fn compact(
    messages: &[ChatMessage],
    budget: Budget,
) -> Result<Vec<ChatMessage>, String> {
    let Some((system, all)) = messages.split_first() else {
        return Ok(Vec::new());
    };
    let mut groups = Vec::new();
    let mut start = 0;
    for (i, m) in all.iter().enumerate().skip(1) {
        if m.role != "tool" && m.tool_call_id.is_none() && !visual::is_result(m) {
            groups.push(&all[start..i]);
            start = i;
        }
    }
    if !all.is_empty() {
        groups.push(&all[start..]);
    }
    let costs: Vec<usize> = groups.iter().map(|g| g.iter().map(cost).sum()).collect();
    let system_tokens = cost(system);
    if system_tokens + costs.iter().sum::<usize>() <= budget.tokens && all.len() <= budget.messages
    {
        return Ok(messages.to_vec());
    }
    let intent = groups.iter().rposition(|g| user_intent(&g[0]));
    let mut used = system_tokens;
    let mut count = 0;
    let mut kept = vec![false; groups.len()];
    for (i, group) in groups.iter().enumerate() {
        if Some(i) == intent || i + 1 == groups.len() {
            kept[i] = true;
            used += costs[i];
            count += group.len();
        }
    }
    if used > budget.tokens {
        return Err(t!(
            "agent-context-required",
            needed = used,
            available = budget.tokens
        ));
    }
    let summary_tokens = ((budget.tokens - used) / 4).min(2400);
    let target = budget.tokens - summary_tokens;
    for (i, group) in groups.iter().enumerate().rev() {
        if kept[i] {
            continue;
        }
        if used + costs[i] > target || count + group.len() > budget.messages {
            break;
        }
        kept[i] = true;
        used += costs[i];
        count += group.len();
    }
    let omitted = groups
        .iter()
        .zip(&kept)
        .filter(|(_, keep)| !**keep)
        .flat_map(|(group, _)| group.iter())
        .collect::<Vec<_>>();
    let mut request = vec![system.clone()];
    if !omitted.is_empty() && summary_tokens >= 16 {
        let mut summary = String::from("Earlier conversation (condensed):\n");
        if let Some(user) = omitted.iter().rfind(|m| user_intent(m)) {
            summary.push_str(&format!("User request: {}\n", excerpt(&user.content, 1100)));
        }
        for m in &omitted[omitted.len().saturating_sub(8)..] {
            let tools = m
                .calls
                .iter()
                .take(12)
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            summary.push_str(&format!(
                "{} {}: {}\n",
                m.role,
                tools,
                excerpt(&m.content, 100)
            ));
        }
        if estimate_tokens(&summary) + 4 > summary_tokens {
            summary = excerpt(&summary, summary_tokens.saturating_sub(5));
        }
        let mut handoff = ChatMessage::new("user", summary);
        let room = budget.tokens.saturating_sub(used + cost(&handoff));
        if !groups
            .iter()
            .zip(&kept)
            .any(|(g, k)| *k && g.iter().any(|m| !m.images.is_empty()))
        {
            compaction::carry_images(&mut handoff, omitted.iter().rev().copied(), room);
        }
        request.push(handoff);
    }
    for (group, keep) in groups.into_iter().zip(kept) {
        if keep {
            request.extend_from_slice(group);
        }
    }
    Ok(request)
}
