//! Streamable HTTP transport using Winc's system network client.
use super::transport::{self, Error, MAX_MESSAGE, Peer};
use ::http::Uri;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::IpAddr;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};
use winc_editor::shell::{AgentProcess, Cancel};

use super::Json;

pub(super) fn endpoint(text: &str) -> Result<Uri, Error> {
    let uri = text.parse::<Uri>().map_err(|_| Error::Settings)?;
    let authority = uri.authority().ok_or(Error::Settings)?;
    if !matches!(uri.scheme_str(), Some("http" | "https"))
        || authority.host().is_empty()
        || authority.as_str().contains(['@', '%', '\\'])
        || text.contains(['#', '\\'])
    {
        return Err(Error::Settings);
    }
    Ok(uri)
}

pub(super) fn protected_endpoint(uri: &Uri) -> bool {
    uri.scheme_str() == Some("https") || loopback(uri)
}

pub(super) fn loopback(uri: &Uri) -> bool {
    uri.host().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host
                .trim_matches(['[', ']'])
                .parse::<IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    })
}

pub(super) fn origin(uri: &Uri) -> String {
    format!(
        "{}://{}",
        uri.scheme_str().unwrap_or_default(),
        uri.authority().map_or("", ::http::uri::Authority::as_str)
    )
}

pub(super) struct Headers {
    pub(super) status: u16,
    fields: Vec<(String, String)>,
}

impl Headers {
    pub(super) fn is_event_stream(&self) -> bool {
        self.first("content-type")
            .and_then(|value| value.split(';').next())
            .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream"))
    }

    pub(super) fn first(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(given, _)| given.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub(super) fn check(&self) -> Result<(), Error> {
        if (200..300).contains(&self.status) {
            return Ok(());
        }
        let challenge = self
            .fields
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("www-authenticate"))
            .map(|(_, value)| value.clone())
            .collect();
        Err(Error::Http(self.status, challenge))
    }
}

enum Frame {
    Headers(Headers),
    Message(Json),
    Event {
        message: Option<Json>,
        id: Option<String>,
        retry: Option<Duration>,
    },
}

pub(super) struct EventCursor {
    pub(super) id: Option<String>,
    pub(super) retry: Duration,
}

impl Default for EventCursor {
    fn default() -> Self {
        Self {
            id: None,
            retry: Duration::from_secs(1),
        }
    }
}

pub(super) struct Response {
    pub(super) headers: Headers,
    frames: Receiver<Result<Frame, Error>>,
    until: Instant,
    pub(super) peer: Peer,
    _child: AgentProcess,
}

impl Response {
    pub(super) fn message(&self, cancel: &Cancel) -> Result<Json, Error> {
        self.message_before(cancel, self.until)
    }

    pub(super) fn message_before(&self, cancel: &Cancel, until: Instant) -> Result<Json, Error> {
        self.next_message(cancel, until, None)
    }

    pub(super) fn next_message(
        &self,
        cancel: &Cancel,
        until: Instant,
        mut cursor: Option<&mut EventCursor>,
    ) -> Result<Json, Error> {
        loop {
            match transport::receive(&self.frames, cancel, until)? {
                Frame::Message(json) => return Ok(json),
                Frame::Headers(_) => return Err(Error::Invalid),
                Frame::Event { message, id, retry } => {
                    if let Some(cursor) = cursor.as_deref_mut() {
                        if let Some(id) = id {
                            cursor.id = (!id.is_empty()).then_some(id);
                        }
                        if let Some(retry) = retry {
                            cursor.retry = retry;
                        }
                    }
                    if let Some(message) = message {
                        return Ok(message);
                    }
                }
            }
        }
    }
}

pub(super) fn request(
    method: &str,
    uri: &Uri,
    headers: &[(String, String)],
    body: Option<&str>,
    timeout: Duration,
    cancel: &Cancel,
) -> Result<Response, Error> {
    request_with(method, uri, headers, body, timeout, cancel, false)
}

pub(super) fn request_with(
    method: &str,
    uri: &Uri,
    headers: &[(String, String)],
    body: Option<&str>,
    timeout: Duration,
    cancel: &Cancel,
    interactive: bool,
) -> Result<Response, Error> {
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let mut command = crate::web::isolated_curl();
    command
        .args([
            "--silent",
            "--include",
            "--no-buffer",
            "--suppress-connect-headers",
            "--proto",
            "=http,https",
            "--config",
            "-",
        ])
        .args([
            if interactive {
                "--connect-timeout"
            } else {
                "--max-time"
            },
            &timeout.as_secs_f64().to_string(),
        ]);
    if loopback(uri) {
        command.args(["--noproxy", "*"]);
    }
    let mut config = String::new();
    let option = winc_editor::http::curl_option;
    option(&mut config, "url", &uri.to_string());
    option(&mut config, "request", method);
    for (name, value) in headers {
        option(&mut config, "header", &format!("{name}: {value}"));
    }
    if let Some(body) = body {
        option(&mut config, "data-binary", body);
    }
    let until = Instant::now() + timeout;
    let (mut child, stdout) = transport::spawn(&mut command)?;
    let mut stdin = child.child.stdin.take().ok_or(Error::Start)?;
    std::thread::spawn(move || {
        let _ = stdin.write_all(config.as_bytes());
    });
    let (tx, frames) = mpsc::sync_channel(8);
    let peer = Peer::default();
    let reader_peer = peer.clone();
    std::thread::spawn(move || {
        if let Err(error) = read_response(BufReader::new(stdout), &tx, &reader_peer) {
            let _ = tx.send(Err(error));
        }
        reader_peer.close();
    });
    match transport::receive(&frames, cancel, until)? {
        Frame::Headers(headers) => Ok(Response {
            headers,
            frames,
            until,
            peer,
            _child: child,
        }),
        Frame::Message(_) | Frame::Event { .. } => Err(Error::Invalid),
    }
}

