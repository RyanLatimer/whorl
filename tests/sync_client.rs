//! The sync client against a tiny fake server: a thread with a socket, speaking
//! SYNC.md's API from memory, so the real HTTP client is what's under test.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use whorl::sync::{SyncState, UreqServer, hash, sync_once};

struct Shared {
    files: BTreeMap<String, Vec<u8>>,
    log: Vec<(u64, String, Option<String>)>,
    rev: u64,
    /// Hash chain over the log (SYNC.md): chains[r] is the chain at rev r.
    chains: Vec<String>,
    /// Whether the batch endpoints exist (an older server answers 404).
    batch: bool,
    requests: usize,
    batch_requests: usize,
}

impl Shared {
    fn blank() -> Shared {
        Shared { files: BTreeMap::new(), log: vec![], rev: 0, chains: vec![hash(b"")], batch: false, requests: 0, batch_requests: 0 }
    }

    fn chain_at(&self, rev: u64) -> String {
        self.chains.get(rev as usize).cloned().unwrap_or_else(|| self.chains.last().cloned().unwrap_or_else(|| hash(b"")))
    }

    fn append_chain(&mut self, path: &str, entry_hash: Option<&str>) {
        let prev = self.chain_at(self.rev - 1);
        let chain = hash(format!("{prev}\n{}\n{path}\n{}", self.rev, entry_hash.unwrap_or("")).as_bytes());
        if self.chains.len() == self.rev as usize {
            self.chains.push(chain);
        } else if self.chains.len() > self.rev as usize {
            self.chains[self.rev as usize] = chain;
        } else {
            while self.chains.len() < self.rev as usize {
                self.chains.push(prev.clone());
            }
            self.chains.push(chain);
        }
    }

    fn seed(&mut self, path: &str, bytes: &[u8]) {
        self.rev += 1;
        self.log.push((self.rev, path.into(), Some(hash(bytes))));
        self.append_chain(path, Some(&hash(bytes)));
        self.files.insert(path.into(), bytes.to_vec());
    }

    fn current(&self, path: &str) -> Option<String> {
        self.files.get(path).map(|b| hash(b))
    }

    fn put(&mut self, path: &str, bytes: &[u8], base: Option<&str>) -> (u16, String) {
        let current = self.current(path);
        if current.as_deref() != base {
            return (409, json_hash(&current));
        }
        if current.as_deref() == Some(hash(bytes).as_str()) {
            return (200, format!("{{\"rev\":{},\"hash\":\"{}\",\"chain\":\"{}\"}}", self.rev, current.unwrap(), self.chain_at(self.rev)));
        }
        self.seed(path, bytes);
        (200, format!("{{\"rev\":{},\"hash\":\"{}\",\"chain\":\"{}\"}}", self.rev, hash(bytes), self.chain_at(self.rev)))
    }

    fn erase(&mut self, path: &str, base: Option<&str>) -> (u16, String) {
        let current = self.current(path);
        if current.as_deref() != base {
            return (409, json_hash(&current));
        }
        if current.is_none() {
            return (200, format!("{{\"rev\":{},\"hash\":null,\"chain\":\"{}\"}}", self.rev, self.chain_at(self.rev)));
        }
        self.rev += 1;
        self.log.push((self.rev, path.into(), None));
        self.append_chain(path, None);
        self.files.remove(path);
        (200, format!("{{\"rev\":{},\"hash\":null,\"chain\":\"{}\"}}", self.rev, self.chain_at(self.rev)))
    }
}

fn json_hash(hash: &Option<String>) -> String {
    match hash {
        Some(h) => format!("{{\"hash\":\"{h}\"}}"),
        None => "{\"hash\":null}".into(),
    }
}

fn esc(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = vec![];
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[at + 1..at + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads one request: headers up to the blank line, then the body by its length.
fn read_request(stream: &mut TcpStream) -> Option<(String, Vec<(String, String)>, Vec<u8>)> {
    let mut raw = vec![];
    let mut buf = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return None,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
        }
    };
    let head = String::from_utf8_lossy(&raw[..head_end]).into_owned();
    let mut lines = head.lines();
    let first = lines.next()?.to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_owned())))
        .collect();
    let len: usize = headers.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
    let mut body = raw[head_end..].to_vec();
    while body.len() < len {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&buf[..n]),
        }
    }
    body.truncate(len);
    Some((first, headers, body))
}

