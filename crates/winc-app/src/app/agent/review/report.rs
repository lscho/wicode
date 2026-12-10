//! Findings, their comparison with a previous review, and local annotations.
use super::{evidence::version_label, *};

const MAX_FINDINGS: usize = 32;
const MAX_NOTE: usize = 1200;
const MAX_SUPPORT: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Report {
    pub(super) id: String,
    pub(super) target: Target,
    pub(super) checkout: String,
    pub(super) findings: Vec<Finding>,
    sources: sources::Saved,
    comparison: Vec<Compared>,
    compared: bool,
    partial: bool,
    has_changes: bool,
    omitted_paths: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Finding {
    priority: String,
    title: String,
    body: String,
    path: String,
    version: String,
    added: bool,
    excerpt: Option<usize>,
    line: usize,
    end_line: Option<usize>,
    source_line: String,
    supporting: Vec<Supporting>,
    previous: Option<usize>,
    addressed: bool,
    note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Supporting {
    read: usize,
    line: usize,
}

impl Supporting {
    fn decode(item: &Json) -> Option<Self> {
        Some(Self {
            read: index(item, "read")?,
            line: index(item, "line")?,
        })
    }

    fn encode(self) -> Json {
        Json::object([("read", number(self.read)), ("line", number(self.line))])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Compared {
    title: String,
    path: String,
    state: Outcome,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    Remains,
    Confirmed {
        excerpt: usize,
        line: usize,
        reason: String,
    },
    Unverified,
}

#[derive(Clone, Copy)]
pub(super) enum Control {
    Toggle(usize),
    Note(usize),
    Recheck(usize),
    Rerun,
}

impl Control {
    pub(super) fn parse(url: &str) -> Option<(&str, Self)> {
        let (id, command) = url.strip_prefix("winc-review-action:")?.split_once('/')?;
        let control = match command {
            "rerun" => Self::Rerun,
            other => {
                let (verb, number) = other.split_once('/')?;
                let index = number.parse::<usize>().ok()?.checked_sub(1)?;
                match verb {
                    "toggle" => Self::Toggle(index),
                    "note" => Self::Note(index),
                    "recheck" => Self::Recheck(index),
                    _ => return None,
                }
            }
        };
        Some((id, control))
    }
}

fn field<'a>(item: &'a Json, key: &str, max: usize) -> Option<&'a str> {
    let text = item.get(key)?.as_str()?.trim();
    (!text.is_empty() && text.len() <= max).then_some(text)
}

fn excerpt_line(evidence: &Evidence, excerpt: usize, line: usize) -> Option<&evidence::Excerpt> {
    let e = evidence.excerpts.get(excerpt.checked_sub(1)?)?;
    (e.first..=e.last).contains(&line).then_some(e)
}

fn same_layer(past: &Finding, path: &str, version: &str, added: bool) -> bool {
    past.path == path
        && past.added == added
        && (past.version == version
            || !(matches!(past.version.as_str(), "index" | "working")
                || matches!(version, "index" | "working")))
}

impl Finding {
    fn label(&self) -> String {
        let mut label = format!("{}:{}", self.path, self.line);
        if let Some(end) = self.end_line.filter(|end| *end > self.line) {
            let _ = write!(label, "–{end}");
        }
        label
    }

    fn from_model(item: &Json, evidence: &Evidence, sources: &sources::Saved) -> Option<Self> {
        let priority = field(item, "priority", 2)?;
        if !matches!(priority, "P0" | "P1" | "P2" | "P3") {
            return None;
        }
        let excerpt = index(item, "excerpt")?;
        let line = index(item, "line")?;
        let e = excerpt_line(evidence, excerpt, line)?;
        let supporting = item
            .get("supporting")
            .and_then(Json::as_array)
            .unwrap_or_default()
            .iter()
            .take(MAX_SUPPORT)
            .map(|item| {
                let citation = Supporting::decode(item)?;
                let source = sources.get(&citation.read)?;
                (source.first..=source.last)
                    .contains(&citation.line)
                    .then_some(citation)
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            priority: priority.into(),
            title: field(item, "title", 512)?.into(),
            body: field(item, "body", 4096)?.into(),
            path: e.path.clone(),
            version: e.version.clone(),
            added: e.added,
            excerpt: Some(excerpt),
            line,
            end_line: None,
            source_line: e
                .text
                .split('\n')
                .nth(line - e.start)?
                .trim()
                .chars()
                .take(240)
                .collect(),
            supporting,
            previous: index(item, "previous").and_then(|i| i.checked_sub(1)),
            addressed: false,
            note: String::new(),
        })
    }

    fn diagnostic(&self) -> [(&'static str, Json); 7] {
        [
            ("priority", string(&self.priority)),
            ("title", string(&self.title)),
            ("body", string(&self.body)),
            ("path", string(&self.path)),
            ("version", string(&self.version)),
            ("line", number(self.line)),
            ("side", string(if self.added { "+" } else { "-" })),
        ]
    }

    fn encode(&self) -> Json {
        Json::object(
            self.diagnostic().into_iter().chain([
                ("excerpt", self.excerpt.map_or(Json::Null, number)),
                ("endLine", self.end_line.map_or(Json::Null, number)),
                ("sourceLine", string(&self.source_line)),
                (
                    "supporting",
                    Json::Array(
                        self.supporting
                            .iter()
                            .map(|citation| citation.encode())
                            .collect(),
                    ),
                ),
                (
                    "previous",
                    self.previous.map_or(Json::Null, |i| number(i + 1)),
                ),
            ]),
        )
    }

    fn decode(item: &Json) -> Option<Self> {
        let get = |key| item.get(key)?.as_str();
        Some(Self {
            priority: get("priority")?.into(),
            title: get("title")?.into(),
            body: get("body")?.into(),
            path: get("path")?.into(),
            version: get("version")?.into(),
            added: get("side")? == "+",
            excerpt: index(item, "excerpt"),
            line: index(item, "line")?,
            end_line: index(item, "endLine"),
            source_line: get("sourceLine")?.into(),
            supporting: item
                .get("supporting")
                .and_then(Json::as_array)
                .unwrap_or_default()
                .iter()
                .take(MAX_SUPPORT)
                .map(Supporting::decode)
                .collect::<Option<_>>()?,
            previous: index(item, "previous").map(|i| i - 1),
            addressed: false,
            note: String::new(),
        })
    }
}

impl Compared {
    fn encode(&self) -> Json {
        let (status, excerpt, line, reason) = match &self.state {
            Outcome::Remains => ("remains", Json::Null, Json::Null, ""),
            Outcome::Unverified => ("unverified", Json::Null, Json::Null, ""),
            Outcome::Confirmed {
                excerpt,
                line,
                reason,
            } => (
                "confirmed",
                number(*excerpt),
                number(*line),
                reason.as_str(),
            ),
        };
        Json::object([
            ("title", string(&self.title)),
            ("path", string(&self.path)),
            ("status", string(status)),
            ("excerpt", excerpt),
            ("line", line),
            ("reason", string(reason)),
        ])
    }

    fn decode(item: &Json) -> Option<Self> {
        let get = |key| item.get(key)?.as_str();
        Some(Self {
            title: get("title")?.into(),
            path: get("path")?.into(),
            state: match get("status")? {
                "remains" => Outcome::Remains,
                "unverified" => Outcome::Unverified,
                "confirmed" => Outcome::Confirmed {
                    excerpt: index(item, "excerpt")?,
                    line: index(item, "line")?,
                    reason: get("reason")?.into(),
                },
                _ => return None,
            },
        })
    }
}

impl Report {
    pub(super) fn parse(
        reply: &str,
        id: String,
        target: Target,
        checkout: String,
        evidence: &Evidence,
        sources: &sources::Saved,
        baseline: Option<&Self>,
    ) -> Result<Self, String> {
        let invalid = || t!("agent-review-invalid-reply").to_owned();
        let raw = ai::without_thinking(reply).trim();
        let raw = raw
            .strip_prefix("```json")
            .or_else(|| raw.strip_prefix("```"))
            .and_then(|r| r.trim().strip_suffix("```"))
            .unwrap_or(raw)
            .trim();
        let data = Json::parse(raw).ok_or_else(invalid)?;
        let items = data
            .get("findings")
            .and_then(Json::as_array)
            .ok_or_else(invalid)?;
        let mut findings = items
            .iter()
            .take(MAX_FINDINGS)
            .map(|item| Finding::from_model(item, evidence, sources).ok_or_else(invalid))
            .collect::<Result<Vec<_>, _>>()?;
        findings.sort_by(|a, b| a.priority.cmp(&b.priority));
        let sources = findings
            .iter()
            .flat_map(|f| &f.supporting)
            .map(|citation| (citation.read, sources[&citation.read].clone()))
            .collect();
        let mut result = Self {
            id,
            target,
            checkout,
            findings,
            sources,
            comparison: Vec::new(),
            compared: baseline.is_some(),
            partial: evidence.partial || items.len() > MAX_FINDINGS,
            has_changes: !evidence.excerpts.is_empty(),
            omitted_paths: evidence.omitted_paths.clone(),
        };
        if let Some(prior) = baseline {
            result.match_findings(prior);
            result.check_resolutions(prior, &data, evidence);
        }
        Ok(result)
    }

    fn match_findings(&mut self, baseline: &Self) {
        let previous = &baseline.findings;
        self.comparison = previous
            .iter()
            .map(|f| Compared {
                title: f.title.clone(),
                path: f.path.clone(),
                state: Outcome::Unverified,
            })
            .collect();
        let norm = |s: &str| {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        };
        for finding in &mut self.findings {
            let compatible = |i: usize| {
                previous.get(i).is_some_and(|old| {
                    same_layer(old, &finding.path, &finding.version, finding.added)
                        && self.comparison[i].state == Outcome::Unverified
                })
            };
            // An explicit model reference can preserve the match when the title
            // changes. A unique title on the same side also works without it.
            finding.previous = finding.previous.filter(|&i| compatible(i)).or_else(|| {
                let mut matches = (0..previous.len())
                    .filter(|&i| compatible(i) && norm(&finding.title) == norm(&previous[i].title));
                let first = matches.next()?;
                matches.next().is_none().then_some(first)
            });
            if let Some(i) = finding.previous {
                self.comparison[i].state = Outcome::Remains;
            }
        }
    }

    fn check_resolutions(&mut self, baseline: &Self, data: &Json, evidence: &Evidence) {
        for resolution in data
            .get("resolved")
            .and_then(Json::as_array)
            .unwrap_or_default()
        {
            let Some(i) = index(resolution, "previous").map(|i| i - 1) else {
                continue;
            };
            let Some(old) = baseline
                .findings
                .get(i)
                .filter(|_| self.comparison[i].state == Outcome::Unverified)
            else {
                continue;
            };
            let Some(excerpt) = index(resolution, "excerpt") else {
                continue;
            };
            let Some(line) = index(resolution, "line") else {
                continue;
            };
            let Some(e) = excerpt_line(evidence, excerpt, line) else {
                continue;
            };
            let Some(reason) = field(resolution, "reason", 2048) else {
                continue;
            };
            let same_version_layer = if old.added {
                same_layer(old, &e.path, &e.version, e.added)
            } else {
                old.path == e.path
            };
            let changed_line = e.text.split('\n').nth(line - e.start).is_some_and(|code| {
                code.trim().chars().take(240).collect::<String>() != old.source_line
            });
            if e.added && same_version_layer && changed_line {
                self.comparison[i].state = Outcome::Confirmed {
                    excerpt,
                    line,
                    reason: reason.into(),
                };
            }
        }
    }

    pub(super) fn previous_findings(&self) -> Json {
        Json::Array(
            self.findings
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    Json::object([
                        ("id", number(i + 1)),
                        ("priority", string(&f.priority)),
                        ("path", string(&f.path)),
                        ("line", number(f.line)),
                        ("version", string(&f.version)),
                        ("side", string(if f.added { "+" } else { "-" })),
                        ("title", Json::String(f.title.chars().take(120).collect())),
                        ("body", Json::String(f.body.chars().take(320).collect())),
                        ("sourceLine", string(&f.source_line)),
                    ])
                })
                .collect(),
        )
    }

    pub(in crate::app) fn encode(&self) -> Json {
        Json::object([
            ("id", string(&self.id)),
            ("checkout", string(&self.checkout)),
            ("target", self.target.wire()),
            (
                "findings",
                Json::Array(self.findings.iter().map(Finding::encode).collect()),
            ),
            ("sources", sources::encode(&self.sources)),
            ("partial", Json::Bool(self.partial)),
            ("hasChanges", Json::Bool(self.has_changes)),
            (
                "omittedPaths",
                Json::Array(self.omitted_paths.iter().map(|p| string(p)).collect()),
            ),
            (
                "comparison",
                if self.compared {
                    Json::Array(self.comparison.iter().map(Compared::encode).collect())
                } else {
                    Json::Null
                },
            ),
        ])
    }

    pub(in crate::app) fn cli_data(&self) -> Json {
        let fields = [
            ("target", self.target.wire()),
            ("partial", Json::Bool(self.partial)),
            (
                "omittedPaths",
                Json::Array(self.omitted_paths.iter().map(|p| string(p)).collect()),
            ),
            (
                "findings",
                Json::Array(
                    self.findings
                        .iter()
                        .map(|f| {
                            let range = f.end_line.map(|end| ("endLine", number(end)));
                            let supporting = f
                                .supporting
                                .iter()
                                .filter_map(|citation| {
                                    let source = self.sources.get(&citation.read)?;
                                    Some(Json::object([
                                        ("path", string(&source.path)),
                                        ("version", string(&source.version)),
                                        ("line", number(citation.line)),
                                    ]))
                                })
                                .collect::<Vec<_>>();
                            let related = (!supporting.is_empty())
                                .then_some(("supporting", Json::Array(supporting)));
                            Json::object(f.diagnostic().into_iter().chain(range).chain(related))
                        })
                        .collect(),
                ),
            ),
        ];
        Json::object(fields)
    }

    pub(in crate::app) fn decode(data: &Json) -> Option<Self> {
        let comparison = data.get("comparison")?.as_array();
        Some(Self {
            id: data.get("id")?.as_str()?.into(),
            checkout: data.get("checkout")?.as_str()?.into(),
            target: Target::decode(data.get("target")?)?,
            findings: data
                .get("findings")?
                .as_array()?
                .iter()
                .map(Finding::decode)
                .collect::<Option<_>>()?,
            sources: match data.get("sources") {
                Some(sources) => sources::decode(sources)?,
                None => sources::Saved::new(),
            },
            compared: comparison.is_some(),
            comparison: comparison
                .unwrap_or_default()
                .iter()
                .map(Compared::decode)
                .collect::<Option<_>>()?,
            partial: data.get("partial")?.as_bool()?,
            has_changes: data.get("hasChanges")?.as_bool()?,
            omitted_paths: data
                .get("omittedPaths")?
                .as_array()?
                .iter()
                .map(|p| Some(p.as_str()?.to_owned()))
                .collect::<Option<_>>()?,
        })
    }

    pub(in crate::app) fn annotations(&self) -> Option<(&str, Json)> {
        let values: Vec<_> = self
            .findings
            .iter()
            .enumerate()
            .filter(|(_, f)| f.addressed || !f.note.is_empty())
            .map(|(i, f)| {
                Json::object([
                    ("finding", number(i + 1)),
                    ("addressed", Json::Bool(f.addressed)),
                    ("note", string(&f.note)),
                ])
            })
            .collect();
        (!values.is_empty()).then_some((self.id.as_str(), Json::Array(values)))
    }

    pub(in crate::app) fn load_annotations(&mut self, data: &Json) {
        for item in data.as_array().unwrap_or_default() {
            if let Some(i) = index(item, "finding")
                && let Some(finding) = self.findings.get_mut(i - 1)
            {
                finding.addressed = item
                    .get("addressed")
                    .and_then(Json::as_bool)
                    .unwrap_or(false);
                finding.note = item
                    .get("note")
                    .and_then(Json::as_str)
                    .unwrap_or("")
                    .chars()
                    .take(MAX_NOTE)
                    .collect();
            }
        }
    }

    fn location(&self, label: &str, excerpt: usize, line: usize, links: bool) -> String {
        if links {
            format!("[{label}](winc-review:{}/{excerpt}/{line})", self.id)
        } else {
            label.to_owned()
        }
    }

    pub(crate) fn text(&self, history: bool) -> String {
        let mut out = String::new();
        if self.compared {
            let count = |check: fn(&Outcome) -> bool| {
                self.comparison.iter().filter(|c| check(&c.state)).count()
            };
            let new = self
                .findings
                .iter()
                .filter(|f| f.previous.is_none())
                .count();
            let remains = count(|s| *s == Outcome::Remains);
            let confirmed = count(|s| matches!(s, Outcome::Confirmed { .. }));
            let unverified = count(|s| *s == Outcome::Unverified);
            let counts = [
                (new, t!("agent-review-new")),
                (remains, t!("agent-review-remains")),
                (confirmed, t!("agent-review-confirmed")),
                (unverified, t!("agent-review-unverified")),
            ]
            .into_iter()
            .filter(|(n, _)| *n != 0)
            .map(|(n, label)| format!("{label}\u{00a0}{n}"))
            .collect::<Vec<_>>()
            .join(" · ");
            if !counts.is_empty() {
                let _ = writeln!(out, "{}\n", t!("agent-review-comparison", counts = counts));
            }
        }
        if self.findings.is_empty() && self.comparison.is_empty() {
            let message = if self.has_changes {
                t!("agent-review-no-findings")
            } else if self.partial {
                ""
            } else {
                t!("agent-review-no-changes")
            };
            if !message.is_empty() {
                let _ = writeln!(out, "{message}\n");
            }
        }
        for (i, finding) in self.findings.iter().enumerate() {
            let status = if self.compared {
                if finding.previous.is_some() {
                    t!("agent-review-remains")
                } else {
                    t!("agent-review-new")
                }
            } else {
                ""
            };
            let headline = plain(&finding.title);
            let mut title = if finding.priority.is_empty() {
                format!("**{headline}**")
            } else {
                format!("**{} · {headline}**", finding.priority)
            };
            if !status.is_empty() {
                let _ = write!(title, " · {status}");
            }
            let label = plain(&finding.label());
            let location = match finding.excerpt {
                Some(excerpt) => self.location(&label, excerpt, finding.line, history),
                None => label,
            };
            let _ = write!(out, "{title}\n\n{location}");
            if !finding.version.is_empty() {
                let _ = write!(out, " · {}", version_label(&finding.version));
            }
            let _ = writeln!(out, "\n\n{}\n", finding.body);
            for citation in &finding.supporting {
                if let Some(source) = self.related_source(citation.read, citation.line) {
                    let label = plain(&format!("{}:{}", source.path, citation.line));
                    let link = if history {
                        format!(
                            "[{label}](winc-review:{}/related/{}/{})",
                            self.id, citation.read, citation.line
                        )
                    } else {
                        label
                    };
                    let _ = writeln!(
                        out,
                        "{} · {link} · {}\n",
                        t!("agent-review-related-source"),
                        version_label(&source.version)
                    );
                }
            }
            if history {
                let status = if finding.addressed {
                    let _ = write!(out, "{} · ", t!("agent-review-addressed"));
                    t!("cmd-undo")
                } else {
                    t!("agent-review-mark-addressed")
                };
                let note = if finding.note.is_empty() {
                    t!("agent-review-add-note")
                } else {
                    t!("agent-review-edit-note")
                };
                let i = i + 1;
                let _ = write!(
                    out,
                    "[{status}](winc-review-action:{}/toggle/{i}) · [{note}](winc-review-action:{}/note/{i})",
                    self.id, self.id
                );
                if finding.excerpt.is_some() {
                    let _ = write!(
                        out,
                        " · [{}](winc-review-action:{}/recheck/{i})",
                        t!("agent-review-recheck"),
                        self.id
                    );
                }
                out.push_str("\n\n");
                if !finding.note.is_empty() {
                    let _ = writeln!(out, "> {}\n", plain(&finding.note));
                }
            }
        }
        for c in &self.comparison {
            let title = plain(&c.title);
            let path = plain(&c.path);
            match &c.state {
                Outcome::Remains => {}
                Outcome::Unverified => {
                    let _ = writeln!(
                        out,
                        "- {} · {title} ({path})",
                        t!("agent-review-unverified")
                    );
                }
                Outcome::Confirmed {
                    excerpt,
                    line,
                    reason,
                } => {
                    let location =
                        self.location(&format!("{path}:{line}"), *excerpt, *line, history);
                    let _ = writeln!(
                        out,
                        "- {} · {title} · {location}\n  {}",
                        t!("agent-review-confirmed"),
                        plain(reason)
                    );
                }
            }
        }
        if self.partial {
            let label = t!("agent-review-partial");
            let _ = writeln!(out, "\n{label}");
            if !self.omitted_paths.is_empty() {
                let _ = writeln!(out, "\n{}", plain(&self.omitted_paths.join(" · ")));
            }
        }
        if history {
            let _ = writeln!(
                out,
                "\n[{}](winc-review-action:{}/rerun)",
                t!("agent-review-rerun"),
                self.id
            );
        }
        out.trim().to_owned()
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn related_source(&self, read: usize, line: usize) -> Option<&evidence::Excerpt> {
        let source = self.sources.get(&read)?;
        (source.first..=source.last)
            .contains(&line)
            .then_some(source)
    }

    pub(crate) fn has_control(&self, url: &str) -> bool {
        Control::parse(url).is_some_and(|(id, action)| {
            id == self.id
                && match action {
                    Control::Toggle(i) | Control::Note(i) => i < self.findings.len(),
                    Control::Recheck(i) => self
                        .findings
                        .get(i)
                        .is_some_and(|finding| finding.excerpt.is_some()),
                    Control::Rerun => true,
                }
        })
    }
}

impl App {
    pub(super) fn review_row(&self, id: &str) -> Option<(usize, &Report)> {
        self.agent
            .chat
            .messages
            .iter()
            .enumerate()
            .find_map(|(i, m)| match &m.role {
                Role::Review(report) if report.id == id => Some((i, report.as_ref())),
                _ => None,
            })
    }

    pub(in crate::app::agent) fn apply_review_control(&mut self, url: &str) {
        let Some((id, action)) = Control::parse(url) else {
            return;
        };
        let Some((row, report)) = self.review_row(id) else {
            return;
        };
        if matches!(action, Control::Rerun | Control::Recheck(_))
            && report.checkout != checkout(&self.agent.chat)
        {
            self.notify(
                crate::app::NoticeKind::Warning,
                t!("agent-review-checkout-changed").to_owned(),
            );
            return;
        }
        match action {
            Control::Rerun => {
                self.start_review_again(report.target.command(), id);
            }
            Control::Recheck(i) => {
                let Some(finding) = report.findings.get(i).filter(|f| f.excerpt.is_some()) else {
                    return;
                };
                let request = format!(
                    "/plan {}\n\n{}\n{}\n\n{}\n\n{}",
                    t!("agent-review-recheck-instructions"),
                    finding.label(),
                    finding.title,
                    finding.body,
                    finding.source_line,
                );
                self.start_agent_action(&request);
            }
            Control::Toggle(i) => {
                self.change_review_finding(row, i, |f| f.addressed = !f.addressed);
            }
            Control::Note(i) => {
                let Some(finding) = report.findings.get(i) else {
                    return;
                };
                let mut input = TextField::default();
                input.set_text(&finding.note);
                input.set_caret(finding.note.len(), false);
                self.open_prompt(
                    crate::app::PromptKind::AgentReviewNote {
                        session: self.agent.chat.session_id().to_owned(),
                        report: id.to_owned(),
                        finding: i,
                        detail: finding.label(),
                    },
                    input,
                );
            }
        }
    }

    fn change_review_finding(
        &mut self,
        row: usize,
        index: usize,
        change: impl FnOnce(&mut Finding),
    ) {
        let chat = &mut self.agent.chat;
        let Some(Message {
            role: Role::Review(report),
            ..
        }) = chat.messages.get_mut(row)
        else {
            return;
        };
        if let Some(finding) = Arc::make_mut(report).findings.get_mut(index) {
            change(finding);
            // An annotation can wrap, moving the rest of the report. Keep its
            // visible part and clear offsets into the old text.
            chat.layout.keep_header(row, chat.scroll, chat.scroll_max);
            chat.layout.content_changed(row);
            chat.layout.selection = None;
            self.save_agent_chat();
            self.request_redraw();
        }
    }

    pub(in crate::app) fn save_review_note(
        &mut self,
        session: &str,
        report: &str,
        finding: usize,
        text: &str,
    ) {
        if self.agent.chat.session_id() == session
            && let Some((row, _)) = self.review_row(report)
        {
            self.change_review_finding(row, finding, |f| {
                f.note = text.trim().chars().take(MAX_NOTE).collect()
            });
        }
    }
}
