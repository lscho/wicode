//! An explicit search can collect sources independently of the chat model.
use super::*;

#[cfg(test)]
mod tests;

pub(super) const TOOL: &str = "web_search";
const MAX_QUERY: usize = 4096;
const MAX_SOURCES: usize = 12;

pub(super) fn query(input: &str) -> Result<Option<&str>, String> {
    let (name, query) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
    if name != "/web" {
        return Ok(None);
    }
    let query = query.trim();
    if query.is_empty() || query.len() > MAX_QUERY || query.contains('\0') {
        return Err(t!("agent-web-query").to_owned());
    }
    Ok(Some(query))
}

pub(super) fn hosted(protocol: winc_config::AiProtocol) -> bool {
    protocol == winc_config::AiProtocol::Responses
}

pub(super) fn definition() -> ToolDef {
    ToolDef {
        name: TOOL.into(),
        description: "Search the web and cite sources".into(),
        schema: Json::Null,
    }
}

#[derive(Clone, Debug)]
pub(super) struct Request {
    pub server: String,
    pub tool: String,
    pub query: String,
}

impl Request {
    pub(super) fn select(
        query: Option<&str>,
        protocol: Option<winc_config::AiProtocol>,
        configured: Option<&str>,
        saved: Option<Self>,
    ) -> Result<Option<Self>, String> {
        let Some(query) = query else { return Ok(None) };
        if let Some(saved) = saved {
            return Ok(Some(saved));
        }
        if let Some(configured) = configured {
            return Self::new(configured, query).map(Some);
        }
        if protocol.is_some_and(hosted) {
            return Ok(None);
        }
        Err(t!("agent-web-provider").to_owned())
    }

    pub(super) fn new(setting: &str, query: &str) -> Result<Self, String> {
        let (server, tool) = setting
            .trim()
            .split_once('/')
            .filter(|(server, tool)| {
                resources::valid_name(server)
                    && !tool.is_empty()
                    && tool.len() <= 128
                    && !tool.chars().any(char::is_control)
            })
            .ok_or_else(|| t!("agent-web-config-invalid").to_owned())?;
        Ok(Self {
            server: server.into(),
            tool: tool.into(),
            query: query.into(),
        })
    }

    pub(super) fn encode(&self) -> Json {
        Json::object([
            ("server", Json::String(self.server.clone())),
            ("tool", Json::String(self.tool.clone())),
            ("query", Json::String(self.query.clone())),
        ])
    }

    pub(super) fn decode(value: &Json) -> Option<Self> {
        let server = value.get("server")?.as_str()?;
        let tool = value.get("tool")?.as_str()?;
        let query = value.get("query")?.as_str()?;
        self::query(&format!("/web {query}")).ok().flatten()?;
        Self::new(&format!("{server}/{tool}"), query).ok()
    }
}

fn source_url(url: &str) -> bool {
    let address = url.split_once('#').map_or(url, |(address, _)| address);
    url.len() <= 2048
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
        && address.parse::<::http::Uri>().is_ok_and(|uri| {
            matches!(uri.scheme_str(), Some("https" | "http"))
                && uri.authority().is_some_and(|authority| {
                    !authority.host().is_empty() && !authority.as_str().contains(['@', '%', '\\'])
                })
        })
}

fn rows(value: &Json) -> &[Json] {
    value
        .get("results")
        .or_else(|| value.get("sources"))
        .unwrap_or(value)
        .as_array()
        .unwrap_or_default()
}

/// Normalize MCP results before they enter the model history.
pub(super) fn results(result: &Json) -> (ToolStatus, String) {
    if result.get("isError").and_then(Json::as_bool) == Some(true) {
        return mcp::tool_output(result);
    }
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    let mut left = FILE_LIMIT / 2;
    let mut add = |entry: &Json| {
        if entries.len() == MAX_SOURCES {
            return;
        }
        let Some(url) = entry
            .get("url")
            .or_else(|| entry.get("uri"))
            .and_then(Json::as_str)
            .filter(|url| source_url(url) && seen.insert((*url).to_owned()))
        else {
            return;
        };
        let field = |keys: &[&str], max| {
            keys.iter()
                .find_map(|key| entry.get(key)?.as_str())
                .unwrap_or_default()
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(max)
                .collect::<String>()
        };
        let title = field(&["title", "name"], 180);
        let row = Json::object([
            ("url", Json::String(url.to_owned())),
            (
                "title",
                Json::String(if title.is_empty() {
                    url.to_owned()
                } else {
                    title
                }),
            ),
            (
                "snippet",
                Json::String(field(&["snippet", "description", "text"], 480)),
            ),
        ]);
        if let Some(remaining) = left.checked_sub(row.compact().len() + 1) {
            left = remaining;
            entries.push(row);
        }
    };
    if let Some(structured) = result.get("structuredContent") {
        rows(structured).iter().for_each(&mut add);
    }
    if let Some(content) = result.get("content").and_then(Json::as_array) {
        for item in content {
            match item.get("type").and_then(Json::as_str) {
                Some("resource_link") => add(item),
                Some("text") => {
                    if let Some(json) = item
                        .get("text")
                        .and_then(Json::as_str)
                        .and_then(Json::parse)
                    {
                        rows(&json).iter().for_each(&mut add);
                    }
                }
                _ => {}
            }
        }
    }
    (
        ToolStatus::Done,
        Json::object([("results", Json::Array(entries))]).compact(),
    )
}

pub(super) fn sources(output: &str) -> Vec<(String, String)> {
    let Some(value) = Json::parse(output) else {
        return Vec::new();
    };
    ai::web_sources(&value)
        .into_iter()
        .filter(|(_, url)| source_url(url))
        .collect()
}
