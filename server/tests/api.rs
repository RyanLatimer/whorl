use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

struct TestServer {
    child: Child,
    port: u16,
    root: PathBuf,
    token: String,
    keep: bool,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn start(web: Option<&Path>) -> TestServer {
    let n = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("whorl-server-test-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data = root.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let bin = env!("CARGO_BIN_EXE_whorl-server");

    let added = Command::new(bin)
        .args([
            "--data",
            data.to_str().unwrap(),
            "add-device",
            "Test laptop",
        ])
        .env_remove("WHORL_DATA")
        .env_remove("WHORL_PORT")
        .env_remove("WHORL_LISTEN")
        .env_remove("WHORL_WEB")
        .output()
        .unwrap();
    assert!(
        added.status.success(),
        "add-device failed: {}",
        String::from_utf8_lossy(&added.stderr)
    );
    let token = String::from_utf8(added.stdout).unwrap().trim().to_owned();
    assert!(!token.is_empty());
    assert!(token.chars().all(|c| c.is_ascii_hexdigit()));

    let port = free_port();
    let mut command = Command::new(bin);
    command
        .args([
            "--data",
            data.to_str().unwrap(),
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
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(web) = web {
        command.args(["--web", web.to_str().unwrap()]);
    }
    let mut child = command.spawn().unwrap();
    // Wait until it accepts connections (or dies trying).
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        if let Some(status) = child.try_wait().unwrap() {
            let mut stderr = String::new();
            if let Some(mut pipe) = child.stderr.take() {
                let _ = pipe.read_to_string(&mut stderr);
            }
            panic!("server exited with {status}: {stderr}");
        }
        assert!(Instant::now() < deadline, "server did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Keep the temp dir if a web dir inside the root is in use by the caller;
    // callers pass a web dir under root before starting.
    TestServer {
        child,
        port,
        root,
        token,
        keep: false,
    }
}

struct Response {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl Response {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

fn request(
    port: u16,
    method: &str,
    path: &str,
    token: Option<&str>,
    base: Option<&str>,
    body: &[u8],
) -> Response {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
    if let Some(token) = token {
        req.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    if let Some(base) = base {
        req.push_str(&format!("X-Base: {base}\r\n"));
    }
    if !body.is_empty() || method == "PUT" {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("response headers");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.lines();
    let status: u16 = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let mut body = raw[split + 4..].to_vec();
    if headers
        .get("transfer-encoding")
        .is_some_and(|v| v.contains("chunked"))
    {
        body = decode_chunked(&body);
    }
    Response {
        status,
        headers,
        body,
    }
}

fn decode_chunked(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = data;
    while let Some(end) = rest.windows(2).position(|w| w == b"\r\n") {
        let size = usize::from_str_radix(std::str::from_utf8(&rest[..end]).unwrap().trim(), 16)
            .unwrap_or(0);
        if size == 0 {
            break;
        }
        let start = end + 2;
        out.extend_from_slice(&rest[start..start + size]);
        rest = &rest[start + size + 2..];
    }
    out
}

#[test]
fn sync_flow() {
    let server = start(None);
    let auth = Some(server.token.as_str());
    let port = server.port;
    let day = b"# Sunday\n\nWalked to work.\n";
    let day_hash = sha256_hex(day);

    // Auth: no token and a wrong token both get 401.
    assert_eq!(
        request(port, "GET", "/api/vaults", None, None, b"").status,
        401
    );
    assert_eq!(
        request(port, "GET", "/api/vaults", Some("nope"), None, b"").status,
        401
    );
    assert_eq!(
        request(
            port,
            "GET",
            "/api/v/Journal/changes?since=0",
            None,
            None,
            b""
        )
        .status,
        401
    );

    // An unknown vault is empty, with rev 0.
    let empty = request(
        port,
        "GET",
        "/api/v/Unknown/changes?since=0",
        auth,
        None,
        b"",
    );
    assert_eq!(empty.status, 200);
    assert_eq!(empty.json(), serde_json::json!({ "rev": 0, "files": [] }));

    // Put a new file.
    let put = request(
        port,
        "PUT",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth,
        Some("none"),
        day,
    );
    assert_eq!(put.status, 200, "{}", put.text());
    assert_eq!(
        put.json(),
        serde_json::json!({ "rev": 1, "hash": day_hash })
    );

    // Vaults lists it, and the file is a plain vault on disk.
    let vaults = request(port, "GET", "/api/vaults", auth, None, b"");
    assert_eq!(vaults.json(), serde_json::json!({ "vaults": ["Journal"] }));
    let on_disk = server.root.join("data/vaults/Journal/2026-12-07.whorl");
    assert_eq!(std::fs::read(&on_disk).unwrap(), day);

    // A put with a stale base gets 409 with the current hash.
    let stale = request(
        port,
        "PUT",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth,
        Some("none"),
        b"other text\n",
    );
    assert_eq!(stale.status, 409);
    assert_eq!(stale.json(), serde_json::json!({ "hash": day_hash }));

    // The same bytes again make no new rev.
    let same = request(
        port,
        "PUT",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth,
        Some(&day_hash),
        day,
    );
    assert_eq!(same.status, 200);
    assert_eq!(same.json()["rev"], 1);
    let since_one = request(
        port,
        "GET",
        "/api/v/Journal/changes?since=1",
        auth,
        None,
        b"",
    );
    assert_eq!(
        since_one.json(),
        serde_json::json!({ "rev": 1, "files": [] })
    );

    // Get returns the bytes and X-Hash.
    let got = request(
        port,
        "GET",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth,
        None,
        b"",
    );
    assert_eq!(got.status, 200);
    assert_eq!(got.body, day);
    assert_eq!(
        got.headers.get("x-hash").map(String::as_str),
        Some(day_hash.as_str())
    );

    // Changes since 0 has the one entry.
    let changes = request(
        port,
        "GET",
        "/api/v/Journal/changes?since=0",
        auth,
        None,
        b"",
    );
    assert_eq!(
        changes.json(),
        serde_json::json!({
            "rev": 1,
            "files": [{ "path": "2026-12-07.whorl", "hash": day_hash, "rev": 1 }]
        })
    );

    // Delete with a stale base gets 409.
    let bad_delete = request(
        port,
        "DELETE",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth,
        Some("none"),
        b"",
    );
    assert_eq!(bad_delete.status, 409);

    // Delete moves the file to trash and logs a tombstone.
    let deleted = request(
        port,
        "DELETE",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth,
        Some(&day_hash),
        b"",
    );
    assert_eq!(deleted.status, 200, "{}", deleted.text());
    assert_eq!(
        deleted.json(),
        serde_json::json!({ "rev": 2, "hash": null })
    );
    assert!(!on_disk.exists());
    let trashed = server
        .root
        .join("data/vaults/Journal/.sync/trash/2026-12-07.whorl");
    assert_eq!(std::fs::read(&trashed).unwrap(), day);

    let gone = request(
        port,
        "GET",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth,
        None,
        b"",
    );
    assert_eq!(gone.status, 404);
    let tombstone = request(
        port,
        "GET",
        "/api/v/Journal/changes?since=1",
        auth,
        None,
        b"",
    );
    assert_eq!(
        tombstone.json(),
        serde_json::json!({
            "rev": 2,
            "files": [{ "path": "2026-12-07.whorl", "hash": null, "rev": 2 }]
        })
    );

    // Traversal and non-syncing paths are rejected, and nothing escapes the vault.
    for path in [
        "/api/v/Journal/file/%2e%2e%2fevil.whorl",
        "/api/v/Journal/file/..%5cevil.whorl",
        "/api/v/Journal/file/Notes/../../evil.whorl",
        "/api/v/Journal/file/.history/2026-12-07.whorl",
        "/api/v/Journal/file/.sync/log",
        "/api/v/Journal/file/notes.txt",
        "/api/v/Journal/file/%2fetc%2fpasswd.whorl",
    ] {
        let r = request(port, "PUT", path, auth, Some("none"), b"evil\n");
        assert_eq!(r.status, 400, "{path}: {}", r.text());
    }
    assert!(!server.root.join("data/vaults/evil.whorl").exists());
    assert!(!server.root.join("data/evil.whorl").exists());
    assert!(!server.root.join("evil.whorl").exists());
    // The log itself is untouched by the rejected puts.
    let log = std::fs::read_to_string(server.root.join("data/vaults/Journal/.sync/log")).unwrap();
    assert_eq!(log.lines().count(), 2);
}

#[test]
fn nested_and_attachment_paths() {
    let server = start(None);
    let auth = Some(server.token.as_str());
    let port = server.port;
    // Percent-encoded slashes and spaces in one segment.
    let note = b"# Bread\n";
    let put = request(
        port,
        "PUT",
        "/api/v/My%20Vault/file/Notes%2FBread%20roll.whorl",
        auth,
        Some("none"),
        note,
    );
    assert_eq!(put.status, 200, "{}", put.text());
    let got = request(
        port,
        "GET",
        "/api/v/My%20Vault/file/Notes/Bread%20roll.whorl",
        auth,
        None,
        b"",
    );
    assert_eq!(got.status, 200);
    assert_eq!(got.body, note);

    let pic = b"\x89PNG fake bytes";
    let put = request(
        port,
        "PUT",
        "/api/v/My%20Vault/file/Attachments/cat.png",
        auth,
        Some("none"),
        pic,
    );
    assert_eq!(put.status, 200, "{}", put.text());
    let vaults = request(port, "GET", "/api/vaults", auth, None, b"");
    assert_eq!(vaults.json(), serde_json::json!({ "vaults": ["My Vault"] }));
    let changes = request(
        port,
        "GET",
        "/api/v/My%20Vault/changes?since=0",
        auth,
        None,
        b"",
    );
    assert_eq!(changes.json()["files"].as_array().unwrap().len(), 2);
}

#[test]
fn static_web_and_missing_web() {
    // With a web folder: / serves index.html and .wasm has the right type.
    let probe = start(None);
    let web = probe.root.join("web");
    std::fs::create_dir_all(&web).unwrap();
    std::fs::write(web.join("index.html"), "<html>whorl</html>\n").unwrap();
    std::fs::write(web.join("app.wasm"), b"\0asm\x01\0\0\0").unwrap();
    let port = probe.port;
    let index = request(port, "GET", "/", None, None, b"");
    assert_eq!(index.status, 200);
    assert_eq!(index.text(), "<html>whorl</html>\n");
    assert!(
        index
            .headers
            .get("content-type")
            .is_some_and(|v| v.contains("text/html"))
    );
    let wasm = request(port, "GET", "/app.wasm", None, None, b"");
    assert_eq!(wasm.status, 200);
    assert_eq!(
        wasm.headers.get("content-type").map(String::as_str),
        Some("application/wasm")
    );
    assert_eq!(
        request(port, "GET", "/nope.js", None, None, b"").status,
        404
    );
    assert_eq!(
        request(port, "GET", "/../Cargo.toml", None, None, b"").status,
        400
    );
    drop(probe);

    // Without one, / answers a one-line plain text note.
    let bare = start(None);
    let root = request(bare.port, "GET", "/", None, None, b"");
    assert_eq!(root.status, 200);
    assert_eq!(root.text().lines().count(), 1);
    assert!(
        root.headers
            .get("content-type")
            .is_some_and(|v| v.starts_with("text/plain"))
    );
}

#[test]
fn index_is_rebuilt_from_the_log_on_restart() {
    let first = start(None);
    let auth = Some(first.token.clone());
    let body = b"# Kept\n";
    let put = request(
        first.port,
        "PUT",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth.as_deref(),
        Some("none"),
        body,
    );
    assert_eq!(put.status, 200);
    let root = first.root.clone();
    let token = first.token.clone();
    // Stop the server but keep its data folder for the restart below.
    let mut first = first;
    first.keep = true;
    drop(first);

    // Start again on the same data folder, same token file.
    let port = free_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_whorl-server"))
        .args([
            "--data",
            root.join("data").to_str().unwrap(),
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
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    let got = request(
        port,
        "GET",
        "/api/v/Journal/file/2026-12-07.whorl",
        Some(&token),
        None,
        b"",
    );
    assert_eq!(got.status, 200);
    assert_eq!(got.body, body);
    let changes = request(
        port,
        "GET",
        "/api/v/Journal/changes?since=0",
        Some(&token),
        None,
        b"",
    );
    assert_eq!(changes.json()["rev"], 1);
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn device_commands() {
    let n = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let root =
        std::env::temp_dir().join(format!("whorl-server-devices-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data = root.join("data");
    let bin = env!("CARGO_BIN_EXE_whorl-server");
    let run = |args: &[&str]| {
        Command::new(bin)
            .args(["--data", data.to_str().unwrap()])
            .args(args)
            .env_remove("WHORL_DATA")
            .output()
            .unwrap()
    };
    let first = run(&["add-device", "Laptop"]);
    assert!(first.status.success());
    let token1 = String::from_utf8(first.stdout.clone())
        .unwrap()
        .trim()
        .to_owned();
    let second = run(&["add-device", "Phone"]);
    assert!(second.status.success());

    let listed = run(&["devices"]);
    assert_eq!(String::from_utf8(listed.stdout).unwrap(), "Laptop\nPhone\n");

    // The devices file holds hashes, not tokens.
    let file = std::fs::read_to_string(data.join("devices")).unwrap();
    assert!(
        !file.contains(&token1),
        "devices file leaks a token: {file}"
    );
    assert!(file.contains(&sha256_hex(token1.as_bytes())));

    let removed = run(&["remove-device", "Phone"]);
    assert!(removed.status.success());
    let listed = run(&["devices"]);
    assert_eq!(String::from_utf8(listed.stdout).unwrap(), "Laptop\n");
    assert!(!run(&["remove-device", "Phone"]).status.success());

    let _ = std::fs::remove_dir_all(&root);
}
