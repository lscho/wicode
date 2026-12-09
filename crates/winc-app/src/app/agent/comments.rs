//! Line comments attach the reviewed version to the next prompt in the same chat.
use super::*;
use std::fmt::Write as _;
use winc_editor::diff_view::{DiffView, LEFT, RIGHT};

const MAX_COMMENTS: usize = 12;
const MAX_NOTE: usize = 1024;
const MAX_LINE: usize = 240;
pub(super) const FEEDBACK_START: &str = "\n\n<!-- Winc diff comments -->\n";

#[cfg(test)]
mod tests;

/// The exact lines the user saw when they opened the comment editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffCommentAnchor {
    path: String,
    before: bool,
    version: String,
    line: usize,
    first: usize,
    excerpt: String,
}

impl DiffCommentAnchor {
    pub(in crate::app) fn capture(
        view: &DiffView,
        root: &Path,
        side: usize,
        line: usize,
    ) -> Option<Self> {
        let column = view.side(side);
        let path = column
            .blame
            .as_ref()
            .map(|source| source.path.as_path())
            .or(column.path.as_deref())
            .or_else(|| view.file_path())?;
        let relative = path.strip_prefix(root).ok()?.to_str()?;
        let path = files::relative(relative).ok()?.to_str()?.to_owned();
        if column.missing || column.text.len_chars() == 0 || line >= column.text.len_lines() {
            return None;
        }
        Some(Self::from_excerpt(
            path,
            side == LEFT,
            &column.title,
            line,
            column.text.len_lines(),
            |at| excerpt_line(column.text.line(at).chars()),
        ))
    }

    pub(super) fn turn_line(path: &str, before: bool, line: usize, lines: &[&str]) -> Option<Self> {
        let path = files::relative(path).ok()?.to_str()?.to_owned();
        let end = usize::from(
            lines
                .last()
                .is_some_and(|line| line.ends_with(['\r', '\n'])),
        );
        Some(Self::from_excerpt(
            path,
            before,
            side_label(before),
            line,
            lines.len() + end,
            |at| excerpt_line(lines.get(at).copied().unwrap_or_default().chars()),
        ))
    }

    fn from_excerpt(
        path: String,
        before: bool,
        version: &str,
        line: usize,
        count: usize,
        snippet: impl Fn(usize) -> String,
    ) -> Self {
        let first = line.saturating_sub(1);
        let last = (line + 2).min(count);
        Self {
            path,
            before,
            version: version.chars().take(120).collect(),
            line: line + 1,
            first: first + 1,
            excerpt: (first..last).map(snippet).collect::<Vec<_>>().join("\n"),
        }
    }

    pub(crate) fn label(&self) -> String {
        let side = side_label(self.before);
        let location = format!("{}:{} · {side}", self.path, self.line);
        if self.version.is_empty() || self.version == side {
            location
        } else {
            format!("{location} · {}", self.version)
        }
    }
}

fn side_label(before: bool) -> &'static str {
    if before {
        t!("agent-before")
    } else {
        t!("agent-after")
    }
}

fn excerpt_line(mut chars: impl Iterator<Item = char>) -> String {
    let mut snippet = chars.by_ref().take(MAX_LINE).collect::<String>();
    if chars.next().is_some() {
        snippet.push('…');
    }
    snippet.trim_end_matches(['\r', '\n']).to_owned()
}

#[derive(Debug, Clone)]
pub(super) struct DiffComment {
    anchor: DiffCommentAnchor,
    text: String,
}

impl DiffComment {
    fn encode(&self) -> Json {
        let at = &self.anchor;
        Json::object([
            ("path", Json::String(at.path.clone())),
            ("before", Json::Bool(at.before)),
            ("version", Json::String(at.version.clone())),
            ("line", Json::Number(at.line as f64)),
            ("first", Json::Number(at.first as f64)),
            ("excerpt", Json::String(at.excerpt.clone())),
            ("comment", Json::String(self.text.clone())),
        ])
    }

    fn decode(value: &Json) -> Option<Self> {
        let string = |field| value.get(field)?.as_str();
        let number = |field| {
            value
                .get(field)?
                .as_number()
                .filter(|n| n.fract() == 0.0 && (1.0..=u32::MAX as f64).contains(n))
                .map(|n| n as usize)
        };
        let path = string("path")?;
        files::relative(path).ok()?;
        let line = number("line")?;
        let first = number("first").filter(|first| *first <= line && line - *first <= 1)?;
        Some(Self {
            anchor: DiffCommentAnchor {
                path: path.to_owned(),
                before: value.get("before")?.as_bool()?,
                version: string("version")?.chars().take(120).collect(),
                line,
                first,
                excerpt: string("excerpt")?
                    .chars()
                    .take(3 * (MAX_LINE + 2))
                    .collect(),
            },
            text: string("comment")?.chars().take(MAX_NOTE).collect(),
        })
    }
}

