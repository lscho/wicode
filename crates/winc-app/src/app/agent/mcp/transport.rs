//! Bounded and cancellable reads for both MCP transports.
use super::*;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{ChildStdout, Command};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::time::{Duration, Instant};
use winc_editor::shell::AgentProcess;

pub(super) const MAX_MESSAGE: usize = 4 << 20;

#[derive(Clone, Default)]
pub(super) struct Peer(Arc<Mutex<PeerState>>);

#[derive(Default)]
struct PeerState {
    closed: bool,
    cancelled: VecDeque<String>,
    waiting: Option<(String, Cancel)>,
}

pub(super) struct Watch {
    peer: Peer,
    id: String,
    pub(super) cancel: Cancel,
}

impl Peer {
    pub(super) fn watch(&self, id: &Json) -> Watch {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let id = id.compact();
        let cancel = Cancel::default();
        if state.closed || state.cancelled.contains(&id) {
            cancel.cancel();
        }
        state.waiting = Some((id.clone(), cancel.clone()));
        Watch {
            peer: self.clone(),
            id,
            cancel,
        }
    }

    pub(super) fn observe(&self, message: &Json) {
        if message.get("method").and_then(Json::as_str) != Some("notifications/cancelled") {
            return;
        }
        let Some(id) = message
            .get("params")
            .and_then(|p| p.get("requestId"))
            .filter(|id| {
                id.as_number().is_some() || id.as_str().is_some_and(|id| id.len() <= 1024)
            })
        else {
            return;
        };
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let id = id.compact();
        if let Some((active, cancel)) = &state.waiting
            && active == &id
        {
            cancel.cancel();
        }
        state.cancelled.push_back(id);
        if state.cancelled.len() > 32 {
            state.cancelled.pop_front();
        }
    }

    pub(super) fn close(&self) {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.closed = true;
        if let Some((_, cancel)) = &state.waiting {
            cancel.cancel();
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut state = self.peer.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.waiting.as_ref().is_some_and(|(id, _)| *id == self.id) {
            state.waiting = None;
        }
    }
}

#[derive(Debug)]
pub(super) enum Error {
    Cancelled,
    TimedOut,
    Disconnected,
    Invalid,
    Start,
    Settings,
    Credentials,
    SessionExpired,
    ToolChanged,
    Ambiguous,
    OAuth(&'static str),
    Http(u16, Vec<String>),
    Rpc(i64, String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str(t!("agent-turn-interrupted")),
            Self::TimedOut => f.write_str(t!("agent-mcp-timeout")),
            Self::Disconnected => f.write_str(t!("agent-mcp-disconnected")),
            Self::Invalid => f.write_str(t!("agent-mcp-invalid-response")),
            Self::Start => f.write_str(t!("agent-mcp-start-failed")),
            Self::Settings => f.write_str(t!("agent-mcp-settings-invalid")),
            Self::Credentials => f.write_str(t!("agent-mcp-credentials-missing")),
            Self::SessionExpired => f.write_str(t!("agent-mcp-session-expired")),
            Self::ToolChanged => f.write_str(t!("agent-mcp-tool-changed")),
            Self::Ambiguous => f.write_str(t!("agent-mcp-ambiguous-tool")),
            Self::OAuth(message) => f.write_str(message),
            Self::Http(status, _) if *status == 401 => f.write_str(t!("agent-mcp-auth-needed")),
            Self::Http(403, headers)
                if auth::metadata::bearer_param(headers, "error").as_deref()
                    == Some("insufficient_scope") =>
            {
                f.write_str(t!("agent-mcp-oauth-scope"))
            }
            Self::Http(status, _) => {
                f.write_str(&t!("agent-mcp-http-error", status = status.to_string()))
            }
            Self::Rpc(code, message) => f.write_str(&t!(
                "agent-mcp-rpc-error",
                code = code.to_string(),
                message = message.as_str()
            )),
        }
    }
}

pub(super) fn receive<T>(
    rx: &Receiver<Result<T, Error>>,
    cancel: &Cancel,
    until: Instant,
) -> Result<T, Error> {
    loop {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::TimedOut);
        }
        match rx.recv_timeout(left.min(Duration::from_millis(80))) {
            Ok(value) => return value,
            Err(RecvTimeoutError::Disconnected) => return Err(Error::Disconnected),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

pub(super) fn line(reader: &mut impl BufRead, limit: usize) -> Result<Option<String>, Error> {
    let mut bytes = Vec::new();
    let len = reader
        .take(limit as u64 + 1)
        .read_until(b'\n', &mut bytes)
        .map_err(|_| Error::Disconnected)?;
    if len > limit {
        return Err(Error::Invalid);
    }
    if len == 0 {
        return Ok(None);
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| Error::Invalid)
}

/// Take ownership of the pipes. The child is closed when the transport drops.
pub(super) fn spawn(command: &mut Command) -> Result<(AgentProcess, ChildStdout), Error> {
    let mut child = AgentProcess::spawn(command, &Cancel::default()).map_err(|_| Error::Start)?;
    let output = child.child.stdout.take().ok_or(Error::Start)?;
    if let Some(mut stderr) = child.child.stderr.take() {
        // Servers can log secrets, and draining is enough to keep them running.
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut stderr, &mut std::io::sink());
        });
    }
    Ok((child, output))
}

pub(super) struct Stdio {
    outgoing: SyncSender<String>,
    incoming: Receiver<Result<Json, Error>>,
    pub(super) peer: Peer,
    _process: AgentProcess,
}

impl Stdio {
    pub(super) fn open(command: &mut Command) -> Result<Self, Error> {
        let (mut process, output) = spawn(command)?;
        let mut stdin = process.child.stdin.take().ok_or(Error::Start)?;
        let (outgoing, writing) = mpsc::sync_channel::<String>(4);
        let (reading, incoming) = mpsc::sync_channel(8);
        std::thread::spawn(move || {
            for message in writing {
                if writeln!(stdin, "{message}")
                    .and_then(|()| stdin.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        let peer = Peer::default();
        let reader_peer = peer.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(output);
            loop {
                let message = match line(&mut reader, MAX_MESSAGE) {
                    Ok(Some(text)) if text.ends_with('\n') => {
                        Json::parse(&text).ok_or(Error::Invalid)
                    }
                    Ok(None) => break,
                    Ok(Some(_)) => Err(Error::Invalid),
                    Err(error) => Err(error),
                };
                if let Ok(message) = &message {
                    reader_peer.observe(message);
                }
                let invalid = message.is_err();
                if reading.send(message).is_err() || invalid {
                    break;
                }
            }
            reader_peer.close();
        });
        Ok(Self {
            outgoing,
            incoming,
            peer,
            _process: process,
        })
    }

    pub(super) fn send(&self, message: &Json) -> Result<(), Error> {
        self.outgoing
            .try_send(message.compact())
            .map_err(|error| match error {
                TrySendError::Full(_) => Error::TimedOut,
                TrySendError::Disconnected(_) => Error::Disconnected,
            })
    }

    pub(super) fn receive(&self, cancel: &Cancel, until: Instant) -> Result<Json, Error> {
        receive(&self.incoming, cancel, until)
    }
}
