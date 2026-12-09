//! Bound the review to saved versions inside the selected project. Keep the
//! exact text behind every finding so a later edit cannot move its citation.
use super::*;
use cap_std::fs::Dir;
use std::io;
use std::ops::Range;
use winc_editor::git::{Change as GitChange, Git, VersionContent, find_root};

const FILE_BYTES: usize = 256 << 10;
const PATCH_BYTES: usize = 48 << 10;

pub(super) struct Excerpt {
    pub path: String,
    pub version: String,
    pub added: bool,
    /// One-based source positions. The text includes surrounding context.
    pub start: usize,
    pub first: usize,
    pub last: usize,
    pub text: String,
}

pub(super) fn version_label(version: &str) -> &str {
    match version {
        "working" => t!("agent-review-working"),
        "index" => t!("agent-review-index"),
        oid if oid.len() >= 12 && oid.bytes().all(|b| b.is_ascii_hexdigit()) => &oid[..12],
        other => other,
    }
}

impl Excerpt {
    fn json(&self) -> Json {
        Json::object([
            ("path", string(&self.path)),
            ("version", string(&self.version)),
            ("side", string(if self.added { "+" } else { "-" })),
            ("start", number(self.start)),
            ("first", number(self.first)),
            ("last", number(self.last)),
            ("text", string(&self.text)),
        ])
    }

    fn decode(j: &Json) -> Option<Self> {
        let path = j.get("path")?.as_str()?;
        files::relative(path).ok()?;
        let start = index(j, "start")?;
        let first = index(j, "first")?;
        let last = index(j, "last")?;
        let text = j.get("text")?.as_str()?;
        if first < start || last < first || last - start >= text.split('\n').count() {
            return None;
        }
        Some(Self {
            path: path.into(),
            version: j.get("version")?.as_str()?.into(),
            added: match j.get("side")?.as_str()? {
                "+" => true,
                "-" => false,
                _ => return None,
            },
            start,
            first,
            last,
            text: text.into(),
        })
    }
}

#[derive(Default)]
pub(super) struct Evidence {
    pub excerpts: Vec<Excerpt>,
    pub partial: bool,
    pub omitted_paths: Vec<String>,
}

impl Evidence {
    pub fn json(&self) -> Json {
        Json::object([
            (
                "excerpts",
                Json::Array(self.excerpts.iter().map(Excerpt::json).collect()),
            ),
            ("partial", Json::Bool(self.partial)),
            (
                "omittedPaths",
                Json::Array(self.omitted_paths.iter().map(|p| string(p)).collect()),
            ),
        ])
    }

    pub fn decode(text: &str) -> Option<Self> {
        let j = Json::parse(text)?;
        Some(Self {
            excerpts: j
                .get("excerpts")?
                .as_array()?
                .iter()
                .map(Excerpt::decode)
                .collect::<Option<_>>()?,
            partial: j.get("partial")?.as_bool()?,
            omitted_paths: j
                .get("omittedPaths")
                .and_then(Json::as_array)
                .unwrap_or_default()
                .iter()
                .map(|p| p.as_str().map(str::to_owned))
                .collect::<Option<_>>()?,
        })
    }

    pub fn preview(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        for e in &self.excerpts {
            let _ = writeln!(
                out,
                "@@ {}:{}–{} · {} @@",
                e.path,
                e.first,
                e.last,
                version_label(&e.version)
            );
            for (i, text) in e.text.split('\n').enumerate() {
                let line = e.start + i;
                let prefix = if (e.first..=e.last).contains(&line) {
                    if e.added { '+' } else { '-' }
                } else {
                    ' '
                };
                let _ = writeln!(out, "{prefix}{line:>4}  {text}");
            }
        }
        out
    }
}

struct Capture<'a> {
    project: &'a Path,
    repo: PathBuf,
    dir: Dir,
    git: &'a Git,
    cancel: &'a Cancel,
    evidence: Evidence,
    comparisons: usize,
    bytes: usize,
}

