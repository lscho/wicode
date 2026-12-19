//! Loopback model shared by the built-in and native runtime integration tests.
use super::Json;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

fn body(conn: &TcpStream) -> String {
    conn.set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut reader = BufReader::new(conn);
    let mut len = None;
    let mut zipped = false;
    for line in (&mut reader).lines() {
        let line = line.unwrap().to_ascii_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(n) = line.strip_prefix("content-length:") {
            len = n.trim().parse().ok();
        }
        zipped |= line.trim() == "content-encoding: gzip";
    }
    let mut bytes = vec![0; len.expect("expected model request content length")];
    reader.read_exact(&mut bytes).unwrap();
    if zipped {
        let mut gzip = Command::new("gzip")
            .arg("-dc")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = gzip.stdin.take().unwrap();
        let output = std::thread::scope(|scope| {
            scope.spawn(move || input.write_all(&bytes).unwrap());
            gzip.wait_with_output().unwrap()
        });
        assert!(output.status.success());
        bytes = output.stdout;
    }
    String::from_utf8(bytes).unwrap()
}

pub(super) fn serve_requests(
    listener: TcpListener,
    stop: mpsc::Receiver<()>,
    mut respond: impl FnMut(&mut TcpStream, String),
) {
    listener.set_nonblocking(true).unwrap();
    let mut pending = Vec::new();
    while stop.try_recv() == Err(mpsc::TryRecvError::Empty) {
        match listener.accept() {
            Ok((conn, _)) => {
                conn.set_nonblocking(true).unwrap();
                pending.push(conn);
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) => panic!("{e}"),
        }
        // Clients can open an idle socket before sending a request on another.
        // Read a full request in blocking mode once its first byte is available.
        pending.retain_mut(|conn| match conn.peek(&mut [0]) {
            Ok(0) => false,
            Ok(_) => {
                conn.set_nonblocking(false).unwrap();
                let request = body(conn);
                respond(conn, request);
                false
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => true,
            Err(e) if e.kind() == ErrorKind::ConnectionReset => false,
            Err(e) => panic!("{e}"),
        });
        std::thread::sleep(Duration::from_millis(3));
    }
}

pub(super) fn send(conn: &mut TcpStream, delta: &Json, tokens: usize, finished: bool) {
    let mut data = format!(
        "data: {{\"choices\":[{{\"delta\":{}}}]}}\n\ndata: {{\"choices\":[],\"usage\":{{\"total_tokens\":{tokens}}}}}\n\n",
        delta.compact(),
    );
    if finished {
        data.push_str("data: [DONE]\n\n");
    }
    write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}", data.len()).unwrap();
}

pub(super) fn answer(text: &str) -> Json {
    Json::object([("content", Json::String(text.into()))])
}

pub(super) fn calls(calls: &[(&str, &str, &str)]) -> Json {
    Json::object([(
        "tool_calls",
        Json::Array(
            calls
                .iter()
                .enumerate()
                .map(|(index, (id, name, args))| {
                    Json::object([
                        ("id", Json::String((*id).into())),
                        ("index", Json::Number(index as f64)),
                        (
                            "function",
                            Json::object([
                                ("name", Json::String((*name).into())),
                                ("arguments", Json::String((*args).into())),
                            ]),
                        ),
                    ])
                })
                .collect(),
        ),
    )])
}
