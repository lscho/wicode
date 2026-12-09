//! Approved editor-agent commands run through the installed Codex OS sandbox.
use super::*;

const FILESYSTEM: &str = r#"":minimal"="read",":workspace_roots"={"."="write",".git"="read",".codex"="read",".agents"="read"}"#;
// Seatbelt's minimal platform policy can allow writes in shared temporary directories.
const TEMPORARY_READ: &str = if cfg!(target_os = "macos") {
    r#",":tmpdir"="read",":slash_tmp"="read","/private/var/tmp"="read""#
} else {
    r#",":tmpdir"="read",":slash_tmp"="read""#
};

/// Filesystem and network policy for a reviewed Agent command.
#[derive(Clone, Copy, Debug, Default)]
pub enum AgentCommandPolicy {
    /// Retain the default platform directories and block command network access.
    #[default]
    Default,
    /// Limit writes to the workspace, including when it sits in a temporary directory.
    Workspace {
        /// Whether sandboxed commands may connect to the network.
        network_access: bool,
    },
    /// Use the runtime's full-access profile after the user enables it for the project.
    FullAccess,
}

/// Run a reviewed shell command with workspace-scoped writes and the chosen network access.
/// Output is reported while the command runs. The caller controls timeout and cancellation.
///
/// # Errors
///
/// A missing sandbox, unsupported policy, cancellation, spawn failure, and timeout are returned
/// to the caller. A nonzero guest exit status is preserved in the output.
pub fn run_agent_command(
    shell: &Shell,
    dir: &Path,
    script: &str,
    timeout: Duration,
    cancel: &Cancel,
    policy: AgentCommandPolicy,
    log: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<CommandOutput, String> {
    let binary = shell
        .find("codex")
        .ok_or("Codex CLI is required for sandboxed commands. Install it and reopen Winc.")?;
    let mut cmd = Command::new(binary);
    cmd.env_clear();
    for (key, value) in shell.vars() {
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
    cmd.current_dir(dir)
        .stderr(std::process::Stdio::piped())
        .args(["sandbox", "--include-managed-config"]);
    match policy {
        AgentCommandPolicy::FullAccess => cmd.args(["-P", ":danger-full-access"]),
        _ => {
            let (temporary, network_access) = match policy {
                AgentCommandPolicy::Workspace { network_access } => {
                    (TEMPORARY_READ, network_access)
                }
                _ => ("", false),
            };
            let profile = format!(
                "permissions.winc-editor={{filesystem={{{FILESYSTEM}{temporary}}},network={{enabled={network_access}}}}}"
            );
            cmd.args(["-c", &profile, "-P", "winc-editor"])
        }
    };
    cmd.arg("-C").arg(dir).arg("--");
    #[cfg(windows)]
    cmd.args(["cmd.exe", "/D", "/S", "/C", script]);
    #[cfg(not(windows))]
    cmd.args(["/bin/sh", "-c", script]);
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
    let output =
        process::run_with_streams(&mut cmd, Vec::new(), timeout, cancel, [watch(), watch()])
            .map_err(|e| e.to_string())?;
    Ok(CommandOutput {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[cfg(all(test, unix))]
#[test]
fn compiler_errors_reach_the_live_log_and_the_command_result() {
    use crate::{test_util::scratch, tools::format::tests::fake_tool};
    let dir = scratch("command-output");
    fake_tool(&dir, "codex", "echo compiling\necho '编译失败' >&2\nexit 3");
    let shell = Shell::with_vars(vec![("PATH".into(), dir.as_os_str().into())]);
    let log = Arc::new(Mutex::new(String::new()));
    let sink = Arc::clone(&log);
    let output = run_agent_command(
        &shell,
        &dir,
        "build",
        Duration::from_secs(10),
        &Cancel::default(),
        AgentCommandPolicy::Default,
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

#[cfg(all(test, unix))]
#[test]
#[ignore = "requires the installed Codex CLI, OS sandbox, and a loopback listener"]
fn command_network_access_changes_without_broadening_workspace_writes() {
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::Instant;

    let project = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir_in("/tmp").unwrap();
    let path = project.path().canonicalize().unwrap();
    let outside_file = outside.path().join("outside");
    let shared_file = shared.path().join("outside");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let command = format!(
        "printf sandboxed > inside; printf outside > '{}'; printf outside > '{}'; curl -fsS --noproxy '*' --max-time 3 http://{address}/",
        outside_file.display(),
        shared_file.display(),
    );
    let run = |network_access| {
        run_agent_command(
            &Shell::default(),
            &path,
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
    server.join().unwrap();

    let script = format!("printf full-access > '{}'", outside_file.display());
    let full = run_agent_command(
        &Shell::default(),
        &path,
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
}

/// A local stdio server with the same process-tree cancellation as other editor tools.
pub struct AgentProcess {
    /// Child pipes used for the app-server protocol.
    pub child: std::process::Child,
    cancel: Cancel,
}

impl AgentProcess {
    /// Spawn the server in its own process group with three connected pipes.
    ///
    /// # Errors
    /// Returns the OS error if the server cannot start, or cancellation if the turn was stopped.
    pub fn spawn(command: &mut Command, cancel: &Cancel) -> std::io::Result<Self> {
        use std::process::Stdio;
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(command, 0);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(command, 0x0800_0000);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if !cancel.started(child.id()) {
            let _ = child.wait();
            return Err(std::io::Error::other("Cancelled"));
        }
        Ok(Self {
            child,
            cancel: cancel.clone(),
        })
    }
}
impl Drop for AgentProcess {
    fn drop(&mut self) {
        self.cancel.finished();
        // Closing stdin lets App Server flush the completed turn before the next resume.
        for _ in 0..10 {
            if self.child.try_wait().is_ok_and(|s| s.is_some()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if self.child.try_wait().is_ok_and(|s| s.is_none()) {
            process::kill_group(self.child.id());
        }
        let _ = self.child.wait();
    }
}
