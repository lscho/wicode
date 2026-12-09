//! Bind the Codex review notification to the diff Winc captured at dispatch.
use super::*;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(in crate::app::agent) struct Context {
    checkout: Option<String>,
    baseline: Option<Arc<Report>>,
    evidence_target: Option<Target>,
    git_path: Option<String>,
    evidence: Option<Evidence>,
    canonical_root: Option<PathBuf>,
}

impl Context {
    pub(in crate::app::agent) fn from_chat(
        chat: &AgentChat,
        target: &Target,
        git_path: Option<String>,
        against: Option<&str>,
    ) -> Self {
        let checkout = checkout(chat);
        let baseline = baseline(chat, target, against);
        let selected = against.and_then(|id| {
            chat.messages.iter().find_map(|row| match &row.role {
                Role::Review(report)
                    if report.id == id && report.is_native() && report.checkout == checkout =>
                {
                    Some(report.evidence_target.as_ref().unwrap_or(&report.target))
                }
                _ => None,
            })
        });
        let evidence_target = selected
            .or_else(|| baseline.as_ref()?.evidence_target.as_ref())
            .filter(|original| *original != target)
            .cloned();
        Self {
            checkout: Some(checkout.into()),
            baseline,
            evidence_target,
            git_path,
            ..Default::default()
        }
    }

    pub(in crate::app::agent) fn capture(
        &mut self,
        root: &Path,
        target: &Target,
        shell: &Shell,
        cancel: &Cancel,
    ) {
        if winc_backend::is_remote(root) || cancel.is_cancelled() {
            return;
        }
        self.canonical_root = std::fs::canonicalize(root).ok();
        let target = self.evidence_target.as_ref().unwrap_or(target);
        self.evidence = Git::find_with(shell, self.git_path.as_deref())
            .ok()
            .and_then(|git| evidence::capture(root, target, &git, cancel).ok());
    }

    pub(in crate::app::agent) fn output(&self) -> String {
        self.evidence
            .as_ref()
            .map_or_else(String::new, |patch| patch.json().compact())
    }

    pub(in crate::app::agent) fn report(
        &self,
        id: String,
        target: &Target,
        root: &Path,
        response: &str,
    ) -> Report {
        let response = response.trim();
        let raw = truncate(response);
        let (overview, comments) = rendered_comments(&raw).unwrap_or((&raw, Vec::new()));
        let incomplete = comments.len() > MAX_FINDINGS;
        let native_root = winc_backend::native_lossy(root);
        let evidence = self.evidence.as_ref();
        let findings: Vec<_> = comments
            .into_iter()
            .take(MAX_FINDINGS)
            .map(|comment| {
                let root = Path::new(native_root.as_ref());
                let path = Path::new(comment.path);
                let relative = path
                    .strip_prefix(root)
                    .ok()
                    .or_else(|| path.strip_prefix(self.canonical_root.as_ref()?).ok());
                let relative = relative
                    .and_then(Path::to_str)
                    .and_then(|name| files::relative(name).ok());
                let (excerpt, version, source_line) = relative
                    .as_deref()
                    .and_then(|path| cited_excerpt(evidence?, path, comment.first, comment.last))
                    .map_or_else(
                        || (None, String::new(), String::new()),
                        |(i, e, line)| {
                            (
                                Some(i),
                                e.version.clone(),
                                line.trim().chars().take(240).collect(),
                            )
                        },
                    );
                let (priority, title) = priority(comment.title);
                Finding {
                    title: title.into(),
                    priority: priority.into(),
                    body: comment.body,
                    path: relative
                        .as_deref()
                        .and_then(Path::to_str)
                        .unwrap_or(comment.path)
                        .into(),
                    version,
                    added: true,
                    excerpt,
                    line: comment.first,
                    end_line: Some(comment.last),
                    source_line,
                    previous: None,
                    addressed: false,
                    note: String::new(),
                }
            })
            .collect();
        let mut report = Report {
            id,
            target: target.clone(),
            checkout: self.checkout.as_deref().unwrap_or("local").into(),
            codex_overview: Some(overview.into()),
            evidence_target: self.evidence_target.clone(),
            compared: self.baseline.is_some(),
            comparison: Vec::new(),
            partial: incomplete || findings.iter().any(|f| f.excerpt.is_none()),
            has_changes: evidence.is_some_and(|e| !e.excerpts.is_empty()),
            omitted_paths: Vec::new(),
            findings,
        };
        if let Some(baseline) = &self.baseline {
            report.match_findings(baseline);
        }
        report
    }
}

struct Comment<'a> {
    title: &'a str,
    path: &'a str,
    first: usize,
    last: usize,
    body: String,
}

fn priority(title: &str) -> (&str, &str) {
    if matches!(
        title.as_bytes().get(..4),
        Some([b'[', b'P', b'0'..=b'3', b']'])
    ) && !title[4..].trim().is_empty()
    {
        (&title[1..3], title[4..].trim())
    } else {
        ("", title)
    }
}

fn heading(row: &str) -> Option<(&str, &str, usize, usize)> {
    let row = row.strip_prefix("- ")?;
    row.match_indices(" — ").find_map(|(at, separator)| {
        let title = row[..at].trim();
        let (path, range) = row[at + separator.len()..].rsplit_once(':')?;
        if title.is_empty() || !(path.starts_with('/') || Path::new(path).is_absolute()) {
            return None;
        }
        let (first, last) = range.split_once('-').unwrap_or((range, range));
        let first = first.parse::<std::num::NonZeroU32>().ok()?.get() as usize;
        let last = last.parse::<std::num::NonZeroU32>().ok()?.get() as usize;
        (last >= first).then_some((title, path, first, last))
    })
}

fn rendered_comments(text: &str) -> Option<(&str, Vec<Comment<'_>>)> {
    // The v2 notification carries the runtime's rendered review. Unknown
    // formats remain readable as ordinary Markdown.
    let markers = ["Review comment:\n", "Full review comments:\n"];
    let (at, marker) = markers
        .into_iter()
        .filter_map(|marker| {
            text.rmatch_indices(marker)
                .find(|(at, _)| *at == 0 || text[..*at].ends_with("\n\n"))
        })
        .max_by_key(|(at, _)| *at)?;
    let mut rows = text[at + marker.len()..].lines().peekable();
    let mut comments = Vec::new();
    while let Some(row) = rows.next() {
        if row.trim().is_empty() {
            continue;
        }
        let (title, path, first, last) = heading(row)?;
        let mut body = String::new();
        while let Some(line) = rows.peek().and_then(|line| line.strip_prefix("  ")) {
            body.push_str(line);
            body.push('\n');
            rows.next();
        }
        comments.push(Comment {
            title,
            path,
            first,
            last,
            body,
        });
    }
    (!comments.is_empty()).then_some((text[..at].trim_end(), comments))
}

fn cited_excerpt<'a>(
    evidence: &'a Evidence,
    path: &Path,
    start: usize,
    end: usize,
) -> Option<(usize, &'a evidence::Excerpt, &'a str)> {
    let mut candidates = evidence.excerpts.iter().enumerate().filter_map(|(i, e)| {
        if !e.added || Path::new(&e.path) != path || start > e.last || end < e.first {
            return None;
        }
        let line = e.text.split('\n').nth(start.checked_sub(e.start)?)?;
        Some((i + 1, e, line))
    });
    let first = candidates.next()?;
    // A citation without a version is ambiguous if the index and working
    // tree both provide different source at that location.
    candidates
        .all(|(_, e, _)| e.version == first.1.version)
        .then_some(first)
}
