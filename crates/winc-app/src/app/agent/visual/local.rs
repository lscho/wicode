//! A single-use origin for automatic previews. Chrome sends HTTP requests (including
//! loopback) here. Never forward requests, resolve destinations or open a tunnel.
use super::*;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};

const HEADERS: &str = "Connection: close\r\nCache-Control: no-store\r\n\
    X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n\
    Content-Security-Policy: default-src 'self' data: blob:; \
    script-src 'self' 'unsafe-inline' 'unsafe-eval' blob:; style-src 'self' 'unsafe-inline'; \
    connect-src 'self' data: blob:; frame-src 'none'; object-src 'none'; \
    base-uri 'none'; form-action 'none'; worker-src 'none'\r\n";

pub(super) fn screenshot(
    files: &Files,
    path: &Path,
    page: &[u8],
    width: usize,
    height: usize,
    cancel: &Cancel,
) -> Result<Vec<u8>, String> {
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let origin = format!("http://{:032x}.invalid/", u128::from_le_bytes(nonce));
    let uri = winc_lsp::path_uri(format!("/{}", path.display()).as_bytes())
        .ok_or("Invalid preview path")?;
    let url = format!(
        "{origin}{}",
        uri.strip_prefix("file:///").ok_or("Invalid URL")?
    );
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let mut served = false;
    let png = render_url(
        &url,
        width,
        height,
        cancel,
        |cmd| {
            cmd.arg(format!("--proxy-server=http://{address}")).args([
                "--proxy-bypass-list=<-loopback>",
                "--disable-quic",
                "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
                "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
            ]);
        },
        || {
            // Bound work per poll so timeout and cancellation stay effective.
            for _ in 0..4 {
                let mut stream = match listener.accept() {
                    Ok((s, _)) => s,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) => return Err(e.to_string()),
                };
                if cancel.is_cancelled() {
                    return Err("Cancelled".into());
                }
                let requested = request(&mut stream).and_then(|line| target(&line, &origin));
                if let Some(rel) = requested {
                    if rel == path {
                        served |= send(&mut stream, "text/html", page).is_ok();
                        continue;
                    }
                    if let Some(mime) = asset_type(&rel)
                        && permissions::project_asset(files, &rel)
                        && let Ok(bytes) = files.visual_bytes(&rel)
                    {
                        let _ = send(&mut stream, mime, &bytes);
                        continue;
                    }
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
            Ok(())
        },
    )?;
    if !served {
        return Err("Browser did not load the project page".into());
    }
    Ok(png)
}

fn request(stream: &mut TcpStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(100)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_millis(300)))
        .ok()?;
    let start = Instant::now();
    let mut bytes = [0; 8192];
    let mut len = 0;
    while start.elapsed() < Duration::from_millis(200) {
        let n = stream.read(&mut bytes[len..]).ok()?;
        if n == 0 {
            return None;
        }
        len += n;
        if bytes[..len].windows(4).any(|s| s == b"\r\n\r\n") {
            return Some(
                std::str::from_utf8(&bytes[..len])
                    .ok()?
                    .lines()
                    .next()?
                    .to_owned(),
            );
        }
    }
    None
}

fn target(line: &str, origin: &str) -> Option<PathBuf> {
    let url = line.strip_prefix("GET ")?.strip_suffix(" HTTP/1.1")?;
    let path = url.strip_prefix(origin)?.split('?').next()?;
    let path = crate::app::preview::markdown::percent_decode(path);
    files::relative(&path).ok()
}

fn send(stream: &mut TcpStream, mime: &str, bytes: &[u8]) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\n{HEADERS}Content-Type: {mime}\r\nContent-Length: {}\r\n\r\n",
        bytes.len()
    )?;
    stream.write_all(bytes)
}

fn asset_type(path: &Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "css" => "text/css",
            "js" | "mjs" => "text/javascript",
            "png" => "image/png",
            "gif" => "image/gif",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "svg" => "image/svg+xml",
            "avif" => "image/avif",
            "ico" => "image/x-icon",
            "woff" => "font/woff",
            "woff2" => "font/woff2",
            "ttf" => "font/ttf",
            "otf" => "font/otf",
            "glb" => "model/gltf-binary",
            "gltf" => "model/gltf+json",
            "wasm" => "application/wasm",
            _ => return None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_previews_local_get_requests_are_served() {
        let origin = "http://unique.invalid/";
        for line in [
            "CONNECT example.com:443 HTTP/1.1",
            "GET http://localhost:8000/x.png HTTP/1.1",
            "GET http://unique.invalid.example/x.png HTTP/1.1",
            "GET http://unique.invalid/%2e%2e/x.png HTTP/1.1",
            "GET http://unique.invalid/%2Fetc/passwd HTTP/1.1",
            "POST http://unique.invalid/x.js HTTP/1.1",
        ] {
            assert_eq!(target(line, origin), None);
        }
        assert_eq!(
            target(
                "GET http://unique.invalid/test%20file.js?x HTTP/1.1",
                origin
            )
            .unwrap(),
            Path::new("test file.js")
        );
        assert!(asset_type(Path::new("credentials.json")).is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires local Chrome and a loopback listener"]
    fn automatic_preview_uses_local_modules_and_does_not_contact_loopback() {
        let trap = TcpListener::bind("127.0.0.1:0").unwrap();
        trap.set_nonblocking(true).unwrap();
        let root = tempfile::tempdir().unwrap();
        let files = Files::open(root.path(), Default::default()).unwrap();
        let path = Path::new("test 页面 #1.html");
        let page = format!(
            r#"<!doctype html><meta charset="utf-8"><body>
        <img src="http://{}/test.png"><script type=module src="./test.js"></script>"#,
            trap.local_addr().unwrap()
        );
        std::fs::write(root.path().join(path), &page).unwrap();
        std::fs::write(
            root.path().join("test.js"),
            "document.body.style.background = 'rgb(34, 83, 165)'",
        )
        .unwrap();
        let png = screenshot(&files, path, page.as_bytes(), 640, 400, &Cancel::default()).unwrap();
        let pixels = winc_preview::image::load_bytes(&png)
            .unwrap()
            .render(640, 400);
        assert_eq!(
            &pixels.rgba[4 * 640 * 200..4 * 640 * 200 + 3],
            &[34, 83, 165]
        );
        assert_eq!(trap.accept().unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
}