fn answer(stream: &mut TcpStream, status: u16, body: &[u8]) {
    answer_x(stream, status, body, false, &[]);
}

fn answer_x(stream: &mut TcpStream, status: u16, body: &[u8], gzip_ok: bool, extra: &[(&str, &str)]) {
    let reason = match status {
        200 => "OK",
        304 => "Not Modified",
        401 => "Unauthorized",
        404 => "Not Found",
        409 => "Conflict",
        _ => "Error",
    };
    // Like the real server: gzip answers worth it (512+ bytes) when asked.
    let owned: Vec<u8>;
    let (body, enc) = if gzip_ok && body.len() >= 512 {
        use std::io::Write as _;
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let _ = enc.write_all(body);
        match enc.finish() {
            Ok(gz) => {
                owned = gz;
                (&owned[..], true)
            }
            Err(_) => (body, false),
        }
    } else {
        (body, false)
    };
    let mut head = format!("HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n");
    if enc {
        head.push_str("Content-Encoding: gzip\r\n");
    }
    for (name, value) in extra {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()));
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

fn serve(listener: TcpListener, shared: Arc<Mutex<Shared>>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(std::time::Duration::from_millis(5));
            continue;
        };
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
        let Some((first, headers, body)) = read_request(&mut stream) else { continue };
        let header = |name: &str| headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
        if header("authorization") != Some("Bearer test-token") {
            answer(&mut stream, 401, b"{\"hash\":null}");
            continue;
        }
        let mut parts = first.split_whitespace();
        let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let (route, query) = target.split_once('?').unwrap_or((target, ""));
        let segs: Vec<String> = route.split('/').map(decode).collect();
        // /api/v/<vault>/changes?since=N and /api/v/<vault>/file/<path...>
        let since: u64 = query.split('&').find_map(|p| p.strip_prefix("since=")).and_then(|v| v.parse().ok()).unwrap_or(0);
        let base = header("x-base").filter(|v| *v != "none").map(str::to_owned);
        let gzip_ok = header("accept-encoding").is_some_and(|v| v.contains("gzip"));
        let mut state = shared.lock().unwrap();
        state.requests += 1;
        match (method, segs.get(4).map(String::as_str)) {
            ("GET", Some("changes")) => {
                let etag = format!("\"rev-{}-{}\"", state.rev, state.chain_at(state.rev));
                let legacy = format!("\"rev-{}\"", state.rev);
                if since == state.rev && (header("if-none-match") == Some(etag.as_str()) || header("if-none-match") == Some(legacy.as_str())) {
                    answer_x(&mut stream, 304, b"", gzip_ok, &[("ETag", &etag)]);
                    continue;
                }
                let mut latest: BTreeMap<String, (u64, Option<String>)> = BTreeMap::new();
                for (rev, path, h) in &state.log {
                    if *rev > since {
                        latest.insert(path.clone(), (*rev, h.clone()));
                    }
                }
                let mut files: Vec<String> = latest
                    .iter()
                    .map(|(path, (rev, h))| {
                        let h = h.as_ref().map_or("null".into(), |h| format!("\"{h}\""));
                        format!("{{\"path\":\"{}\",\"hash\":{h},\"rev\":{rev}}}", esc(path))
                    })
                    .collect();
                files.sort();
                let body = format!(
                    "{{\"rev\":{},\"chain\":\"{}\",\"since_chain\":\"{}\",\"files\":[{}]}}",
                    state.rev,
                    state.chain_at(state.rev),
                    state.chain_at(since),
                    files.join(",")
                );
                answer_x(&mut stream, 200, body.as_bytes(), gzip_ok, &[("ETag", &etag)]);
            }
            ("GET", Some("file")) => {
                let path = segs[5..].join("/");
                match state.files.get(&path) {
                    Some(bytes) => answer(&mut stream, 200, bytes),
                    None => answer(&mut stream, 404, b"not found\n"),
                }
            }
            ("PUT", Some("file")) => {
                let path = segs[5..].join("/");
                let (status, text) = state.put(&path, &body, base.as_deref());
                answer(&mut stream, status, text.as_bytes());
            }
            ("DELETE", Some("file")) => {
                let path = segs[5..].join("/");
                let (status, text) = state.erase(&path, base.as_deref());
                answer(&mut stream, status, text.as_bytes());
            }
            ("POST", Some("files")) if state.batch => {
                use base64::Engine as _;
                state.batch_requests += 1;
                let value: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
                let mut entries = vec![];
                for path in value.get("paths").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                    let path = path.as_str().unwrap_or_default().to_owned();
                    match state.files.get(&path) {
                        Some(bytes) => entries.push(format!(
                            "{{\"path\":\"{}\",\"hash\":\"{}\",\"body\":\"{}\"}}",
                            esc(&path), hash(bytes), base64::engine::general_purpose::STANDARD.encode(bytes)
                        )),
                        None => entries.push(format!("{{\"path\":\"{}\",\"hash\":null,\"body\":null}}", esc(&path))),
                    }
                }
                let text = format!("{{\"files\":[{}]}}", entries.join(","));
                answer_x(&mut stream, 200, text.as_bytes(), gzip_ok, &[]);
            }
            ("POST", Some("writes")) if state.batch => {
                use base64::Engine as _;
                state.batch_requests += 1;
                let value: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
                let mut results = vec![];
                for op in value.get("ops").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                    let path = op.get("path").and_then(|v| v.as_str()).unwrap_or_default().to_owned();
                    let op_base = op.get("base").and_then(|v| v.as_str()).map(str::to_owned);
                    let (status, text) = match op.get("body") {
                        Some(serde_json::Value::String(s)) => {
                            let bytes = base64::engine::general_purpose::STANDARD.decode(s).unwrap_or_default();
                            state.put(&path, &bytes, op_base.as_deref())
                        }
                        _ => state.erase(&path, op_base.as_deref()),
                    };
                    let mut result: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
                    result["path"] = serde_json::Value::String(path);
                    result["status"] = serde_json::Value::String(if status == 200 { "ok" } else { "conflict" }.into());
                    results.push(result.to_string());
                }
                let text = format!("{{\"rev\":{},\"chain\":\"{}\",\"results\":[{}]}}", state.rev, state.chain_at(state.rev), results.join(","));
                answer_x(&mut stream, 200, text.as_bytes(), gzip_ok, &[]);
            }
            _ => answer(&mut stream, 404, b"not found\n"),
        }
    }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("whorl-sync-http-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn put(folder: &std::path::Path, path: &str, text: &str) {
    let there = folder.join(path);
    std::fs::create_dir_all(there.parent().unwrap()).unwrap();
    std::fs::write(there, text).unwrap();
}

