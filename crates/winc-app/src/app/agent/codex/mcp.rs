//! MCP inventory and browser sign-in on a Codex runtime connection.
use super::*;

const LOGIN_REQUEST: u32 = 13;
const LOGIN_SECONDS: u32 = 300;

#[cfg(test)]
mod tests;

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

pub(super) fn inventory_row(server: &Json, local: bool) -> String {
    let name = get(server, "name");
    let status = if get(server, "runtimeStatus") == "authenticationRequired" {
        "notLoggedIn"
    } else {
        get(server, "authStatus")
    };
    let label = match status {
        "oAuth" => t!("agent-mcp-authenticated"),
        "notLoggedIn" => t!("agent-mcp-auth-needed"),
        "bearerToken" => t!("agent-mcp-auth-token"),
        "unsupported" => t!("agent-mcp-auth-unsupported"),
        _ => t!("agent-mcp-auth-unknown"),
    };
    let mut row = format!("**{}** · {label}", review::plain(name));
    if let Some(tools) = server
        .get("tools")
        .and_then(Json::as_object)
        .filter(|tools| !tools.is_empty())
    {
        row.push_str("\n\n");
        row.push_str(
            &tools
                .keys()
                .map(|tool| review::plain(tool))
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    if local && status == "notLoggedIn" && valid_name(name) {
        row.push_str(&format!("\n\n`/mcp login {name}`"));
    }
    row
}

pub(super) fn login(
    rpc: &mut Connection,
    thread: Option<&str>,
    name: &str,
    cancel: &Cancel,
    emit: &dyn Fn(AgentEvent),
    ask: &dyn Fn(ApprovalRequest) -> Decision,
) {
    let id = sessions::new_id();
    emit(AgentEvent::Started(ai::ToolCall {
        id: id.clone(),
        name: "mcp_login".into(),
        arguments: Json::object([("tool", s(name))]).compact(),
    }));
    let result = login_flow(rpc, thread, name, &id, cancel, ask);
    let (status, output) = match result {
        Ok(Some(true)) => (ToolStatus::Done, t!("agent-mcp-login-done", name = name)),
        Ok(Some(false)) => (
            ToolStatus::Denied,
            t!("agent-mcp-login-cancelled").to_owned(),
        ),
        Ok(None) => (ToolStatus::Interrupted, String::new()),
        Err(error) => (ToolStatus::Failed, error),
    };
    emit(AgentEvent::Result {
        wire: ChatMessage::tool_result(&id, ""),
        id,
        status,
        output,
    });
}

fn login_flow(
    rpc: &mut Connection,
    thread: Option<&str>,
    name: &str,
    activity: &str,
    cancel: &Cancel,
    ask: &dyn Fn(ApprovalRequest) -> Decision,
) -> Result<Option<bool>, String> {
    let mut params = vec![
        ("name", s(name)),
        ("timeoutSecs", Json::Number(LOGIN_SECONDS.into())),
    ];
    if let Some(thread) = thread {
        params.push(("threadId", s(thread)));
    }
    rpc.request(LOGIN_REQUEST, "mcpServer/oauth/login", Json::object(params))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let result = loop {
        let Some(message) = next(rpc, cancel, deadline)? else {
            return Ok(None);
        };
        if message.get("id").and_then(Json::as_number) == Some(LOGIN_REQUEST.into())
            && message.get("method").is_none()
        {
            break message
                .get("result")
                .cloned()
                .ok_or_else(|| t!("agent-mcp-login-failed").to_owned())?;
        }
    };
    let url = get(&result, "authorizationUrl");
    let origin = oauth_origin(url).ok_or_else(|| t!("agent-mcp-login-invalid").to_owned())?;
    let login = get(&result, "loginId");
    let deadline = Instant::now() + Duration::from_secs(LOGIN_SECONDS.into());
    let answer = ask(ApprovalRequest {
        call_id: activity.to_owned(),
        tool: "mcp_login".into(),
        title: t!("agent-mcp-login-title", name = name),
        detail: format!("{origin}\n{url}"),
        choices: vec![],
        diff: vec![],
        edit: None,
        elicitation: None,
    });
    if cancel.is_cancelled() {
        return Ok(None);
    }
    if !matches!(answer, Decision::Allow) {
        return Ok(Some(false));
    }
    while let Some(message) = next(rpc, cancel, deadline)? {
        if get(&message, "method") == "mcpServer/oauthLogin/completed"
            && let Some(params) = message.get("params")
            && get(params, "name") == name
            && get(params, "loginId") == login
            && (get(params, "threadId").is_empty() || Some(get(params, "threadId")) == thread)
        {
            return if params.get("success").and_then(Json::as_bool) == Some(true) {
                Ok(Some(true))
            } else {
                Err(t!("agent-mcp-login-failed").to_owned())
            };
        }
    }
    Ok(None)
}

fn next(rpc: &Connection, cancel: &Cancel, deadline: Instant) -> Result<Option<Json>, String> {
    while !cancel.is_cancelled() {
        if Instant::now() >= deadline {
            return Err(t!("agent-mcp-login-timeout").to_owned());
        }
        if let Some(message) = rpc
            .poll()
            .map_err(|_| t!("agent-mcp-login-failed").to_owned())?
        {
            return Ok(Some(message));
        }
    }
    Ok(None)
}

fn oauth_origin(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme, "https" | "http")
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    url.get(..scheme.len() + 3 + authority.len())
}