impl Capture<'_> {
    fn omit(&mut self, path: &Path) {
        self.evidence.partial = true;
        let paths = &mut self.evidence.omitted_paths;
        if let Some(name) = path.strip_prefix(self.project).ok().and_then(Path::to_str)
            && paths.len() < 12
            && paths.iter().map(String::len).sum::<usize>() + name.len() <= 2048
            && !paths.iter().any(|p| p == name)
        {
            paths.push(name.to_owned());
        }
    }

    fn content(&self, version: &str, path: Option<&Path>) -> Result<VersionContent, String> {
        let Some(path) = path else {
            return Ok(VersionContent::Absent);
        };
        if version != "working" {
            let rev = if version == "index" { "" } else { version };
            return Ok(self
                .git
                .contents_at(&self.repo, &[(rev, path)], FILE_BYTES as u64, self.cancel)?
                .pop()
                .unwrap_or_default());
        }
        let relative = path.strip_prefix(self.project).map_err(|e| e.to_string())?;
        let meta = match self.dir.symlink_metadata(relative) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(VersionContent::Absent),
            Err(e) => return Err(e.to_string()),
        };
        if !meta.is_file() || meta.len() > FILE_BYTES as u64 {
            return Ok(VersionContent::TooLarge(meta.len()));
        }
        files::read_limited(&self.dir, relative, FILE_BYTES)
            .map(VersionContent::Bytes)
            .map_err(|e| e.to_string())
    }

    fn compare(
        &mut self,
        old: Option<&Path>,
        before: &str,
        new: Option<&Path>,
        after: &str,
    ) -> Result<(), String> {
        let old = old.filter(|p| p.starts_with(self.project));
        let new = new.filter(|p| p.starts_with(self.project));
        let Some(path) = new.or(old) else {
            return Ok(());
        };
        if self.cancel.is_cancelled() {
            return Err(t!("agent-turn-interrupted").into());
        }
        if self.comparisons >= 64 || self.bytes >= PATCH_BYTES {
            self.omit(path);
            return Ok(());
        }
        self.comparisons += 1;
        let text = |content| match content {
            VersionContent::Absent => Some(String::new()),
            VersionContent::Bytes(b) => files::decode(&b).ok().map(|(t, _)| t),
            VersionContent::TooLarge(_) => None,
        };
        let (Some(a), Some(b)) = (
            text(self.content(before, old)?),
            text(self.content(after, new)?),
        ) else {
            self.omit(path);
            return Ok(());
        };
        let hunks = winc_core::diff::line_hunks(&a, &b);
        // Mode-only changes, identical renames and empty new files have no lines to cite.
        if hunks.is_empty() {
            self.omit(path);
        }
        let old_lines = winc_core::diff::lines(&a);
        let new_lines = winc_core::diff::lines(&b);
        for h in hunks {
            if let Some(p) = old {
                self.excerpt(p, before, false, &old_lines, h.old);
            }
            if let Some(p) = new {
                self.excerpt(p, after, true, &new_lines, h.new);
            }
        }
        Ok(())
    }

    fn excerpt(
        &mut self,
        path: &Path,
        version: &str,
        added: bool,
        lines: &[&str],
        range: Range<usize>,
    ) {
        if range.is_empty() {
            return;
        }
        let Some(name) = path.strip_prefix(self.project).ok().and_then(Path::to_str) else {
            self.evidence.partial = true;
            return;
        };
        for first in range.clone().step_by(128) {
            let start = first.saturating_sub(3);
            let last = range.end.min(first + 128);
            let end = lines.len().min(last + 3);
            let excerpt = Excerpt {
                path: name.into(),
                version: version.into(),
                added,
                start: start + 1,
                first: first + 1,
                last,
                text: lines[start..end]
                    .iter()
                    .map(|l| l.trim_end_matches(['\r', '\n']))
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            let size = excerpt.json().compact().len() + 1;
            if self.bytes + size > PATCH_BYTES {
                self.omit(path);
                return;
            }
            self.bytes += size;
            self.evidence.excerpts.push(excerpt);
        }
    }

    fn working(&mut self) -> Result<(), String> {
        let status = self.git.status(&self.repo, self.cancel)?;
        self.evidence.partial = status.truncated;
        for entry in &status.entries {
            let path = entry.path.as_path();
            if entry.conflicted() {
                if path.starts_with(self.project) {
                    self.omit(path);
                }
                continue;
            }
            if let Some(change) = entry.staged {
                let old = status.oid.as_ref().and_then(|_| {
                    (change != GitChange::Added).then_some(entry.from.as_deref().unwrap_or(path))
                });
                self.compare(
                    old,
                    status.oid.as_deref().unwrap_or("HEAD"),
                    (change != GitChange::Deleted).then_some(path),
                    "index",
                )?;
            }
            if let Some(change) = entry.unstaged {
                let old = (!entry.untracked())
                    .then_some(entry.unstaged_from().map_or(path, PathBuf::as_path));
                self.compare(
                    old,
                    "index",
                    (change != GitChange::Deleted).then_some(path),
                    "working",
                )?;
            }
        }
        Ok(())
    }
}

pub(super) fn capture(
    project: &Path,
    target: &Target,
    git: &Git,
    cancel: &Cancel,
) -> Result<Evidence, String> {
    let repo = find_root(project).ok_or_else(|| t!("agent-worktree-needs-git").to_owned())?;
    git.inspect(&repo)?;
    let mut capture = Capture {
        project,
        repo,
        git,
        cancel,
        dir: Dir::open_ambient_dir(project, cap_std::ambient_authority())
            .map_err(|e| e.to_string())?,
        evidence: Evidence::default(),
        bytes: 0,
        comparisons: 0,
    };
    let repo = &capture.repo;
    let (base, tip) = match target {
        Target::Uncommitted | Target::Custom(_) => {
            capture.working()?;
            return Ok(capture.evidence);
        }
        Target::Branch(name) => {
            let tip = git.resolve_revision(repo, "HEAD", cancel)?;
            let requested = git.resolve_revision(repo, name, cancel)?;
            (Some(git.merge_base(repo, &requested, &tip, cancel)?), tip)
        }
        Target::Commit(name) => {
            let tip = git.resolve_revision(repo, name, cancel)?;
            (
                git.resolve_revision(repo, &format!("{tip}^1"), cancel).ok(),
                tip,
            )
        }
    };
    for file in git.commit_files(repo, base.as_deref(), &tip, cancel)? {
        let old = base.as_ref().and_then(|_| {
            (file.change != GitChange::Added).then_some(file.from.as_deref().unwrap_or(&file.path))
        });
        let new = (file.change != GitChange::Deleted).then_some(file.path.as_path());
        capture.compare(old, base.as_deref().unwrap_or("HEAD"), new, &tip)?;
    }
    Ok(capture.evidence)
}