pub(super) fn json(
    method: &str,
    uri: &Uri,
    body: Option<(&str, &str)>,
    timeout: Duration,
    cancel: &Cancel,
) -> Result<Json, Error> {
    let mut headers = vec![("Accept".into(), "application/json".into())];
    if let Some((mime, _)) = body {
        headers.push(("Content-Type".into(), mime.into()));
    }
    let reply = request(
        method,
        uri,
        &headers,
        body.map(|(_, data)| data),
        timeout,
        cancel,
    )?;
    reply.headers.check()?;
    reply.message(cancel)
}

fn read_response(
    mut reader: impl BufRead,
    tx: &SyncSender<Result<Frame, Error>>,
    peer: &Peer,
) -> Result<(), Error> {
    let headers = read_headers(&mut reader)?;
    let streaming = headers.is_event_stream();
    let body = (200..300).contains(&headers.status) && !matches!(headers.status, 202 | 204);
    if tx.send(Ok(Frame::Headers(headers))).is_err() || !body {
        return Ok(());
    }
    if streaming {
        return read_sse(&mut reader, tx, peer);
    }
    let mut bytes = Vec::new();
    reader
        .take(MAX_MESSAGE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Disconnected)?;
    let json = std::str::from_utf8(&bytes)
        .ok()
        .filter(|s| s.len() <= MAX_MESSAGE)
        .and_then(Json::parse)
        .ok_or(Error::Invalid)?;
    peer.observe(&json);
    let _ = tx.send(Ok(Frame::Message(json)));
    Ok(())
}

fn read_headers(reader: &mut impl BufRead) -> Result<Headers, Error> {
    const HEADER_LIMIT: usize = 64 << 10;
    let mut left = HEADER_LIMIT;
    loop {
        let line = transport::line(reader, left)?.ok_or(Error::Disconnected)?;
        left = left.saturating_sub(line.len());
        let status = line
            .strip_prefix("HTTP/")
            .and_then(|part| part.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .filter(|s| (100..=599).contains(s))
            .ok_or(Error::Invalid)?;
        let mut fields = Vec::new();
        loop {
            let line = transport::line(reader, left)?.ok_or(Error::Invalid)?;
            left = left.saturating_sub(line.len());
            if line.trim_end_matches(['\r', '\n']).is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                fields.push((name.to_owned(), value.trim().to_owned()));
            }
        }
        if status >= 200 {
            return Ok(Headers { status, fields });
        }
    }
}

fn read_sse(
    reader: &mut impl BufRead,
    tx: &SyncSender<Result<Frame, Error>>,
    peer: &Peer,
) -> Result<(), Error> {
    let mut data = String::new();
    let mut id = None;
    let mut retry = None;
    while let Some(line) = transport::line(reader, MAX_MESSAGE)? {
        let line = line.trim_end_matches(['\r', '\n']);
        if let Some(value) = line.strip_prefix("data:") {
            let value = value.strip_prefix(' ').unwrap_or(value);
            if data.len().saturating_add(value.len()) >= MAX_MESSAGE {
                return Err(Error::Invalid);
            }
            data.push_str(value);
            data.push('\n');
        } else if let Some(value) = line.strip_prefix("id:") {
            let value = value.strip_prefix(' ').unwrap_or(value);
            if value.len() <= 1024 && !value.chars().any(char::is_control) {
                id = Some(value.to_owned());
            }
        } else if let Some(value) = line.strip_prefix("retry:") {
            let value = value.strip_prefix(' ').unwrap_or(value);
            if value.bytes().all(|byte| byte.is_ascii_digit()) {
                retry = value
                    .parse::<u64>()
                    .ok()
                    .map(Duration::from_millis)
                    .or(retry);
            }
        } else if line.is_empty() {
            let message = if data.trim().is_empty() {
                None
            } else {
                let message = Json::parse(&data).ok_or(Error::Invalid)?;
                peer.observe(&message);
                Some(message)
            };
            if (message.is_some() || id.is_some() || retry.is_some())
                && tx
                    .send(Ok(Frame::Event {
                        message,
                        id: id.take(),
                        retry: retry.take(),
                    }))
                    .is_err()
            {
                return Ok(());
            }
            data.clear();
        }
    }
    if retry.is_some() {
        let _ = tx.send(Ok(Frame::Event {
            message: None,
            id: None,
            retry,
        }));
    }
    Ok(())
}
