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

/// The chain at rev 0 (SYNC.md): SHA-256 of nothing.
fn genesis_chain() -> String {
    sha256_hex(b"")
}

/// One chain step over a log entry, as SYNC.md defines it.
fn chain_step(prev: &str, rev: u64, path: &str, hash: Option<&str>) -> String {
    sha256_hex(format!("{prev}\n{rev}\n{path}\n{}", hash.unwrap_or("")).as_bytes())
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

/// Spawn a server on a free port and wait until it accepts connections.
/// Retries on another port if the chosen one was taken in between (the
/// tests run in parallel).
fn spawn_server(data: &Path, web: Option<&Path>) -> (Child, u16) {
    spawn_server_env(data, web, &[])
}

fn spawn_server_env(data: &Path, web: Option<&Path>, envs: &[(&str, &str)]) -> (Child, u16) {
    let bin = env!("CARGO_BIN_EXE_whorl-server");
    let mut last_stderr = String::new();
    for _ in 0..20 {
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
            .env_remove("WHORL_UPDATE_URL")
            .env_remove("WHORL_UPDATE_KEY")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in envs {
            command.env(key, value);
        }
        if let Some(web) = web {
            command.args(["--web", web.to_str().unwrap()]);
        }
        let mut child = command.spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if child.try_wait().unwrap().is_none()
                && TcpStream::connect(("127.0.0.1", port)).is_ok()
            {
                // A connection can be to another test's server if it took
                // this port first; give our child a moment to fail its
                // bind, and only trust the port if it is still running.
                std::thread::sleep(Duration::from_millis(100));
                if child.try_wait().unwrap().is_none() {
                    return (child, port);
                }
            }
            if child.try_wait().unwrap().is_some() {
                last_stderr = String::new();
                if let Some(mut pipe) = child.stderr.take() {
                    let _ = pipe.read_to_string(&mut last_stderr);
                }
                break;
            }
            assert!(Instant::now() < deadline, "server did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    panic!("server did not start: {last_stderr}");
}

fn start(web: Option<&Path>) -> TestServer {
    start_env(web, &[])
}

fn start_env(web: Option<&Path>, envs: &[(&str, &str)]) -> TestServer {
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
        .env_remove("WHORL_UPDATE_URL")
        .env_remove("WHORL_UPDATE_KEY")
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

    let (child, port) = spawn_server_env(&data, web, envs);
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
    request_x(port, method, path, token, base, body, &[])
}

fn request_x(
    port: u16,
    method: &str,
    path: &str,
    token: Option<&str>,
    base: Option<&str>,
    body: &[u8],
    extra: &[(&str, &str)],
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
    for (name, value) in extra {
        req.push_str(&format!("{name}: {value}\r\n"));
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
    let chain0 = genesis_chain();
    let chain1 = chain_step(&chain0, 1, "2026-12-07.whorl", Some(&day_hash));
    let chain2 = chain_step(&chain1, 2, "2026-12-07.whorl", None);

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
    assert_eq!(empty.json(), serde_json::json!({ "rev": 0, "chain": chain0, "since_chain": chain0, "files": [] }));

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
        serde_json::json!({ "rev": 1, "hash": day_hash, "chain": chain1 })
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

    // Even the same bytes conflict without the right base.
    let same_no_base = request(
        port,
        "PUT",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth,
        Some("none"),
        day,
    );
    assert_eq!(same_no_base.status, 409);
    assert_eq!(same_no_base.json(), serde_json::json!({ "hash": day_hash }));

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
    assert_eq!(same.json()["chain"], chain1, "same bytes make no new rev and no new chain step");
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
        serde_json::json!({ "rev": 1, "chain": chain1, "since_chain": chain1, "files": [] })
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
            "rev": 1, "chain": chain1, "since_chain": chain0,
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
        serde_json::json!({ "rev": 2, "hash": null, "chain": chain2 })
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
            "rev": 2, "chain": chain2, "since_chain": chain1,
            "files": [{ "path": "2026-12-07.whorl", "hash": null, "rev": 2 }]
        })
    );

    // Deleting what is already gone is a no-op at the same rev, in a known
    // vault and in an unknown one; a delete based on a hash conflicts there.
    let again = request(
        port,
        "DELETE",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth,
        Some("none"),
        b"",
    );
    assert_eq!(again.status, 200, "{}", again.text());
    assert_eq!(again.json(), serde_json::json!({ "rev": 2, "hash": null, "chain": chain2 }));
    let unknown_delete = request(
        port,
        "DELETE",
        "/api/v/Unknown/file/2026-12-07.whorl",
        auth,
        Some("none"),
        b"",
    );
    assert_eq!(unknown_delete.status, 200);
    assert_eq!(
        unknown_delete.json(),
        serde_json::json!({ "rev": 0, "hash": null, "chain": chain0 })
    );
    let unknown_conflict = request(
        port,
        "DELETE",
        "/api/v/Unknown/file/2026-12-07.whorl",
        auth,
        Some(&day_hash),
        b"",
    );
    assert_eq!(unknown_conflict.status, 409);
    assert_eq!(unknown_conflict.json(), serde_json::json!({ "hash": null }));
    let absent = request(
        port,
        "GET",
        "/api/v/Journal/file/Notes/Nope.whorl",
        auth,
        None,
        b"",
    );
    assert_eq!(absent.status, 404);

    // Traversal and non-syncing paths are rejected, and nothing escapes the vault.
    for path in [
        "/api/v/Journal/file/%2e%2e%2fevil.whorl",
        "/api/v/Journal/file/..%5cevil.whorl",
        "/api/v/Journal/file/Notes/../../evil.whorl",
        "/api/v/Journal/file/.history/2026-12-07.whorl",
        "/api/v/Journal/file/.sync/log",
        "/api/v/Journal/file/notes.txt",
        "/api/v/Journal/file/%2fetc%2fpasswd.whorl",
        "/api/v/Journal/file/.hidden/x.whorl",
        "/api/v/Journal/file/X.WHORL",
        "/api/v/Journal/file/Attachments/cat.png.part",
    ] {
        let r = request(port, "PUT", path, auth, Some("none"), b"evil\n");
        assert_eq!(r.status, 400, "{path}: {}", r.text());
    }
    let long = request(
        port,
        "PUT",
        &format!("/api/v/Journal/file/Notes/{}.whorl", "a".repeat(300)),
        auth,
        Some("none"),
        b"evil\n",
    );
    assert_eq!(long.status, 400, "{}", long.text());
    assert!(!server.root.join("data/vaults/evil.whorl").exists());
    assert!(!server.root.join("data/evil.whorl").exists());
    assert!(!server.root.join("evil.whorl").exists());
    // The log itself is untouched by the rejected puts.
    let log = std::fs::read_to_string(server.root.join("data/vaults/Journal/.sync/log")).unwrap();
    assert_eq!(log.lines().count(), 2);

    // A write that conflicts on a vault that does not exist does not
    // conjure the vault into being.
    let ghost = request(
        port,
        "PUT",
        "/api/v/Ghost/file/2026-12-07.whorl",
        auth,
        Some(&day_hash),
        day,
    );
    assert_eq!(ghost.status, 409);
    assert_eq!(ghost.json(), serde_json::json!({ "hash": null }));
    let vaults = request(port, "GET", "/api/vaults", auth, None, b"");
    assert_eq!(vaults.json(), serde_json::json!({ "vaults": ["Journal"] }));

    // An empty file syncs like any other.
    let empty_hash = sha256_hex(b"");
    let put = request(
        port,
        "PUT",
        "/api/v/Journal/file/Attachments/empty.png",
        auth,
        Some("none"),
        b"",
    );
    assert_eq!(put.status, 200, "{}", put.text());
    let chain3 = chain_step(&chain2, 3, "Attachments/empty.png", Some(&empty_hash));
    assert_eq!(
        put.json(),
        serde_json::json!({ "rev": 3, "hash": empty_hash, "chain": chain3 })
    );
    let got = request(
        port,
        "GET",
        "/api/v/Journal/file/Attachments/empty.png",
        auth,
        None,
        b"",
    );
    assert_eq!(got.status, 200);
    assert!(got.body.is_empty());
    assert_eq!(
        got.headers.get("x-hash").map(String::as_str),
        Some(empty_hash.as_str())
    );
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

    // A vault name with a non-ASCII letter round-trips through percent-encoding.
    let put = request(
        port,
        "PUT",
        "/api/v/Caf%C3%A9/file/2026-12-07.whorl",
        auth,
        Some("none"),
        note,
    );
    assert_eq!(put.status, 200, "{}", put.text());
    let vaults = request(port, "GET", "/api/vaults", auth, None, b"");
    assert_eq!(
        vaults.json(),
        serde_json::json!({ "vaults": ["Café", "My Vault"] })
    );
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
    // HEAD answers carry no body, even for errors.
    let head = request(port, "HEAD", "/", None, None, b"");
    assert_eq!(head.status, 200);
    assert!(head.body.is_empty(), "HEAD body: {}", head.text());
    let head = request(port, "HEAD", "/nope.js", None, None, b"");
    assert_eq!(head.status, 404);
    assert!(head.body.is_empty(), "HEAD body: {}", head.text());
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
    let head = request(bare.port, "HEAD", "/", None, None, b"");
    assert_eq!(head.status, 200);
    assert!(head.body.is_empty(), "HEAD body: {}", head.text());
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
    let (mut child, port) = spawn_server(&root.join("data"), None);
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
fn disk_divergence_is_500_until_restart_adopts_it() {
    let server = start(None);
    let token = server.token.clone();
    let auth = Some(token.as_str());
    let put = request(
        server.port,
        "PUT",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth,
        Some("none"),
        b"# Old\n",
    );
    assert_eq!(put.status, 200, "{}", put.text());

    // The file changes behind the server's back, as after a crash between
    // writing a file and logging it.
    let on_disk = server.root.join("data/vaults/Journal/2026-12-07.whorl");
    let new = b"# New\n";
    std::fs::write(&on_disk, new).unwrap();
    let new_hash = sha256_hex(new);

    // While running, the server will not serve bytes under the logged hash.
    let got = request(
        server.port,
        "GET",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth,
        None,
        b"",
    );
    assert_eq!(got.status, 500, "{}", got.text());

    // On restart the log is corrected to the disk, as a new rev, and the
    // vault carries on from there.
    let root = server.root.clone();
    let mut server = server;
    server.keep = true;
    drop(server);
    let (mut child, port) = spawn_server(&root.join("data"), None);
    let got = request(
        port,
        "GET",
        "/api/v/Journal/file/2026-12-07.whorl",
        auth,
        None,
        b"",
    );
    assert_eq!(got.status, 200, "{}", got.text());
    assert_eq!(got.body, new);
    assert_eq!(
        got.headers.get("x-hash").map(String::as_str),
        Some(new_hash.as_str())
    );
    let changes = request(
        port,
        "GET",
        "/api/v/Journal/changes?since=0",
        auth,
        None,
        b"",
    );
    let rebuilt1 = chain_step(&genesis_chain(), 1, "2026-12-07.whorl", Some(&sha256_hex(b"# Old\n")));
    let rebuilt2 = chain_step(&rebuilt1, 2, "2026-12-07.whorl", Some(&new_hash));
    assert_eq!(
        changes.json(),
        serde_json::json!({
            "rev": 2, "chain": rebuilt2, "since_chain": genesis_chain(),
            "files": [{ "path": "2026-12-07.whorl", "hash": new_hash, "rev": 2 }]
        })
    );
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn concurrent_puts_with_one_base_have_one_winner() {
    let server = start(None);
    let token = server.token.clone();
    let port = server.port;
    let bodies: Vec<&[u8]> = vec![b"first\n", b"second\n"];
    let threads: Vec<_> = bodies
        .iter()
        .map(|body| {
            let body: &[u8] = body;
            let token = token.clone();
            std::thread::spawn(move || {
                request(
                    port,
                    "PUT",
                    "/api/v/Journal/file/2026-12-07.whorl",
                    Some(&token),
                    Some("none"),
                    body,
                )
                .status
            })
        })
        .collect();
    let mut statuses: Vec<u16> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);

    // One write landed and the log agrees with it; nothing was torn.
    let changes = request(
        port,
        "GET",
        "/api/v/Journal/changes?since=0",
        Some(&token),
        None,
        b"",
    );
    assert_eq!(changes.json()["rev"], 1);
    let hash = changes.json()["files"][0]["hash"]
        .as_str()
        .unwrap()
        .to_owned();
    let got = request(
        port,
        "GET",
        "/api/v/Journal/file/2026-12-07.whorl",
        Some(&token),
        None,
        b"",
    );
    assert_eq!(
        got.headers.get("x-hash").map(String::as_str),
        Some(hash.as_str())
    );
    assert!(bodies.contains(&got.body.as_slice()));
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

    // Names with edge whitespace or newlines would corrupt the devices file.
    for bad in [" Laptop", "Laptop ", "a\nb", "a\rb", ""] {
        assert!(
            !run(&["add-device", bad]).status.success(),
            "{bad:?} was accepted"
        );
    }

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

    // Empty WHORL_* variables count as unset, not as a bad port or host.
    let listed = Command::new(bin)
        .args(["--data", data.to_str().unwrap()])
        .arg("devices")
        .env("WHORL_PORT", "")
        .env("WHORL_LISTEN", "")
        .env("WHORL_DATA", "")
        .env("WHORL_WEB", "")
        .output()
        .unwrap();
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    assert_eq!(String::from_utf8(listed.stdout).unwrap(), "Laptop\n");

    let _ = std::fs::remove_dir_all(&root);
}

fn gunzip(body: &[u8]) -> Vec<u8> {
    use std::io::Read as _;
    let mut decoder = flate2::read::GzDecoder::new(body);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).unwrap();
    out
}

fn b64(body: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(body)
}

fn unb64(text: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(text).unwrap()
}

#[test]
fn batch_read_and_write() {
    let server = start(None);
    let auth = Some(server.token.as_str());
    let port = server.port;
    let day = b"# Sunday\n\nWalked.\n";
    let note = b"# Bread\n\nFlour.\n";

    let ops = serde_json::json!({ "ops": [
        { "path": "2026-12-07.whorl", "base": null, "body": b64(day) },
        { "path": "Notes/Bread.whorl", "base": null, "body": b64(note) },
        { "path": "Notes/Gone.whorl", "base": null, "body": null },
    ]});
    let chain1 = chain_step(&genesis_chain(), 1, "2026-12-07.whorl", Some(&sha256_hex(day)));
    let chain2 = chain_step(&chain1, 2, "Notes/Bread.whorl", Some(&sha256_hex(note)));
    let written = request(port, "POST", "/api/v/Journal/writes", auth, None, ops.to_string().as_bytes());
    assert_eq!(written.status, 200, "{}", written.text());
    assert_eq!(
        written.json(),
        serde_json::json!({ "rev": 2, "chain": chain2, "results": [
            { "path": "2026-12-07.whorl", "status": "ok", "rev": 1, "hash": sha256_hex(day), "chain": chain1 },
            { "path": "Notes/Bread.whorl", "status": "ok", "rev": 2, "hash": sha256_hex(note), "chain": chain2 },
            { "path": "Notes/Gone.whorl", "status": "ok", "rev": 2, "hash": null, "chain": chain2 },
        ]})
    );

    let ask = serde_json::json!({ "paths": ["2026-12-07.whorl", "Notes/Bread.whorl", "Notes/Nope.whorl"] });
    let read = request(port, "POST", "/api/v/Journal/files", auth, None, ask.to_string().as_bytes());
    assert_eq!(read.status, 200, "{}", read.text());
    let files = read.json()["files"].as_array().unwrap().clone();
    assert_eq!(files.len(), 3);
    assert_eq!(files[0]["hash"], sha256_hex(day));
    assert_eq!(unb64(files[0]["body"].as_str().unwrap()), day);
    assert_eq!(unb64(files[1]["body"].as_str().unwrap()), note);
    assert_eq!(files[2], serde_json::json!({ "path": "Notes/Nope.whorl", "hash": null, "body": null }));

    let read = request(port, "POST", "/api/v/Ghost/files", auth, None, ask.to_string().as_bytes());
    assert_eq!(read.status, 200);
    assert!(read.json()["files"].as_array().unwrap().iter().all(|f| f["body"].is_null()));

    let note2 = b"# Bread\n\nWater.\n";
    let ops = serde_json::json!({ "ops": [
        { "path": "Notes/Bread.whorl", "base": sha256_hex(note), "body": b64(note2) },
        { "path": "2026-12-07.whorl", "base": null, "body": b64(b"other\n") },
        { "path": "2026-12-07.whorl", "base": sha256_hex(day), "body": null },
        { "path": "Notes/Bread.whorl", "base": sha256_hex(note), "body": null },
        { "path": "Notes/Bread.whorl", "base": sha256_hex(note2), "body": b64(note2) },
    ]});
    let written = request(port, "POST", "/api/v/Journal/writes", auth, None, ops.to_string().as_bytes());
    assert_eq!(written.status, 200, "{}", written.text());
    let results = written.json()["results"].as_array().unwrap().clone();
    assert_eq!(results[0]["status"], "ok");
    assert_eq!(results[0]["hash"], sha256_hex(note2));
    assert_eq!(results[1], serde_json::json!({ "path": "2026-12-07.whorl", "status": "conflict", "hash": sha256_hex(day) }));
    assert_eq!(results[2]["status"], "ok");
    assert_eq!(results[3], serde_json::json!({ "path": "Notes/Bread.whorl", "status": "conflict", "hash": sha256_hex(note2) }));
    assert_eq!(results[4]["status"], "ok");
    assert_eq!(results[4]["rev"], results[2]["rev"]);
    assert_eq!(written.json()["rev"], results[2]["rev"]);
    // Each ok result carries the chain at its rev, and the batch the final one.
    let chain3 = chain_step(&chain2, 3, "Notes/Bread.whorl", Some(&sha256_hex(note2)));
    let chain4 = chain_step(&chain3, 4, "2026-12-07.whorl", None);
    assert_eq!(results[0]["chain"], chain3);
    assert_eq!(results[2]["chain"], chain4);
    assert_eq!(results[4]["chain"], chain4);
    assert_eq!(written.json()["chain"], chain4);

    for (path, body) in [
        ("/api/v/Journal/files", "{\"paths\":[\"notes.txt\"]}".to_string()),
        ("/api/v/Journal/files", "not json".to_string()),
        ("/api/v/Journal/files", "{\"paths\":\"x\"}".to_string()),
        ("/api/v/Journal/writes", "{\"ops\":[{\"path\":\"../evil.whorl\",\"base\":null,\"body\":\"\"}]}".to_string()),
        ("/api/v/Journal/writes", "{\"ops\":[{\"path\":\"Notes/A.whorl\",\"base\":null,\"body\":\"!!\"}]}".to_string()),
        ("/api/v/Journal/writes", "{\"ops\":[{\"path\":\"Notes/A.whorl\",\"base\":null}]}".to_string()),
    ] {
        let r = request(port, "POST", path, auth, None, body.as_bytes());
        assert_eq!(r.status, 400, "{path} {body}: {}", r.text());
    }
    let changes = request(port, "GET", "/api/v/Journal/changes?since=0", auth, None, b"");
    assert_eq!(changes.json()["rev"], results[2]["rev"]);
}

#[test]
fn batch_read_caps_and_pages() {
    let server = start(None);
    let auth = Some(server.token.as_str());
    let port = server.port;
    let chunk = [b'a'; 1024];
    let big: Vec<u8> = chunk.repeat(2048);
    for n in 1..=3 {
        let put = request(port, "PUT", &format!("/api/v/Journal/file/Attachments/big{n}.png"), auth, Some("none"), &big);
        assert_eq!(put.status, 200, "{}", put.text());
    }
    let ask = serde_json::json!({ "paths": ["Attachments/big1.png", "Attachments/big2.png", "Attachments/big3.png"] });
    let read = request(port, "POST", "/api/v/Journal/files", auth, None, ask.to_string().as_bytes());
    assert_eq!(read.status, 200);
    let files = read.json()["files"].as_array().unwrap().clone();
    assert_eq!(files.len(), 2, "{}", read.text());
    let ask = serde_json::json!({ "paths": ["Attachments/big3.png"] });
    let read = request(port, "POST", "/api/v/Journal/files", auth, None, ask.to_string().as_bytes());
    assert_eq!(read.json()["files"].as_array().unwrap().len(), 1);
    assert_eq!(unb64(read.json()["files"][0]["body"].as_str().unwrap()), big);

    let huge: Vec<u8> = chunk.repeat(5120);
    let put = request(port, "PUT", "/api/v/Journal/file/Attachments/huge.png", auth, Some("none"), &huge);
    assert_eq!(put.status, 200, "{}", put.text());
    let ask = serde_json::json!({ "paths": ["Attachments/huge.png"] });
    let read = request(port, "POST", "/api/v/Journal/files", auth, None, ask.to_string().as_bytes());
    assert_eq!(read.json()["files"].as_array().unwrap().len(), 0);
    let got = request(port, "GET", "/api/v/Journal/file/Attachments/huge.png", auth, None, b"");
    assert_eq!(got.status, 200);
    assert_eq!(got.body, huge);
}

#[test]
fn changes_etag_and_gzip() {
    let server = start(None);
    let auth = Some(server.token.as_str());
    let port = server.port;
    for n in 1..=30 {
        let put = request(port, "PUT", &format!("/api/v/Journal/file/Notes/Page{n:02}.whorl"), auth, Some("none"), b"# Page\n\nSome text here.\n");
        assert_eq!(put.status, 200, "{}", put.text());
    }
    let changes = request(port, "GET", "/api/v/Journal/changes?since=0", auth, None, b"");
    let mut chain30 = genesis_chain();
    for n in 1..=30 {
        chain30 = chain_step(&chain30, n, &format!("Notes/Page{n:02}.whorl"), Some(&sha256_hex(b"# Page\n\nSome text here.\n")));
    }
    assert_eq!(changes.json()["chain"], chain30);
    assert_eq!(changes.json()["since_chain"], genesis_chain());
    let etag30 = format!("\"rev-30-{chain30}\"");
    assert_eq!(changes.headers.get("etag").map(String::as_str), Some(etag30.as_str()));
    let poll = request_x(port, "GET", "/api/v/Journal/changes?since=30", auth, None, b"", &[("If-None-Match", etag30.as_str())]);
    assert_eq!(poll.status, 304);
    assert!(poll.body.is_empty());
    assert_eq!(poll.headers.get("etag").map(String::as_str), Some(etag30.as_str()));
    // The older chain-less ETag form is still accepted for a poll.
    let legacy = request_x(port, "GET", "/api/v/Journal/changes?since=30", auth, None, b"", &[("If-None-Match", "\"rev-30\"")]);
    assert_eq!(legacy.status, 304);
    let behind = request_x(port, "GET", "/api/v/Journal/changes?since=0", auth, None, b"", &[("If-None-Match", etag30.as_str())]);
    assert_eq!(behind.status, 200);
    let stale = request_x(port, "GET", "/api/v/Journal/changes?since=30", auth, None, b"", &[("If-None-Match", "\"rev-29\"")]);
    assert_eq!(stale.status, 200);
    assert_eq!(stale.json()["files"].as_array().unwrap().len(), 0);
    let poll = request_x(port, "GET", "/api/v/Ghost/changes?since=0", auth, None, b"", &[("If-None-Match", "\"rev-0\"")]);
    assert_eq!(poll.status, 304);

    let gz = request_x(port, "GET", "/api/v/Journal/changes?since=0", auth, None, b"", &[("Accept-Encoding", "gzip")]);
    assert_eq!(gz.headers.get("content-encoding").map(String::as_str), Some("gzip"));
    assert!(gz.body.len() < changes.body.len(), "gz {} plain {}", gz.body.len(), changes.body.len());
    assert_eq!(gunzip(&gz.body), changes.body);
    let plain = request_x(port, "GET", "/api/v/Journal/changes?since=0", auth, None, b"", &[("Accept-Encoding", "identity")]);
    assert!(!plain.headers.contains_key("content-encoding"));
    assert_eq!(plain.body, changes.body);

    let ask = serde_json::json!({ "paths": (1..=30).map(|n| format!("Notes/Page{n:02}.whorl")).collect::<Vec<_>>() });
    let gz = request_x(port, "POST", "/api/v/Journal/files", auth, None, ask.to_string().as_bytes(), &[("Accept-Encoding", "br, gzip")]);
    assert_eq!(gz.headers.get("content-encoding").map(String::as_str), Some("gzip"));
    let plain = request(port, "POST", "/api/v/Journal/files", auth, None, ask.to_string().as_bytes());
    assert_eq!(gunzip(&gz.body), plain.body);
}

#[test]
fn server_info_and_an_update_it_cannot_check() {
    // Port 1 on loopback refuses: the release list cannot be fetched, and
    // the attempt must say so rather than install anything.
    let server = start_env(None, &[("WHORL_UPDATE_URL", "http://127.0.0.1:1")]);
    let auth = Some(server.token.as_str());
    let port = server.port;

    assert_eq!(request(port, "GET", "/api/server", None, None, b"").status, 401);
    assert_eq!(request(port, "POST", "/api/update", None, None, b"").status, 401);

    let info = request(port, "GET", "/api/server", auth, None, b"");
    assert_eq!(info.status, 200, "{}", info.text());
    assert_eq!(info.json()["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(info.json()["updating"], false);
    assert_eq!(info.json()["folders"], true);
    assert!(info.json()["error"].is_null());

    assert_eq!(request(port, "GET", "/api/update", auth, None, b"").status, 405);
    assert_eq!(request(port, "POST", "/api/server", auth, None, b"").status, 405);

    let update = request(port, "POST", "/api/update", auth, None, b"");
    assert_eq!(update.status, 502, "{}", update.text());
    assert_eq!(update.json()["status"], "failed");
    assert!(update.json()["error"].as_str().is_some_and(|e| e.contains("fetch")));

    // The failure is kept for the next look, and the server is still serving.
    let info = request(port, "GET", "/api/server", auth, None, b"");
    assert_eq!(info.json()["error"], update.json()["error"]);
    let vaults = request(port, "GET", "/api/vaults", auth, None, b"");
    assert_eq!(vaults.status, 200);
}
