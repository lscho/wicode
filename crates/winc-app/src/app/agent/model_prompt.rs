//! Built-in model instructions and the tools offered with each request.
use super::{Json, Path, Skill, ToolDef};
use winc_i18n::Locale;

/// 给模型的系统提示：说明工具、工作区边界，以及正在使用的技能。
pub(super) fn system_prompt(
    language: Locale,
    root: Option<&Path>,
    skill: Option<&Skill>,
    tools: &[ToolDef],
) -> String {
    let language = match language {
        Locale::ZhCn => "Simplified Chinese",
        Locale::ZhHant => "Traditional Chinese",
        Locale::EnUs => "English",
    };
    let names = tools
        .iter()
        .map(|tool| tool.name.as_ref())
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!(
        "You are WiCode Agent, a coding assistant inside the WiCode editor. Reply in {language}. Be concise. \
You can inspect and change the user's project with the tools the API provides. Call one tool at a time and \
wait for its result. If the API gives you no tools, or the tool you need is missing, you may instead output \
a block exactly like this on its own lines:\n\
<tool>{{\"name\":\"read_file\",\"path\":\"relative/path.rs\"}}</tool>\n\
Tools available here: {names}.\n\
Rules: paths are relative to the workspace root and must stay inside it; never claim a file was changed or \
a command was run unless the matching tool succeeded. Prefer built-in file tools for reading, listing and searching. \
For environment checks prefer simple command -v or --version probes. Keep scripts separate from unrelated checks. \
Use the private temporary directory for transient browser profiles and caches. Respect requests to skip tests. \
If a tool fails, diagnose the cause before retrying. Do not repeat a failing action unchanged.\n"
    );
    if tools
        .iter()
        .any(|tool| tool.name == super::delegation::SPAWN)
    {
        text.push_str("When the user or applicable project or skill instructions request delegation, start independent read-only investigations before waiting for their results. Review their evidence before drawing conclusions.\n");
    }
    if let Some(root) = root {
        let _ = std::fmt::Write::write_fmt(
            &mut text,
            format_args!("Workspace root: {}\n", root.display()),
        );
    }
    if let Some(skill) = skill {
        let _ = std::fmt::Write::write_fmt(
            &mut text,
            format_args!(
                "\nActive skill: {} — {}\n{}\n",
                skill.name, skill.description, skill.body
            ),
        );
    }
    text
}

/// Agent 提供给模型的工具：名称、说明和参数的 Schema。
pub(super) fn tool_defs() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "request_user_input".into(),
            description: "Ask the user for a decision needed to proceed and wait for their reply. Optionally suggest up to three short answers.".into(),
            schema: schema(
                r#"{"type":"object","properties":{"question":{"type":"string"},"options":{"type":"array","items":{"type":"string"},"maxItems":3}},"required":["question"]}"#,
            ),
        },
        ToolDef {
            name: "read_file".into(),
            description: "Read a text file inside the workspace; returns numbered lines.".into(),
            schema: schema(
                r#"{"type":"object","properties":{"path":{"type":"string","description":"Path relative to the workspace root"},"offset":{"type":"integer","description":"First line, 0-based"},"limit":{"type":"integer","description":"How many lines, default 400"}},"required":["path"]}"#,
            ),
        },
        ToolDef {
            name: "list_files".into(),
            description: "List files and folders under a directory of the workspace.".into(),
            schema: schema(
                r#"{"type":"object","properties":{"path":{"type":"string","description":"Directory relative to the workspace root, default the root"}}}"#,
            ),
        },
        ToolDef {
            name: "inspect_symbol".into(),
            description: "Inspect an outline, definition, references or direct call/type relationships. Call and type hierarchy require a supporting language server attached to the open file. Outline, definition and references can also return syntax candidates. Line and column count from 1 in Unicode characters.".into(),
            schema: schema(
                r#"{"type":"object","properties":{"operation":{"type":"string","enum":["outline","definition","references","incoming_calls","outgoing_calls","supertypes","subtypes"]},"path":{"type":"string","description":"Workspace-relative source file"},"line":{"type":"integer","minimum":1,"description":"Required except for outline"},"column":{"type":"integer","minimum":1,"description":"Required except for outline"},"limit":{"type":"integer","minimum":1,"maximum":100}},"required":["operation","path"]}"#,
            ),
        },
        ToolDef {
            name: "search_files".into(),
            description: "Search text files in the workspace for a substring.".into(),
            schema: schema(
                r#"{"type":"object","properties":{"query":{"type":"string"},"path":{"type":"string","description":"Directory to search, default the root"},"limit":{"type":"integer","description":"Maximum hits, default 50"}},"required":["query"]}"#,
            ),
        },
        ToolDef {
            name: "write_file".into(),
            description: "Create or overwrite a text file. The user is asked to approve the change first.".into(),
            schema: schema(
                r#"{"type":"object","properties":{"path":{"type":"string","description":"Path relative to the workspace root"},"content":{"type":"string","description":"Full new content of the file"}},"required":["path","content"]}"#,
            ),
        },
        ToolDef {
            name: "update_plan".into(),
            description: "Update the task plan with a Markdown checklist.".into(),
            schema: schema(
                r#"{"type":"object","properties":{"plan":{"type":"string"}},"required":["plan"]}"#,
            ),
        },
        ToolDef {
            name: "edit_file".into(),
            description: "Replace one exact, unique old_text in a workspace file after user review.".into(),
            schema: schema(
                r#"{"type":"object","properties":{"path":{"type":"string"},"old_text":{"type":"string"},"new_text":{"type":"string"}},"required":["path","old_text","new_text"]}"#,
            ),
        },
        ToolDef {
            name: "run_command".into(),
            description: "Run a shell command and return its output. If the command needs the network or write access outside the workspace, request expanded permissions explicitly.".into(),
            schema: schema(
                r#"{"type":"object","properties":{"command":{"type":"string","description":"Command line, run with sh -c (cmd /C on Windows)"},"cwd":{"type":"string","description":"Directory to run in, relative to the workspace root"},"timeout_seconds":{"type":"integer","minimum":1,"maximum":3600},"sandbox_permissions":{"type":"string","enum":["use_default","require_escalated"],"description":"Keep the default sandbox unless this command needs broader filesystem or network access and is eligible for approval."}},"required":["command"]}"#,
            ),
        },
    ]
}

/// 解析一段参数的 Schema；写错了就当作没有参数，不至于让整个面板不可用。
fn schema(text: &str) -> Json {
    Json::parse(text).unwrap_or_else(|| Json::object(std::iter::empty::<(&str, Json)>()))
}
