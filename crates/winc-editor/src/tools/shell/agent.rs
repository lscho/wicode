//! Platform isolation for commands approved in the project agent.
use super::*;
use winc_i18n::t;

#[cfg(target_os = "macos")]
const PROTECTED: &[&str] = &[
    ".git",
    ".agents",
    ".winc",
    winc_config::PROJECT_SETTINGS_DIR,
];

/// Filesystem and network policy for a reviewed Agent command.
#[derive(Clone, Copy, Debug, Default)]
pub enum AgentCommandPolicy {
    /// Allow workspace writes and a private temporary directory with network access disabled.
    #[default]
    Default,
    /// A reviewed environment check. No workspace writes, network, or project executables.
    Probe,
    /// Literal workspace reads using system utilities only. No network or workspace writes.
    ProjectRead,
    /// Only for a validated, reconstructed public dependency fetch. Allow network
    /// with workspace writes and a disposable home, never a raw model command.
    Dependency,
    /// Limit writes to the workspace, including when it sits in a temporary directory.
    Workspace {
        /// Whether sandboxed commands may connect to the network.
        network_access: bool,
    },
    /// Run with the user's permissions after explicit approval or project configuration.
    FullAccess,
}

/// Run a reviewed shell command with workspace-scoped writes and the chosen network access.
/// Output is reported while the command runs. The caller controls timeout and cancellation.
///
/// # Errors
///
/// A missing sandbox, unsupported policy, cancellation, spawn failure, and timeout are returned
/// to the caller. A nonzero guest exit status is preserved in the output.
#[allow(
    clippy::too_many_arguments,
    reason = "The workspace boundary and command directory are distinct."
)]
pub fn run_agent_command(
    shell: &Shell,
    workspace: &Path,
    dir: &Path,
    script: &str,
    timeout: Duration,
    cancel: &Cancel,
    policy: AgentCommandPolicy,
    log: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<CommandOutput, String> {
    let workspace = workspace
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let dir = dir.canonicalize().map_err(|error| error.to_string())?;
    if !dir.starts_with(&workspace) {
        return Err(t!("agent-shell-outside-workspace").to_owned());
    }
    let private = match policy {
        AgentCommandPolicy::FullAccess => None,
        _ => Some(
            tempfile::Builder::new()
                .prefix("winc-command-")
                .tempdir()
                .map_err(|error| error.to_string())?,
        ),
    };
    let temporary = private
        .as_ref()
        .map(|dir| dir.path().canonicalize())
        .transpose()
        .map_err(|error| error.to_string())?;
    let mut cmd = match (&temporary, policy) {
        (Some(temporary), policy) => isolation(&workspace, &dir, temporary, policy)?,
        (None, _) => platform_shell(),
    };
    cmd.env_clear();
    for (key, value) in shell.vars().iter() {
        if [
            "PATH",
            "HOME",
            "USERPROFILE",
            "SystemRoot",
            "COMSPEC",
            "TEMP",
            "TMP",
            "TMPDIR",
            "LANG",
            "LC_ALL",
            "PATHEXT",
            "LOCALAPPDATA",
            "APPDATA",
        ]
        .iter()
        .any(|name| key.eq_ignore_ascii_case(name))
        {
            cmd.env(key, value);
        }
    }
    if matches!(policy, AgentCommandPolicy::ProjectRead) {
        cmd.env("PATH", "/usr/bin:/bin");
    } else if matches!(
        policy,
        AgentCommandPolicy::Probe | AgentCommandPolicy::Dependency
    ) {
        // Do not resolve a version check against a project-supplied PATH.
        cmd.env(
            "PATH",
            "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        );
    }
    if let Some(temporary) = &temporary {
        for key in ["TMPDIR", "TMP", "TEMP"] {
            cmd.env(key, temporary);
        }
        if matches!(policy, AgentCommandPolicy::Dependency) {
            for key in [
                "HOME",
                "CURL_HOME",
                "XDG_CACHE_HOME",
                "XDG_CONFIG_HOME",
                "XDG_DATA_HOME",
            ] {
                cmd.env(key, temporary);
            }
            cmd.env("npm_config_userconfig", temporary.join("user.npmrc"))
                .env("npm_config_globalconfig", temporary.join("global.npmrc"))
                .env("npm_config_cache", temporary.join("cache"))
                .env("npm_config_ignore_scripts", "true")
                .env("PIP_CONFIG_FILE", "/dev/null")
                // Prefer the installed CLT interpreter over the system xcrun
                // shim, which tries to update a cache outside the sandbox.
                .env("PATH", "/opt/homebrew/bin:/usr/local/bin:/Library/Developer/CommandLineTools/usr/bin:/usr/bin:/bin:/usr/sbin:/sbin")
                .env("CI", "true");
        }
    }
    cmd.current_dir(&dir).stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    cmd.args(["/D", "/S", "/C", script]);
    #[cfg(not(windows))]
    cmd.args(["-c", script]);
    let watch = || -> Option<process::Watch> {
        let log = log.clone();
        let pending = Mutex::new(Vec::new());
        Some(Arc::new(move |chunk| {
            let mut pending = pending.lock().unwrap_or_else(PoisonError::into_inner);
            pending.extend_from_slice(chunk);
            let end = match std::str::from_utf8(&pending) {
                Err(err) if err.error_len().is_none() => err.valid_up_to(),
                _ => pending.len(),
            };
            if end > 0 {
                let text = String::from_utf8_lossy(&pending[..end]).into_owned();
                pending.drain(..end);
                log(text);
            }
        }))
    };
    let output = process::run_with_streams(
        &mut cmd,
        Vec::new(),
        timeout,
        cancel,
        [watch(), watch()],
        None,
    )
    .map_err(|e| e.to_string())?;
    Ok(CommandOutput {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

fn platform_shell() -> Command {
    #[cfg(windows)]
    let program = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join(r"System32\cmd.exe");
    #[cfg(not(windows))]
    let program = "/bin/sh";
    Command::new(program)
}

#[cfg(target_os = "macos")]
fn isolation(
    workspace: &Path,
    dir: &Path,
    temporary: &Path,
    policy: AgentCommandPolicy,
) -> Result<Command, String> {
    // run_agent_command has already verified the canonical directory against
    // the actual project root. Only now narrow networked writes to that directory.
    let workspace = if matches!(policy, AgentCommandPolicy::Dependency) {
        if !dir.strip_prefix(workspace).is_ok_and(|rel| {
            rel.iter()
                .all(|part| !PROTECTED.iter().any(|name| part.eq_ignore_ascii_case(name)))
        }) {
            return Err(t!("agent-shell-outside-workspace").to_owned());
        }
        dir
    } else {
        workspace
    };
    let program = Path::new("/usr/bin/sandbox-exec");
    if !program.is_file() {
        return Err(t!("agent-shell-sandbox-unavailable").to_owned());
    }
    let mut profile = String::from(
        r#"(version 1)
           (allow default)
           (deny file-write*)
           (allow file-write* (subpath (param "SCRATCH")))
           (allow file-write-data (literal "/dev/null"))"#,
    );
    if matches!(policy, AgentCommandPolicy::ProjectRead) {
        // The app already checks each literal path. Keep the kernel boundary
        // even if a path is swapped for a link between review and execution.
        profile.push_str(
            r#"
            (deny file-read-data)
            (allow file-read-data
                (subpath (param "WORKSPACE")) (subpath (param "SCRATCH"))
                (subpath "/System") (subpath "/usr/lib") (subpath "/usr/share")
                (subpath "/usr/bin") (subpath "/bin") (subpath "/dev")
                (literal "/") (literal "/private/etc/localtime"))"#,
        );
    } else if !matches!(policy, AgentCommandPolicy::Probe) {
        profile.push_str(r#"(allow file-write* (subpath (param "WORKSPACE")))"#);
    }
    if matches!(policy, AgentCommandPolicy::Dependency) {
        // Keep the package manager away from the user's home, other projects
        // and configuration outside the selected workspace.
        profile.push_str(
            r#"
            (deny file-read-data)
            (allow file-read-data
                (subpath (param "WORKSPACE")) (subpath (param "SCRATCH"))
                (subpath "/System") (subpath "/usr") (subpath "/bin") (subpath "/dev")
                (subpath "/Library/Developer") (subpath "/Library/Frameworks")
                (subpath "/opt/homebrew") (subpath "/private/etc/ssl")
                (literal "/") (literal "/private/etc/localtime") (literal "/private/etc/hosts")
                (literal "/private/etc/resolv.conf") (literal "/private/etc/protocols"))
            (deny process-exec (subpath (param "WORKSPACE")) (subpath (param "SCRATCH")))"#,
        );
    }
    for i in 0..PROTECTED.len() {
        use std::fmt::Write;
        if matches!(
            policy,
            AgentCommandPolicy::ProjectRead | AgentCommandPolicy::Dependency
        ) {
            writeln!(
                profile,
                r#"(deny file-read-data (subpath (param "LOCK_{i}")))"#
            )
            .unwrap();
        }
        writeln!(
            profile,
            r#"(deny file-write* (subpath (param "LOCK_{i}")))"#
        )
        .unwrap();
    }
    if !matches!(
        policy,
        AgentCommandPolicy::Workspace {
            network_access: true
        } | AgentCommandPolicy::Dependency
    ) {
        profile.push_str("\n(deny network*)");
    }
    let mut cmd = Command::new(program);
    cmd.args(["-p", &profile]);
    for (key, path) in [("WORKSPACE", workspace), ("SCRATCH", temporary)] {
        let mut parameter = std::ffi::OsString::from(format!("{key}="));
        parameter.push(path);
        cmd.arg("-D").arg(parameter);
    }
    for (i, name) in PROTECTED.iter().enumerate() {
        let mut parameter = std::ffi::OsString::from(format!("LOCK_{i}="));
        parameter.push(workspace.join(name));
        cmd.arg("-D").arg(parameter);
    }
    cmd.arg("/bin/sh");
    Ok(cmd)
}

#[cfg(not(target_os = "macos"))]
fn isolation(
    _workspace: &Path,
    _dir: &Path,
    _temporary: &Path,
    _policy: AgentCommandPolicy,
) -> Result<Command, String> {
    Err(t!("agent-shell-sandbox-unavailable").to_owned())
}

#[cfg(all(test, unix))]
#[test]
fn compiler_errors_reach_the_live_log_and_the_command_result() {
    use crate::test_util::scratch;
    let dir = scratch("command-output");
    let shell = Shell::with_vars(vec![("PATH".into(), dir.as_os_str().into())]);
    let log = Arc::new(Mutex::new(String::new()));
    let sink = Arc::clone(&log);
    let output = run_agent_command(
        &shell,
        &dir,
        &dir,
        "echo compiling; echo '编译失败' >&2; exit 3",
        Duration::from_secs(10),
        &Cancel::default(),
        AgentCommandPolicy::FullAccess,
        Arc::new(move |text| sink.lock().unwrap().push_str(&text)),
    )
    .unwrap();
    assert_eq!(output.code, Some(3));
    assert_eq!(output.stdout.trim(), "compiling");
    assert_eq!(output.stderr.trim(), "编译失败");
    let live = log.lock().unwrap();
    assert!(live.contains("compiling") && live.contains("编译失败"));
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(all(test, target_os = "macos"))]
#[test]
#[ignore = "requires the platform command sandbox and a loopback listener"]
fn command_network_access_changes_without_broadening_workspace_writes() {
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::Instant;

    let project = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir_in("/tmp").unwrap();
    let path = project.path().canonicalize().unwrap();
    let child = path.join("src");
    std::fs::create_dir(&child).unwrap();
    for name in PROTECTED {
        std::fs::create_dir(path.join(name)).unwrap();
    }
    let outside_file = outside.path().join("outside");
    let shared_file = shared.path().join("outside");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let command = format!(
        "printf sandboxed > ../inside && printf local > here && printf scratch > \"$TMPDIR/result\" || exit 8; for dir in .git .agents .winc .wicode; do printf change > ../$dir/protected; done; printf outside > '{}'; printf outside > '{}'; curl -fsS --noproxy '*' --max-time 3 http://{address}/",
        outside_file.display(),
        shared_file.display(),
    );
    let run = |network_access| {
        run_agent_command(
            &Shell::default(),
            &path,
            &child,
            &command,
            Duration::from_secs(10),
            &Cancel::default(),
            AgentCommandPolicy::Workspace { network_access },
            Arc::new(|_| {}),
        )
        .unwrap()
    };
    let blocked = run(false);
    assert_ne!(blocked.code, Some(0), "{blocked:?}");
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(
        std::fs::read_to_string(path.join("inside")).unwrap(),
        "sandboxed"
    );
    assert!(!outside_file.exists());
    assert!(!shared_file.exists());
    for name in [".git", ".agents", ".winc", ".wicode"] {
        assert!(!path.join(name).join("protected").exists());
    }
    assert_eq!(
        std::fs::read_to_string(child.join("here")).unwrap(),
        "local"
    );
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match listener.accept() {
                Ok((mut conn, _)) => {
                    use std::io::{BufRead, BufReader};
                    conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                    for line in BufReader::new(&conn).lines() {
                        if line.unwrap().is_empty() {
                            break;
                        }
                    }
                    conn.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nnetwork",
                    )
                    .unwrap();
                    return;
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => panic!("expected an online command connection: {e}"),
            }
        }
    });
    let allowed = run(true);
    assert_eq!(allowed.code, Some(0), "{allowed:?}");
    assert_eq!(allowed.stdout, "network");
    assert!(!outside_file.exists());
    assert!(!shared_file.exists());
    for name in [".git", ".agents", ".winc", ".wicode"] {
        assert!(!path.join(name).join("protected").exists());
    }
    server.join().unwrap();

    let script = format!("printf full-access > '{}'", outside_file.display());
    let full = run_agent_command(
        &Shell::default(),
        &path,
        &child,
        &script,
        Duration::from_secs(10),
        &Cancel::default(),
        AgentCommandPolicy::FullAccess,
        Arc::new(|_| {}),
    )
    .unwrap();
    assert_eq!(full.code, Some(0), "{full:?}");
    assert_eq!(
        std::fs::read_to_string(outside_file).unwrap(),
        "full-access"
    );

    let cancel = Cancel::default();
    let stop = cancel.clone();
    let elapsed = Instant::now();
    let interrupted = run_agent_command(
        &Shell::default(),
        &path,
        &child,
        "printf starting; /bin/sleep 30; printf late > late",
        Duration::from_secs(15),
        &cancel,
        AgentCommandPolicy::Default,
        Arc::new(move |output| {
            if output.contains("starting") {
                stop.cancel();
            }
        }),
    );
    assert!(interrupted.is_err() && cancel.is_cancelled());
    assert!(elapsed.elapsed() < Duration::from_secs(10));
    assert!(!child.join("late").exists());
}

/// A local stdio server with the same process-tree cancellation as other editor tools.
pub struct AgentProcess {
    /// Child pipes used for the stdio protocol.
    pub child: std::process::Child,
    registration: process::group::Registration,
}

impl AgentProcess {
    /// Spawn the server in its own process group with three connected pipes.
    ///
    /// # Errors
    /// Returns the OS error if the server cannot start, or cancellation if the turn was stopped.
    pub fn spawn(command: &mut Command, cancel: &Cancel) -> std::io::Result<Self> {
        use std::process::Stdio;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Self::start(command, cancel)
    }

    /// Run a file-producing helper with no inherited streams or undrained pipes.
    ///
    /// # Errors
    /// Returns an error on spawn failure or cancellation.
    pub fn spawn_quiet(command: &mut Command, cancel: &Cancel) -> std::io::Result<Self> {
        use std::process::Stdio;
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Self::start(command, cancel)
    }

    fn start(command: &mut Command, cancel: &Cancel) -> std::io::Result<Self> {
        let (child, registration) = process::group::spawn(command, cancel)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        Ok(Self {
            child,
            registration,
        })
    }
}
impl Drop for AgentProcess {
    fn drop(&mut self) {
        // Give services a brief chance to exit after their pipes close.
        drop(self.child.stdin.take());
        for _ in 0..10 {
            if self.child.try_wait().is_ok_and(|s| s.is_some()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if self.child.try_wait().is_ok_and(|s| s.is_none()) {
            self.registration.group.kill();
        }
        let _ = self.child.wait();
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
#[ignore = "requires the platform command sandbox"]
fn dependency_fetches_keep_a_disposable_home_and_cannot_touch_sibling_data() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let unrelated = tempfile::tempdir().unwrap();
    let child = root.join("client");
    std::fs::create_dir(&child).unwrap();
    std::fs::write(unrelated.path().join("config"), "private").unwrap();
    std::os::unix::fs::symlink(unrelated.path(), child.join("sibling")).unwrap();
    std::fs::create_dir(child.join(".wicode")).unwrap();
    let run = |script| {
        run_agent_command(
            &Shell::with_vars(vec![("HOME".into(), unrelated.path().as_os_str().into())]),
            &root,
            &child,
            script,
            Duration::from_secs(5),
            &Cancel::default(),
            AgentCommandPolicy::Dependency,
            Arc::new(|_| {}),
        )
        .unwrap()
    };
    let result = run(
        r#"test "$HOME" = "$TMPDIR" && test "$npm_config_ignore_scripts" = true && echo scratch > "$HOME/cache-file" && echo fetched > project-file"#,
    );
    assert_eq!(result.code, Some(0), "{result:?}");
    assert!(child.join("project-file").exists());
    assert!(!unrelated.path().join("cache-file").exists());
    for script in [
        "cat sibling/config",
        "echo write > ../outside",
        "echo write > sibling/config",
        "echo write > .wicode/config",
    ] {
        assert_ne!(run(script).code, Some(0), "{script}");
    }
    assert_eq!(
        std::fs::read_to_string(unrelated.path().join("config")).unwrap(),
        "private"
    );
}

#[cfg(all(test, target_os = "macos"))]
#[test]
#[ignore = "requires the platform command sandbox"]
fn project_inspections_only_read_workspace_files() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().canonicalize().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("other.txt"), "not public").unwrap();
    std::os::unix::fs::symlink(outside.path().join("other.txt"), path.join("link")).unwrap();
    std::fs::create_dir(path.join(".wicode")).unwrap();
    std::fs::write(path.join(".wicode/config.json"), "not public").unwrap();
    std::fs::write(path.join("a.txt"), "first\nsecond\n").unwrap();
    let run = |script| {
        run_agent_command(
            &Shell::with_vars(vec![("PATH".into(), path.as_os_str().into())]),
            &path,
            &path,
            script,
            Duration::from_secs(5),
            &Cancel::default(),
            AgentCommandPolicy::ProjectRead,
            Arc::new(|_| {}),
        )
        .unwrap()
    };
    let result = run("ls -la && cat a.txt | head -1 && wc -l a.txt && test -f a.txt");
    assert_eq!(result.code, Some(0), "{result:?}");
    assert!(result.stdout.contains("first"));
    for script in ["cat link", "cat .wicode/config.json", "echo x >blocked"] {
        let result = run(script);
        assert_ne!(result.code, Some(0), "{script} {result:?}");
        assert!(!result.stdout.contains("not public"));
    }
    assert!(!path.join("blocked").exists());
}

#[cfg(all(test, target_os = "macos"))]
#[test]
#[ignore = "requires the platform command sandbox"]
fn probes_cannot_invoke_an_injected_path_or_write_back_to_the_workspace() {
    let project = tempfile::tempdir().unwrap();
    let path = project.path().canonicalize().unwrap();
    let shell = Shell::with_vars(vec![("PATH".into(), path.as_os_str().into())]);
    let run = |script| {
        run_agent_command(
            &shell,
            &path,
            &path,
            script,
            Duration::from_secs(5),
            &Cancel::default(),
            AgentCommandPolicy::Probe,
            Arc::new(|_| {}),
        )
        .unwrap()
    };
    let check = run("pwd && ls -la && command -v git");
    assert_eq!(check.code, Some(0), "{check:?}");
    assert!(!check.stdout.contains(path.join("git").to_str().unwrap()));
    let denied = run("echo denied > blocked");
    assert_ne!(denied.code, Some(0));
    assert!(!path.join("blocked").exists());
}
