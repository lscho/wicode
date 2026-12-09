//! An ephemeral local redirect receives one matching OAuth response.
use super::{Cancel, Duration, Error, random, secret, t};
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Instant;

const PATH: &str = "/oauth/callback";
const POLL: Duration = Duration::from_millis(80);
const MAX_HEADER: usize = 16 << 10;

pub(super) struct Callback {
    listener: TcpListener,
    address: SocketAddr,
    start: String,
}

impl Callback {
    pub(super) fn bind() -> Result<Self, Error> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .or_else(|_| TcpListener::bind("[::1]:0"))
            .map_err(|_| listener_error())?;
        let address = listener.local_addr().map_err(|_| listener_error())?;
        listener
            .set_nonblocking(true)
            .map_err(|_| listener_error())?;
        Ok(Self {
            listener,
            address,
            start: format!("/oauth/start/{}", random()?),
        })
    }

    pub(super) fn redirect(&self) -> String {
        format!("http://{}{PATH}", self.address)
    }

    pub(super) fn launch(&self) -> String {
        format!("http://{}{}", self.address, self.start)
    }

    pub(super) fn wait(
        self,
        authorization: &str,
        state: &str,
        issuer: &str,
        expect_issuer: bool,
        cancel: &Cancel,
    ) -> Result<String, Error> {
        let until = Instant::now() + Duration::from_secs(300);
        let authority = self.address.to_string();
        let mut opened = false;
        while !cancel.is_cancelled() {
            if Instant::now() >= until {
                return Err(Error::OAuth(t!("agent-mcp-login-timeout")));
            }
            let mut stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(POLL);
                    continue;
                }
                Err(_) => return Err(listener_error()),
            };
            let target = read_head(&mut stream, cancel)
                .and_then(|head| request_path(&head, &authority).map(str::to_owned));
            let _ = stream.set_write_timeout(Some(POLL));
            if !opened && target.as_deref() == Some(&self.start) {
                // System URL launchers receive only the one-time loopback address.
                opened = write!(stream, "HTTP/1.1 302 Found\r\nLocation: {authorization}\r\nContent-Length: 0\r\n{RESPONSE_HEADERS}\r\n").is_ok();
                continue;
            }
            let response = target
                .as_deref()
                .and_then(|path| parse(path, state, issuer, expect_issuer));
            let (status, message) = match &response {
                Some(Ok(_)) => ("200 OK", t!("agent-mcp-oauth-callback-ok")),
                Some(Err(_)) => ("400 Bad Request", t!("agent-mcp-login-failed")),
                None => ("404 Not Found", "Unknown OAuth callback."),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n{RESPONSE_HEADERS}\r\n{message}",
                message.len()
            );
            if let Some(result) = response {
                return result;
            }
        }
        Err(Error::Cancelled)
    }
}

const RESPONSE_HEADERS: &str =
    "Connection: close\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n";

fn listener_error() -> Error {
    Error::OAuth(t!("agent-mcp-oauth-loopback"))
}

fn read_head(stream: &mut TcpStream, cancel: &Cancel) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(POLL)).ok()?;
    let until = Instant::now() + Duration::from_secs(1);
    let mut head = Vec::new();
    let mut bytes = [0; 1024];
    while head.len() < MAX_HEADER && Instant::now() < until && !cancel.is_cancelled() {
        match stream.read(&mut bytes) {
            Ok(0) => return None,
            Ok(n) => {
                head.extend_from_slice(&bytes[..n]);
                if let Some(end) = head.windows(4).position(|part| part == b"\r\n\r\n") {
                    head.truncate(end);
                    return String::from_utf8(head).ok();
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(_) => return None,
        }
    }
    None
}

fn request_path<'a>(head: &'a str, authority: &str) -> Option<&'a str> {
    let mut lines = head.lines();
    let mut request = lines.next()?.split_whitespace();
    if request.next()? != "GET" {
        return None;
    }
    let target = request.next()?;
    if !matches!(request.next(), Some("HTTP/1.1" | "HTTP/1.0")) || request.next().is_some() {
        return None;
    }
    let mut hosts = lines.filter_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("host").then_some(value.trim())
    });
    (hosts.next()? == authority && hosts.next().is_none()).then_some(target)
}

fn parse(
    target: &str,
    state: &str,
    issuer: &str,
    expect_issuer: bool,
) -> Option<Result<String, Error>> {
    let (path, query) = target.split_once('?')?;
    if path != PATH {
        return None;
    }
    let fields = params(query)?;
    if fields.get("state")?.as_str() != state
        || fields
            .get("iss")
            .map(String::as_str)
            .map_or(expect_issuer, |given| given != issuer)
    {
        return None;
    }
    if fields.contains_key("error") {
        return Some(Err(Error::OAuth(t!("agent-mcp-login-failed"))));
    }
    fields
        .get("code")
        .and_then(|value| secret(value))
        .map(|code| Ok(code.to_owned()))
}

pub(super) fn params(query: &str) -> Option<BTreeMap<String, String>> {
    let mut fields = BTreeMap::new();
    for pair in query.split('&').filter(|part| !part.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if fields.insert(decode(key)?, decode(value)?).is_some() {
            return None;
        }
    }
    Some(fields)
}

fn decode(what: &str) -> Option<String> {
    let mut bytes = what.bytes();
    let mut result = Vec::with_capacity(what.len());
    let digit = |b| (b as char).to_digit(16).map(|n| n as u8);
    while let Some(b) = bytes.next() {
        result.push(match b {
            b'+' => b' ',
            b'%' => digit(bytes.next()?)? << 4 | digit(bytes.next()?)?,
            _ => b,
        });
    }
    String::from_utf8(result)
        .ok()
        .filter(|s| !s.chars().any(char::is_control))
}
