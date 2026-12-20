//! Classify the original tool arguments. Never authorize a command from its UI preview.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommandReview {
    Probe,
    ProjectRead,
    PreviewCleanup,
    Expanded,
    Script,
    Other,
    ModelRead,
    ModelWrite,
    ModelDownload,
    Destructive,
    Sensitive,
    External,
    Uncertain,
    Unavailable,
}

impl CommandReview {
    pub(super) fn classify(args: &ToolArgs) -> Self {
        match args.0.get("sandbox_permissions") {
            None => {}
            Some(v) if v.as_str() == Some("use_default") => {}
            Some(_) => return Self::Expanded,
        }
        let script = args.string("command").unwrap_or_default();
        let cwd = args.string("cwd").unwrap_or_default();
        // Looking up a command (even "which rm" or "command -v curl") is not
        // an invocation. The entire literal grammar must match first.
        if cfg!(target_os = "macos")
            && probe(&script)
            && !reviewer::sensitive(&script)
            && reviewer::guard("pwd", &cwd).is_none()
        {
            return Self::Probe;
        }
        if let Some(reason) = reviewer::guard(&script, &cwd) {
            return reason;
        }
        if script.contains("<<")
            || script.contains("$(")
            || script.contains('`')
            || script.split_whitespace().next().is_some_and(|name| {
                matches!(name, "python3" | "python" | "node" | "sh" | "bash" | "zsh")
                    && !probe(&script)
            })
        {
            return Self::Script;
        }
        Self::Other
    }

    pub(in crate::app::agent) fn model_approved(self) -> bool {
        matches!(
            self,
            Self::ModelRead | Self::ModelWrite | Self::ModelDownload
        )
    }

    pub(in crate::app::agent) fn title(self) -> &'static str {
        match self {
            Self::ModelRead | Self::ModelWrite | Self::ModelDownload => t!("agent-approve-command"),
            Self::Destructive => t!("agent-approve-command-destructive"),
            Self::Sensitive => t!("agent-approve-command-sensitive"),
            Self::External => t!("agent-approve-command-external"),
            Self::Uncertain => t!("agent-approve-command-uncertain"),
            Self::Unavailable => t!("agent-approve-command-unavailable"),
            Self::Expanded => t!("agent-approve-command-expanded"),
            Self::Script => t!("agent-approve-command-script"),
            Self::Other => t!("agent-approve-command-unverified"),
            Self::Probe | Self::ProjectRead | Self::PreviewCleanup => t!("agent-approve-command"),
        }
    }
}

// Deliberately a tiny grammar, not a shell parser. No quoting, path arguments,
// assignments, substitutions, pipes, arbitrary redirections or interpreter inputs.
// Every clause of a compound check must be independently eligible.
fn probe(script: &str) -> bool {
    script.len() <= 1024
        && script
            .trim_matches([' ', '\t', '\n'])
            .split([';', '\n'])
            .all(|line| {
                line.split("&&")
                    .all(|part| part.split("||").all(simple_probe))
            })
}

fn simple_probe(command: &str) -> bool {
    let command = command.trim_matches([' ', '\t']);
    let command = command.strip_suffix(" 2>/dev/null").unwrap_or(command);
    if !command
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b" \t-._+".contains(&c))
    {
        return false;
    }
    let words: Vec<_> = command.split_ascii_whitespace().collect();
    match words.as_slice() {
        ["pwd" | "true" | "false" | "uname" | "ls"] => true,
        ["uname", "-a" | "-m" | "-s" | "-r"] => true,
        ["ls", "."] => true,
        ["ls", flags] | ["ls", flags, "."] => flags
            .strip_prefix('-')
            .is_some_and(|s| !s.is_empty() && s.chars().all(|c| "aAlh1".contains(c))),
        ["command", "-v", name] | ["which", name] => {
            name.starts_with(|c: char| c.is_ascii_alphanumeric())
        }
        ["node" | "python" | "python3" | "git", "--version"]
        | ["node", "-v"]
        | ["python" | "python3", "-V"] => true,
        ["echo" | "printf", literal] => !literal.starts_with('-'),
        _ => false,
    }
}

#[cfg(test)]
#[test]
fn only_complete_environment_checks_are_probes() {
    for script in [
        "pwd && ls -la",
        "pwd && ls -la .\n",
        "command -v node",
        "python3 --version\nnode --version 2>/dev/null || true",
        "uname -m; which git",
    ] {
        assert!(probe(script), "{script}");
    }
    for script in [
        "python3 - <<'PY'\nfrom PIL import Image\nPY\nnode --version 2>/dev/null || true",
        "python3 -c print",
        "node --version; rm file",
        "sh -c pwd",
        "pwd && curl x",
        "ls -l ../",
        "ls -la . && python3 -c print",
        "ls -la .env",
        "ls >out",
        "pwd | sh",
        "which $(pwd)",
        "ls &&& pwd",
        "echo `pwd`",
        "node --version 2>/dev/null >file",
        "pwd\r\nrm x",
        "ls\ncat .env",
        "git status",
        "git -c foo=x --version",
        "pwd &",
        "echo $HOME",
        "ls || rm -rf .",
        "",
    ] {
        assert!(!probe(script), "{script}");
    }
}
