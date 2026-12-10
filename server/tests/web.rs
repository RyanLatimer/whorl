use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct TestServer {
    child: Child,
    port: u16,
    root: PathBuf,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn start(web: &Path) -> TestServer {
    let n = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("whorl-server-web-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let bin = env!("CARGO_BIN_EXE_whorl-server");
    for _ in 0..20 {
        let port = free_port();
        let mut child = Command::new(bin)
            .args([
                "--data",
                data.to_str().unwrap(),
                "--web",
                web.to_str().unwrap(),
                "--port",
                &port.to_string(),
                "--listen",
                "127.0.0.1",
            ])
            .env_remove("WHORL_DATA")
            .env_remove("WHORL_PORT")
            .env_remove("WHORL_LISTEN")
            .env_remove("WHORL_WEB")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if child.try_wait().unwrap().is_none() && TcpStream::connect(("127.0.0.1", port)).is_ok()
            {
                std::thread::sleep(Duration::from_millis(50));
                if child.try_wait().unwrap().is_none() {
                    return TestServer { child, port, root };
                }
            }
            if child.try_wait().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    panic!("server did not start");
}

struct Response {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn request(port: u16, method: &str, path: &str, headers: &[(&str, &str)]) -> Response {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("response headers");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.lines();
    let status: u16 = lines.next().unwrap().split_whitespace().nth(1).unwrap().parse().unwrap();
    let mut map = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            map.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let mut body = raw[split + 4..].to_vec();
    if map.get("transfer-encoding").is_some_and(|v| v.contains("chunked")) {
        let mut out = Vec::new();
        let mut rest = body.as_slice();
        while let Some(end) = rest.windows(2).position(|w| w == b"\r\n") {
            let size = usize::from_str_radix(std::str::from_utf8(&rest[..end]).unwrap().trim(), 16)
                .unwrap_or(0);
            if size == 0 {
                break;
            }
            out.extend_from_slice(&rest[end + 2..end + 2 + size]);
            rest = &rest[end + 2 + size + 2..];
        }
        body = out;
    }
    Response {
        status,
        headers: map,
        body,
    }
}

/// A web folder where some files have precompressed copies beside them,
/// marked so a test can tell which copy was served.
fn web_dir(tag: &str) -> PathBuf {
    let n = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let web = std::env::temp_dir().join(format!("whorl-web-{}-{tag}-{n}", std::process::id()));
    std::fs::create_dir_all(&web).unwrap();
    let put = |name: &str, body: &[u8]| {
        std::fs::write(web.join(name), body).unwrap();
        // The compressed copies get recognisable bodies.
        std::fs::write(web.join(format!("{name}.br")), [b"br:", body].concat()).unwrap();
        std::fs::write(web.join(format!("{name}.gz")), [b"gz:", body].concat()).unwrap();
    };
    put("index.html", b"<html>whorl</html>\n");
    put("app.abcdef12.js", b"js();\n");
    put("app_bg.0123abcd.wasm", b"\0asm\x01\0\0\0wasm");
    put("sw.js", b"self.addEventListener('fetch',()=>{});\n");
    std::fs::write(web.join("plain.txt"), b"plain\n").unwrap();
    web
}

#[test]
fn encodings_and_cache_headers() {
    let web = web_dir("enc");
    let server = start(&web);
    let port = server.port;
    let wasm = "/app_bg.0123abcd.wasm";

    // Brotli is preferred when accepted, with the headers that go with it.
    let br = request(port, "GET", wasm, &[("Accept-Encoding", "gzip, br")]);
    assert_eq!(br.status, 200);
    assert_eq!(br.headers.get("content-encoding").map(String::as_str), Some("br"));
    assert!(br.body.starts_with(b"br:"));
    assert_eq!(
        br.headers.get("vary").map(String::as_str),
        Some("Accept-Encoding")
    );
    assert_eq!(
        br.headers.get("content-type").map(String::as_str),
        Some("application/wasm")
    );
    assert!(
        br.headers
            .get("cache-control")
            .is_some_and(|v| v.contains("immutable") && v.contains("max-age=31536000")),
        "{:?}",
        br.headers.get("cache-control")
    );
    let etag = br.headers.get("etag").unwrap().clone();
    assert!(etag.starts_with('"') && etag.ends_with('"'));

    // Gzip when brotli is not accepted, and identity when neither is.
    let gz = request(port, "GET", wasm, &[("Accept-Encoding", "gzip")]);
    assert_eq!(gz.headers.get("content-encoding").map(String::as_str), Some("gzip"));
    assert!(gz.body.starts_with(b"gz:"));
    assert_ne!(gz.headers.get("etag"), br.headers.get("etag"));
    let raw = request(port, "GET", wasm, &[]);
    assert_eq!(raw.headers.get("content-encoding"), None);
    assert_eq!(raw.body, b"\0asm\x01\0\0\0wasm");
    assert_eq!(raw.headers.get("vary").map(String::as_str), Some("Accept-Encoding"));

    // q=0 refuses an encoding, and a wildcard accepts either.
    let refused = request(port, "GET", wasm, &[("Accept-Encoding", "br;q=0, gzip")]);
    assert_eq!(refused.headers.get("content-encoding").map(String::as_str), Some("gzip"));
    let star = request(port, "GET", wasm, &[("Accept-Encoding", "*")]);
    assert_eq!(star.headers.get("content-encoding").map(String::as_str), Some("br"));
    let none = request(port, "GET", wasm, &[("Accept-Encoding", "br;q=0, gzip;q=0")]);
    assert_eq!(none.headers.get("content-encoding"), None);

    // A file with no compressed copy beside it is served plain.
    let plain = request(port, "GET", "/plain.txt", &[("Accept-Encoding", "br, gzip")]);
    assert_eq!(plain.status, 200);
    assert_eq!(plain.headers.get("content-encoding"), None);
    assert_eq!(plain.body, b"plain\n");

    // index.html revalidates instead of being cached forever.
    let index = request(port, "GET", "/", &[("Accept-Encoding", "gzip")]);
    assert_eq!(index.status, 200);
    assert_eq!(
        index.headers.get("cache-control").map(String::as_str),
        Some("no-cache")
    );
    let js = request(port, "GET", "/app.abcdef12.js", &[]);
    assert!(
        js.headers
            .get("cache-control")
            .is_some_and(|v| v.contains("immutable")),
        "{:?}",
        js.headers.get("cache-control")
    );
    let sw = request(port, "GET", "/sw.js", &[]);
    assert_eq!(sw.headers.get("cache-control").map(String::as_str), Some("no-cache"));

    // HEAD answers carry the headers and no body.
    let head = request(port, "HEAD", wasm, &[("Accept-Encoding", "br")]);
    assert_eq!(head.status, 200);
    assert!(head.body.is_empty());
    assert_eq!(head.headers.get("etag"), Some(&etag));
    assert_eq!(
        head.headers.get("content-length").map(String::as_str),
        br.headers.get("content-length").map(String::as_str)
    );

    // Errors keep their shapes.
    assert_eq!(request(port, "GET", "/nope.js", &[]).status, 404);
    assert_eq!(request(port, "GET", "/../Cargo.toml", &[]).status, 400);
    assert_eq!(request(port, "POST", wasm, &[]).status, 405);

    let _ = std::fs::remove_dir_all(&web);
}

#[test]
fn etag_revalidation() {
    let web = web_dir("etag");
    let server = start(&web);
    let port = server.port;

    let first = request(port, "GET", "/", &[("Accept-Encoding", "gzip")]);
    assert_eq!(first.status, 200);
    let etag = first.headers.get("etag").unwrap().clone();

    // The same ETag (weak or strong) gets a 304 with no body.
    for sent in [etag.clone(), format!("W/{etag}"), "*".to_owned()] {
        let again = request(
            port,
            "GET",
            "/",
            &[("Accept-Encoding", "gzip"), ("If-None-Match", &sent)],
        );
        assert_eq!(again.status, 304, "{sent}");
        assert!(again.body.is_empty(), "{sent}");
        assert_eq!(again.headers.get("etag"), Some(&etag));
        assert_eq!(
            again.headers.get("cache-control").map(String::as_str),
            Some("no-cache")
        );
    }

    // A different ETag gets the file again.
    let stale = request(
        port,
        "GET",
        "/",
        &[("Accept-Encoding", "gzip"), ("If-None-Match", "\"old\"")],
    );
    assert_eq!(stale.status, 200);
    assert!(stale.body.starts_with(b"gz:"));

    // Changing the file changes the ETag.
    std::fs::write(web.join("index.html"), b"<html>new</html>\n").unwrap();
    let changed = request(port, "GET", "/", &[]);
    assert_eq!(changed.status, 200);
    assert_ne!(changed.headers.get("etag"), Some(&etag));

    let _ = std::fs::remove_dir_all(&web);
}
