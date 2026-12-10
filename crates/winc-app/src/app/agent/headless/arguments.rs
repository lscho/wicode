use super::super::*;
use std::ffi::OsString;
use std::io::{self, IsTerminal, Read};

pub(super) enum Session {
    Save,
    Resume(String),
    List,
}

pub(super) struct Arguments {
    pub(super) config: Option<PathBuf>,
    pub(super) json: bool,
    pub(super) interactive: bool,
    pub(super) directory: PathBuf,
    pub(super) session: Option<Session>,
    pub(super) outcome: Option<String>,
    prompt: String,
}

impl Arguments {
    pub(super) fn parse(args: impl Iterator<Item = OsString>) -> Result<Option<Self>, String> {
        let mut options = Self {
            config: None,
            json: false,
            interactive: false,
            directory: std::env::current_dir().map_err(|e| e.to_string())?,
            session: None,
            outcome: None,
            prompt: String::new(),
        };
        let mut args = args;
        let mut prompt = Vec::new();
        while let Some(arg) = args.next() {
            let session = match arg.to_str() {
                Some("--help" | "-h") => return Ok(None),
                Some("--json") => {
                    options.json = true;
                    continue;
                }
                Some("--interactive") => {
                    options.interactive = true;
                    continue;
                }
                Some("--config") => {
                    options.config =
                        Some(PathBuf::from(args.next().ok_or("Missing --config path")?));
                    continue;
                }
                Some("--cwd") => {
                    options.directory = PathBuf::from(args.next().ok_or("Missing --cwd path")?);
                    continue;
                }
                Some("--outcome") => {
                    options.outcome = Some(
                        args.next()
                            .and_then(|value| value.into_string().ok())
                            .filter(|value| !value.trim().is_empty())
                            .ok_or(t!("agent-retry-outcome-hint"))?,
                    );
                    continue;
                }
                Some("--save") => Session::Save,
                Some("--resume") => Session::Resume(
                    args.next()
                        .and_then(|value| value.into_string().ok())
                        .ok_or(t!("agent-cli-session-id"))?,
                ),
                Some("--sessions") => Session::List,
                Some("--") => {
                    prompt.extend(args.map(|arg| arg.to_string_lossy().into_owned()));
                    break;
                }
                Some(opt) if opt.starts_with('-') && opt != "-" => {
                    return Err(format!("Unknown option {opt}"));
                }
                _ => {
                    prompt.push(arg.to_string_lossy().into_owned());
                    continue;
                }
            };
            if options.session.replace(session).is_some() {
                return Err(t!("agent-cli-session-options").to_owned());
            }
        }
        options.prompt = prompt.join(" ");
        if matches!(options.session, Some(Session::List)) && !options.prompt.trim().is_empty() {
            return Err(t!("agent-cli-session-options").to_owned());
        }
        if options.outcome.is_some() && !matches!(options.session, Some(Session::Resume(_))) {
            return Err(t!("agent-cli-session-outcome").to_owned());
        }
        Ok(Some(options))
    }

    pub(super) fn read_prompt(&self) -> Result<String, String> {
        let prompt = self.prompt.trim();
        if prompt.is_empty() && matches!(self.session, Some(Session::Resume(_))) {
            return Ok("/retry".to_owned());
        }
        if self.prompt.is_empty() || self.prompt == "-" {
            if io::stdin().is_terminal() {
                return Err(t!("agent-cli-help").to_owned());
            }
            let mut prompt = String::new();
            io::stdin()
                .take(1 << 20)
                .read_to_string(&mut prompt)
                .map_err(|error| error.to_string())?;
            if !prompt.trim().is_empty() {
                return Ok(prompt);
            }
        } else if !prompt.is_empty() {
            return Ok(self.prompt.clone());
        }
        Err("Empty prompt".into())
    }
}

pub(super) fn project(directory: PathBuf) -> Result<(PathBuf, PathBuf), String> {
    if winc_backend::is_remote(&directory) {
        return Err(t!("agent-local-only").to_owned());
    }
    let project = winc_config::files::canonicalize(directory).map_err(|e| e.to_string())?;
    let root = if project.is_file() && winc_config::project_kind(&project).is_some() {
        let folder = winc_config::read_project(&project)
            .map_err(|error| format!("{error:?}"))?
            .into_iter()
            .next()
            .ok_or("Expected a project with a workspace directory")?;
        if winc_backend::is_remote(&folder.path) {
            return Err(t!("agent-local-only").to_owned());
        }
        winc_config::files::canonicalize(folder.path).map_err(|e| e.to_string())?
    } else {
        project.clone()
    };
    if !root.is_dir() {
        return Err("Expected a workspace directory".into());
    }
    Ok((project, root))
}
