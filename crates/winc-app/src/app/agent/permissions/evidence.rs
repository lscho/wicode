//! Bind the model's verdict to the command, script and dependency inputs checked
//! before review. Re-check them after UI journaling and workspace snapshotting.
use super::*;

#[derive(PartialEq)]
pub(in crate::app::agent) struct Evidence {
    pub(super) facts: Json,
    revisions: Vec<[u8; 32]>,
    command: String,
    cwd: String,
    download: Option<download::Download>,
}

impl Evidence {
    pub(super) fn inspect(
        files: &Files,
        command: &str,
        cwd: &str,
        download: Option<&download::Download>,
    ) -> Result<Self, CommandReview> {
        let dir = files::relative(cwd).map_err(|_| CommandReview::Uncertain)?;
        if files.check_write_path(&dir).is_err()
            || !(inspection::normal(&dir) || inspection::preview(&dir))
        {
            return Err(CommandReview::Sensitive);
        }
        let dir = if dir == Path::new(".") {
            Path::new("")
        } else {
            dir.as_path()
        };
        let mut revisions = Vec::new();
        let facts = if let Some(download) = download {
            download.inspect(files, dir, &mut revisions)?
        } else {
            script_facts(files, dir, command)?
        };
        Ok(Self {
            facts,
            revisions,
            command: command.into(),
            cwd: cwd.into(),
            download: download.cloned(),
        })
    }
}

fn script_facts(files: &Files, dir: &Path, command: &str) -> Result<Json, CommandReview> {
    let mut words = command.split_ascii_whitespace();
    let Some(program) = words.next() else {
        return Err(CommandReview::Uncertain);
    };
    let (path, task) = match program {
        "node" | "python" | "python3" | "sh" | "bash" | "zsh" | "ruby" | "bun" => {
            let Some(arg) = words
                .next()
                .filter(|s| !s.starts_with('-') && !s.starts_with('<'))
            else {
                // Inline code and here documents are already in the complete command.
                return Ok(Json::Null);
            };
            (arg, None)
        }
        "npm" | "pnpm" | "yarn" => {
            let task = match words.next() {
                Some("run" | "run-script") => words.next(),
                Some(name @ ("test" | "start" | "build" | "dev" | "lint")) => Some(name),
                _ => None,
            };
            let Some(task) = task else {
                return Ok(Json::Null);
            };
            ("package.json", Some(task))
        }
        name if name.starts_with("./") => (name, None),
        _ => return Ok(Json::Null),
    };
    let name = path.trim_matches(['\'', '"']).trim_end_matches(';');
    let rel = dir.join(files::relative(name).map_err(|_| CommandReview::Sensitive)?);
    if task.is_none()
        && !matches!(
            rel.extension().and_then(|e| e.to_str()),
            Some("sh" | "zsh" | "bash" | "js" | "mjs" | "cjs" | "ts" | "py" | "rb") | None
        )
    {
        return Err(CommandReview::Uncertain);
    }
    if !project_asset(files, &rel) {
        return Err(CommandReview::Uncertain);
    }
    let bytes = files
        .image_bytes(&rel)
        .map_err(|_| CommandReview::Uncertain)?;
    let source = std::str::from_utf8(&bytes).map_err(|_| CommandReview::Uncertain)?;
    if task.is_none() && rel.extension().is_none() && !source.starts_with("#!") {
        return Err(CommandReview::Uncertain);
    }
    let body = if let Some(task) = task {
        let pkg = Json::parse(source).ok_or(CommandReview::Uncertain)?;
        let scripts = pkg.get("scripts").ok_or(CommandReview::Uncertain)?;
        if scripts.get(task).is_none() {
            return Err(CommandReview::Uncertain);
        }
        [format!("pre{task}"), task.to_owned(), format!("post{task}")]
            .into_iter()
            .filter_map(|key| scripts.get(&key)?.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        source.to_owned()
    };
    if let Some(reason) = reviewer::guard(&body, "") {
        return Err(reason);
    }
    Ok(Json::object([
        ("path", Json::String(name.into())),
        ("script", Json::String(body)),
    ]))
}

pub(in crate::app::agent) struct Run {
    pub policy: AgentCommandPolicy,
    pub evidence: Option<Evidence>,
}

impl From<AgentCommandPolicy> for Run {
    fn from(policy: AgentCommandPolicy) -> Self {
        Self {
            policy,
            evidence: None,
        }
    }
}

impl Run {
    pub(in crate::app::agent) fn checked_command(
        &self,
        files: &Files,
        command: &str,
        cwd: &str,
    ) -> Result<String, String> {
        let restricted = matches!(self.policy, AgentCommandPolicy::Dependency);
        let Some(reviewed) = &self.evidence else {
            if restricted {
                return Err("Missing download review".into());
            }
            return Ok(command.into());
        };
        if reviewed.download.is_some() != restricted
            || matches!(self.policy, AgentCommandPolicy::FullAccess)
            || !Evidence::inspect(files, command, cwd, reviewed.download.as_ref())
                .is_ok_and(|now| now == *reviewed)
        {
            return Err("Action changed since review. Check the current files and retry.".into());
        }
        Ok(reviewed
            .download
            .as_ref()
            .map_or_else(|| command.into(), |d| d.script.clone()))
    }
}