impl AgentChat {
    pub(super) fn has_diff_comment(&self, anchor: &DiffCommentAnchor) -> bool {
        self.diff_comments
            .iter()
            .any(|comment| &comment.anchor == anchor)
    }

    pub(crate) fn diff_comment_count(&self) -> usize {
        self.diff_comments.len()
    }

    pub(super) fn saved_diff_comments(&self) -> Json {
        Json::Array(self.diff_comments.iter().map(DiffComment::encode).collect())
    }

    pub(super) fn load_diff_comments(&mut self, value: Option<&Json>) {
        self.diff_comments = value
            .and_then(Json::as_array)
            .unwrap_or_default()
            .iter()
            .filter_map(DiffComment::decode)
            .take(MAX_COMMENTS)
            .collect();
    }

    pub(super) fn diff_feedback(&self) -> String {
        if self.diff_comments.is_empty() {
            return String::new();
        }
        let mut out = format!(
            "{FEEDBACK_START}<details>\n<summary>{}</summary>\n\n{}\n",
            t!(
                "agent-diff-comments-attached",
                count = self.diff_comments.len()
            ),
            t!("agent-diff-comment-version-hint")
        );
        for comment in &self.diff_comments {
            let at = &comment.anchor;
            let version = review::plain(&at.label());
            let note = review::plain(&comment.text);
            let language = winc_syntax::detect(&at.path).id;
            let longest = at
                .excerpt
                .split(|c| c != '~')
                .map(str::len)
                .max()
                .unwrap_or(0);
            let fence = "~".repeat(3.max(longest + 1));
            let _ = write!(
                out,
                "\n**{version}**\n\n{note}\n\n{}\n\n{fence}{language}\n{}\n{fence}\n",
                t!("agent-diff-comment-excerpt", line = at.first),
                at.excerpt
            );
        }
        out.push_str("\n</details>");
        out
    }
}

impl App {
    pub(crate) fn diff_comment_lines(&self, view: &DiffView) -> [BTreeSet<usize>; 2] {
        let mut lines = [BTreeSet::new(), BTreeSet::new()];
        if let Some(root) = self.agent_root() {
            for comment in &self.agent.chat.diff_comments {
                let at = &comment.anchor;
                let side = if at.before { LEFT } else { RIGHT };
                let line = at.line - 1;
                if DiffCommentAnchor::capture(view, root, side, line).as_ref() == Some(at) {
                    lines[side].insert(line);
                }
            }
        }
        lines
    }

    pub(in crate::app) fn edit_agent_diff_comment(&mut self, anchor: DiffCommentAnchor) {
        self.sync_agent_project();
        let chat = &self.agent.chat;
        let previous = chat
            .diff_comments
            .iter()
            .find(|comment| comment.anchor == anchor);
        if previous.is_none() && chat.diff_comments.len() >= MAX_COMMENTS {
            self.notify(
                crate::app::NoticeKind::Warning,
                t!("agent-diff-comment-limit", count = MAX_COMMENTS),
            );
            return;
        }
        let mut input = TextField::default();
        if let Some(comment) = previous {
            input.set_text(&comment.text);
            input.set_caret(comment.text.len(), false);
        }
        let session = chat.session_id().to_owned();
        self.agent.menu = None;
        self.reveal_agent_chat();
        self.open_prompt(
            crate::app::PromptKind::AgentDiffComment {
                session,
                anchor: Box::new(anchor),
            },
            input,
        );
    }

    pub(in crate::app) fn save_agent_diff_comment(
        &mut self,
        session: &str,
        anchor: DiffCommentAnchor,
        text: &str,
    ) {
        let chat = &mut self.agent.chat;
        if chat.session_id() != session {
            return;
        }
        let text: String = text.trim().chars().take(MAX_NOTE).collect();
        if let Some(i) = chat
            .diff_comments
            .iter()
            .position(|comment| comment.anchor == anchor)
        {
            if text.is_empty() {
                chat.diff_comments.remove(i);
            } else {
                chat.diff_comments[i].text = text;
            }
        } else if !text.is_empty() && chat.diff_comments.len() < MAX_COMMENTS {
            chat.diff_comments.push(DiffComment { anchor, text });
        }
        if let Err(error) = self.write_agent_chat() {
            self.agent_store_error(error);
        }
        self.request_redraw();
    }

    pub(crate) fn diff_comment_choices(&self) -> Vec<String> {
        self.agent
            .chat
            .diff_comments
            .iter()
            .map(|comment| format!("{} · {}", comment.anchor.label(), comment.text))
            .collect()
    }

    pub(in crate::app) fn choose_agent_diff_comment(&mut self, index: usize) {
        if let Some(comment) = self.agent.chat.diff_comments.get(index) {
            self.edit_agent_diff_comment(comment.anchor.clone());
        }
    }
}