#[test]
fn syncs_against_a_fake_server_over_http() {
    let day = format!("{}.whorl", whorl::journal::today());
    let shared = Arc::new(Mutex::new(Shared::blank()));
    shared.lock().unwrap().seed(&day, b"Theirs.\n");
    shared.lock().unwrap().seed("Notes/Soup.whorl", b"# Soup\n\nTheirs.\n");

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let thread = std::thread::spawn({
        let shared = shared.clone();
        let stop = stop.clone();
        move || serve(listener, shared, stop)
    });

    let folder = temp("vault");
    put(&folder, &day, "Mine.\n");
    put(&folder, "Notes/Bread.whorl", "# Bread\n\nMine.\n");
    put(&folder, "Notes/My Jam.whorl", "# My Jam\n\nMine.\n");

    let mut state = SyncState::load(&folder);
    state.server = format!("http://127.0.0.1:{port}");
    state.vault = "Journal".into();
    state.device = "Desktop".into();
    let server = UreqServer::new(&state.server, "test-token");

    let out = sync_once(&folder, &mut state, &server).unwrap();
    assert!(out.complete, "{out:?}");
    assert_eq!(std::fs::read_to_string(folder.join(&day)).unwrap(), "Theirs.\n");
    assert!(folder.join("Notes/Soup.whorl").exists());
    let names: Vec<String> = std::fs::read_dir(folder.join("Notes")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let copy = names.iter().find(|n| n.contains("conflict")).expect("a conflict copy");
    assert!(std::fs::read_to_string(folder.join("Notes").join(copy)).unwrap().contains("Mine."));
    {
        let held = shared.lock().unwrap();
        assert_eq!(held.files["Notes/Bread.whorl"], b"# Bread\n\nMine.\n");
        // A name with a space went over the wire percent-encoded and came back whole.
        assert_eq!(held.files["Notes/My Jam.whorl"], b"# My Jam\n\nMine.\n");
        assert!(held.files.keys().any(|p| p.contains("conflict")), "{:?}", held.files.keys().collect::<Vec<_>>());
        assert_eq!(state.rev, held.rev);
    }
    assert!(folder.join(".whorl-sync").exists());
    assert_eq!(SyncState::load(&folder).rev, state.rev);

    // Again: nothing moves.
    let rev = shared.lock().unwrap().rev;
    let again = sync_once(&folder, &mut state, &server).unwrap();
    assert_eq!((again.pulled, again.pushed), (0, 0));
    assert_eq!(shared.lock().unwrap().rev, rev);

    // A token the server doesn't know is said plainly, not as offline.
    let wrong = UreqServer::new(&state.server, "wrong");
    let err = sync_once(&folder, &mut state, &wrong).unwrap_err();
    assert!(err.contains("token"), "{err}");
    assert!(!whorl::sync::Outcome::offline(&err));

    stop.store(true, Ordering::Relaxed);
    let _ = thread.join();
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn an_unreachable_server_is_offline() {
    // A port with nothing listening: bind one, take it, and let it go.
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let folder = temp("offline");
    let mut state = SyncState::load(&folder);
    state.server = format!("http://127.0.0.1:{port}");
    state.vault = "Journal".into();
    let server = UreqServer::new(&state.server, "test-token");
    let err = sync_once(&folder, &mut state, &server).unwrap_err();
    assert!(whorl::sync::Outcome::offline(&err), "{err}");
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn batched_endpoints_make_a_first_sync_a_handful_of_requests() {
    let day = format!("{}.whorl", whorl::journal::today());
    let shared = Arc::new(Mutex::new(Shared::blank()));
    {
        let mut held = shared.lock().unwrap();
        held.batch = true;
        held.seed(&day, b"Theirs.\n");
        held.seed("Notes/Soup.whorl", b"# Soup\n\nTheirs.\n");
        held.seed("Notes/Jam.whorl", b"# Jam\n\nTheirs.\n");
        held.seed("Notes/Fish.whorl", b"# Fish\n\nTheirs.\n");
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let thread = std::thread::spawn({
        let shared = shared.clone();
        let stop = stop.clone();
        move || serve(listener, shared, stop)
    });

    let folder = temp("batch");
    put(&folder, &day, "Mine.\n");
    put(&folder, "Notes/Bread.whorl", "# Bread\n\nMine.\n");
    put(&folder, "Notes/My Jam.whorl", "# My Jam\n\nMine.\n");

    let mut state = SyncState::load(&folder);
    state.server = format!("http://127.0.0.1:{port}");
    state.vault = "Journal".into();
    state.device = "Desktop".into();
    let server = UreqServer::new(&state.server, "test-token");
    let out = sync_once(&folder, &mut state, &server).unwrap();
    assert!(out.complete, "{out:?}");
    assert_eq!(std::fs::read_to_string(folder.join(&day)).unwrap(), "Theirs.\n");
    {
        let held = shared.lock().unwrap();
        assert_eq!(held.files["Notes/Bread.whorl"], b"# Bread\n\nMine.\n");
        assert_eq!(held.files["Notes/My Jam.whorl"], b"# My Jam\n\nMine.\n");
        // changes, one batch read, one batch write, one confirming changes.
        assert_eq!(held.batch_requests, 2, "requests: {}", held.requests);
        assert_eq!(held.requests, 4, "batch requests: {}", held.batch_requests);
    }
    // An idle sync is the one 304 poll.
    let before = shared.lock().unwrap().requests;
    let again = sync_once(&folder, &mut state, &server).unwrap();
    assert_eq!((again.pulled, again.pushed), (0, 0));
    assert_eq!(shared.lock().unwrap().requests - before, 1);

    stop.store(true, Ordering::Relaxed);
    let _ = thread.join();
    std::fs::remove_dir_all(folder).unwrap();
}
