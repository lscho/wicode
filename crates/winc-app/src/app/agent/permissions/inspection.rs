//! A complete, literal subset of /bin/sh for bounded workspace inspection.
//! More complicated expressions go to the isolated model reviewer.
use super::*;
#[cfg(test)]
mod tests;

pub(super) fn normal(path: &Path) -> bool {
    path.components().all(|part| match part {
        Component::Normal(name) => name.to_str().is_some_and(|s| {
            !s.starts_with('.') && !s.contains('\\') && !s.chars().any(char::is_control)
        }),
        Component::CurDir => true,
        _ => false,
    })
}

pub(super) fn preview(path: &Path) -> bool {
    path.strip_prefix(".preview").is_ok_and(normal)
}

/// Only a single unchanged, newly created scratch file can be cleaned up.
/// The exact revision is removed through the file capability, never a shell.
pub(in crate::app::agent) fn preview_cleanup(
    scope: Scope,
    files: &Files,
    call: &ai::ToolCall,
) -> Option<Arc<Edit>> {
    if !cfg!(target_os = "macos") || !scope.auto_review() || call.name != "run_command" {
        return None;
    }
    let args = ToolArgs::parse(call);
    if !args.string("command")?.trim_start().starts_with("rm")
        || CommandReview::classify(&args) != CommandReview::Destructive
    {
        return None;
    }
    let command = args.string("command")?;
    if !command
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" \t./_-".contains(&b))
    {
        return None;
    }
    let words = command.split_ascii_whitespace().collect::<Vec<_>>();
    let target = match words.as_slice() {
        ["rm", path] | ["rm", "-f" | "--", path] | ["rm", "-f", "--", path]
            if !path.starts_with('-') && !path.ends_with('/') && !path.ends_with("/.") =>
        {
            *path
        }
        _ => return None,
    };
    let cwd = files::relative(&args.string("cwd").unwrap_or_default()).ok()?;
    let path = cwd.join(files::relative(target).ok()?);
    let path = files::relative(path.to_str()?).ok()?;
    if !preview(&path) || !files.created_unchanged(&path) {
        return None;
    }
    let edit = files.reversion(path.to_str()?, "").ok()?;
    (edit.created_here && edit.buffer.is_none() && !reviewer::sensitive(&edit.change.path))
        .then_some(edit)
}

pub(in crate::app::agent) fn apply_cleanup(
    files: &mut Files,
    call: &ai::ToolCall,
    edit: &Edit,
    cancel: &Cancel,
    ask: &impl Fn(ApprovalRequest) -> Decision,
) -> Execution {
    if cancel.is_cancelled() {
        return Err("Cancelled".to_owned());
    }
    let mut request = approval_request(call, None).ok_or("Invalid cleanup")?;
    request.command_review = Some(CommandReview::PreviewCleanup);
    match ask(request) {
        Decision::Allow if !cancel.is_cancelled() => {
            Ok(Some(("\nexit 0".to_owned(), files.remove_preview(edit)?)))
        }
        Decision::Error(error) => Err(error),
        _ => Ok(None),
    }
}

pub(super) fn ordinary_edit(edit: &Edit) -> bool {
    if edit.change.after.trim().is_empty() {
        return false;
    }
    let Ok(path) = files::relative(&edit.change.path) else {
        return false;
    };
    if normal(&path) {
        return true;
    }
    // Never opt in a pre-existing hidden file or a nested configuration.
    preview(&path)
        && (edit.change.before.is_none() || edit.created_here)
        && !reviewer::sensitive(&edit.change.path)
        && matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("html" | "css" | "js" | "mjs" | "py" | "json" | "txt" | "svg")
        )
}

fn flags(value: &str, allowed: &str) -> bool {
    value
        .strip_prefix('-')
        .is_some_and(|s| !s.is_empty() && s.chars().all(|c| allowed.contains(c)))
}

fn count(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|c| c.is_ascii_digit())
        && value.parse::<u16>().is_ok_and(|n| n <= 4000)
}

fn clause<'a>(command: &'a str, piped: bool, paths: &mut Vec<&'a str>) -> Option<()> {
    let command = command.trim_matches([' ', '\t']);
    let command = command.strip_suffix(" 2>/dev/null").unwrap_or(command);
    // No quoting, expansion, assignments, general redirects or arbitrary flags.
    if !command
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b" \t-._+/".contains(&c))
    {
        return None;
    }
    let words: Vec<_> = command.split_ascii_whitespace().collect();
    let (name, rest) = words.split_first()?;
    let targets = match *name {
        "pwd" | "true" | "false" if !piped && rest.is_empty() => return Some(()),
        "ls" if !piped => match rest {
            [f, tail @ ..] if flags(f, "aAlh1") => tail,
            _ => rest,
        },
        "test" if !piped => match rest {
            ["-f" | "-e" | "-d" | "-s", path] => std::slice::from_ref(path),
            _ => return None,
        },
        "cat" if !piped && !rest.is_empty() => rest,
        "head" | "tail" => match rest {
            ["-n", n, tail @ ..] if count(n) => tail,
            [n, tail @ ..] if n.strip_prefix('-').is_some_and(count) => tail,
            _ => rest,
        },
        "wc" => match rest {
            [f, tail @ ..] if flags(f, "clmw") => tail,
            _ => rest,
        },
        _ => return None,
    };
    if piped && !targets.is_empty() || !piped && targets.is_empty() && *name != "ls" {
        return None;
    }
    for target in targets {
        if target.starts_with('-') {
            return None;
        }
        paths.push(target);
    }
    Some(())
}

/// Local approval applies only when every clause is understood. A recognized
/// unsafe target requires user review instead of asking the model to trust it.
pub(super) fn classify(files: &Files, command: &str, cwd: &str) -> Option<CommandReview> {
    if command.len() > 2048 {
        return None;
    }
    let mut paths = Vec::new();
    for line in command.trim_matches([' ', '\t', '\n']).split([';', '\n']) {
        for part in line.split("&&").flat_map(|s| s.split("||")) {
            for (index, op) in part.split('|').enumerate() {
                clause(op, index != 0, &mut paths)?;
            }
        }
    }
    let cwd = files::relative(cwd).ok()?;
    for target in std::iter::once(".").chain(paths) {
        let Ok(path) = files::relative(target) else {
            return Some(CommandReview::Sensitive);
        };
        let path = cwd.join(path);
        let path = files::relative(path.to_str()?).ok()?;
        if !(normal(&path) || preview(&path)) || files.check_write_path(&path).is_err() {
            return Some(CommandReview::Sensitive);
        }
        match fs::symlink_metadata(files.root.join(path)) {
            Ok(metadata) if metadata.is_file() || metadata.is_dir() => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => return Some(CommandReview::Uncertain),
        }
    }
    Some(CommandReview::ProjectRead)
}
