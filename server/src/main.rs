use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tiny_http::{Header, Method, Response, Server};

const MAX_BODY: u64 = 256 * 1024 * 1024;
static COUNTER: AtomicU64 = AtomicU64::new(0);

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn percent_decode(s: &str, plus_as_space: bool) -> Result<String, ()> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err(());
                }
                let hi = char::from(bytes[i + 1]).to_digit(16).ok_or(())?;
                let lo = char::from(bytes[i + 2]).to_digit(16).ok_or(())?;
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| ())
}

/// A vault name is letters, digits, spaces, `-` and `_`.
fn valid_vault(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name.chars().any(|c| c.is_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
}

/// Only what SYNC.md says syncs: every `*.whorl` except under `.history/`,
/// everything in `Attachments/`, and `.whorl-lock`.
fn syncable(path: &str) -> bool {
    if path.is_empty() || path.contains('\\') || path.contains('\0') || path.starts_with('/') {
        return false;
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == ".." || *p == ".sync" || *p == ".history")
    {
        return false;
    }
    if path == ".whorl-lock" {
        return true;
    }
    if parts[0] == "Attachments" && parts.len() >= 2 {
        return true;
    }
    path.ends_with(".whorl")
}

#[derive(Clone)]
struct Entry {
    rev: u64,
    path: String,
    hash: Option<String>,
}

struct VaultState {
    rev: u64,
    entries: Vec<Entry>,
    // Latest hash per path; a key with None is a tombstone.
    files: HashMap<String, Option<String>>,
}

struct Device {
    name: String,
    hash: String,
}

struct State {
    data: PathBuf,
    web: PathBuf,
    vaults: Mutex<HashMap<String, Arc<Mutex<VaultState>>>>,
}

impl State {
    fn vault_dir(&self, vault: &str) -> PathBuf {
        self.data.join("vaults").join(vault)
    }

    /// The state for a vault, loaded from its log. With `create`, the vault's
    /// folders are made if they are not there yet.
    fn vault(&self, name: &str, create: bool) -> Option<Arc<Mutex<VaultState>>> {
        let mut vaults = self.vaults.lock().unwrap();
        if let Some(v) = vaults.get(name) {
            return Some(v.clone());
        }
        let dir = self.vault_dir(name);
        if create {
            let _ = std::fs::create_dir_all(dir.join(".sync").join("trash"));
        } else if !dir.is_dir() {
            return None;
        }
        let state = load_vault(&dir);
        let arc = Arc::new(Mutex::new(state));
        vaults.insert(name.to_owned(), arc.clone());
        Some(arc)
    }

    fn vault_names(&self) -> Vec<String> {
        let mut names: HashSet<String> = self.vaults.lock().unwrap().keys().cloned().collect();
        let root = self.data.join("vaults");
        if let Ok(entries) = std::fs::read_dir(&root) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if entry.path().is_dir() && valid_vault(&name) {
                    names.insert(name);
                }
            }
        }
        let mut names: Vec<String> = names.into_iter().collect();
        names.sort();
        // Load the index of any vault we have not seen yet.
        for name in &names {
            self.vault(name, false);
        }
        names
    }
}

/// Rebuild a vault's index from its `.sync/log`.
fn load_vault(dir: &Path) -> VaultState {
    let mut state = VaultState {
        rev: 0,
        entries: Vec::new(),
        files: HashMap::new(),
    };
    let Ok(log) = std::fs::read_to_string(dir.join(".sync").join("log")) else {
        return state;
    };
    for line in log.lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let (Some(rev), Some(path)) = (
            value.get("rev").and_then(|v| v.as_u64()),
            value.get("path").and_then(|v| v.as_str()),
        ) else {
            continue;
        };
        let hash = match value.get("hash") {
            Some(serde_json::Value::String(h)) => Some(h.clone()),
            _ => None,
        };
        state.rev = state.rev.max(rev);
        state.files.insert(path.to_owned(), hash.clone());
        state.entries.push(Entry {
            rev,
            path: path.to_owned(),
            hash,
        });
    }
    state
}

fn tmp_path(dir: &Path) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut random = [0u8; 4];
    let _ = getrandom::fill(&mut random);
    dir.join(format!(
        ".whorl-tmp-{}-{}-{}",
        std::process::id(),
        n,
        hex(&random)
    ))
}

/// Write a file beside its target and rename it over, so a reader never
/// sees half a file.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    for _ in 0..16 {
        let tmp = tmp_path(parent);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(mut file) => {
                let result = file
                    .write_all(bytes)
                    .and_then(|()| file.sync_all())
                    .and_then(|()| std::fs::rename(&tmp, path));
                if result.is_err() {
                    let _ = std::fs::remove_file(&tmp);
                }
                return result;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
}

fn append_log(dir: &Path, entry: &Entry) -> std::io::Result<()> {
    let sync_dir = dir.join(".sync");
    std::fs::create_dir_all(&sync_dir)?;
    let line = serde_json::json!({
        "rev": entry.rev,
        "path": entry.path,
        "hash": entry.hash,
    })
    .to_string();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(sync_dir.join("log"))?;
    file.write_all(line.as_bytes())?;
    file.write_all(b"\n")?;
    file.sync_all()
}

/// A trash path that does not overwrite a file already trashed.
fn trash_path(trash: &Path, rel: &str) -> PathBuf {
    let dest = trash.join(rel);
    if !dest.exists() {
        return dest;
    }
    let file_name = dest
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let parent = dest.parent().unwrap_or(trash).to_path_buf();
    for n in 2.. {
        let candidate = parent.join(format!("{file_name} {n}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dest
}

// Devices: one line per device in `data/devices`, sha256(token) hex, a space, its name.

fn devices_path(data: &Path) -> PathBuf {
    data.join("devices")
}

fn load_devices(data: &Path) -> Vec<Device> {
    let Ok(text) = std::fs::read_to_string(devices_path(data)) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(hash, name)| Device {
            hash: hash.trim().to_owned(),
            name: name.trim().to_owned(),
        })
        .filter(|d| !d.hash.is_empty() && !d.name.is_empty())
        .collect()
}

fn save_devices(data: &Path, devices: &[Device]) -> std::io::Result<()> {
    std::fs::create_dir_all(data)?;
    let mut text = String::new();
    for d in devices {
        text.push_str(&d.hash);
        text.push(' ');
        text.push_str(&d.name);
        text.push('\n');
    }
    write_atomic(&devices_path(data), text.as_bytes())
}

fn authorized(headers: &[(String, String)], data: &Path) -> bool {
    let Some(value) = header(headers, "authorization") else {
        return false;
    };
    let value = value.trim();
    if value.len() < 7 || !value[..7].eq_ignore_ascii_case("bearer ") {
        return false;
    }
    let hash = sha256_hex(value[7..].trim().as_bytes());
    load_devices(data).iter().any(|d| d.hash == hash)
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// The hash the client last saw: `X-Base: none`, or a missing header, is a new file.
fn base_hash(headers: &[(String, String)]) -> Option<String> {
    let value = header(headers, "x-base")?.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        None
    } else {
        Some(value.to_ascii_lowercase())
    }
}

fn json_response(status: u16, value: serde_json::Value) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = value.to_string().into_bytes();
    Response::from_data(body)
        .with_status_code(status)
        .with_header(Header::from_bytes(b"Content-Type", b"application/json").unwrap())
}

fn text_response(status: u16, body: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_data(body.as_bytes().to_vec())
        .with_status_code(status)
        .with_header(Header::from_bytes(b"Content-Type", b"text/plain; charset=utf-8").unwrap())
}

fn bad_request() -> Response<std::io::Cursor<Vec<u8>>> {
    text_response(400, "bad request\n")
}

fn not_found() -> Response<std::io::Cursor<Vec<u8>>> {
    text_response(404, "not found\n")
}

fn server_error() -> Response<std::io::Cursor<Vec<u8>>> {
    text_response(500, "server error\n")
}

fn conflict(current: &Option<String>) -> Response<std::io::Cursor<Vec<u8>>> {
    json_response(409, serde_json::json!({ "hash": current }))
}

fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        if percent_decode(k, true).ok()? == key {
            percent_decode(v, true).ok()
        } else {
            None
        }
    })
}

fn handle_changes(state: &State, vault: &str, since: u64) -> Response<std::io::Cursor<Vec<u8>>> {
    let Some(arc) = state.vault(vault, false) else {
        return json_response(200, serde_json::json!({ "rev": 0, "files": [] }));
    };
    let vault_state = arc.lock().unwrap();
    let mut latest: HashMap<String, Entry> = HashMap::new();
    for entry in &vault_state.entries {
        if entry.rev > since {
            latest.insert(entry.path.clone(), entry.clone());
        }
    }
    let mut files: Vec<Entry> = latest.into_values().collect();
    files.sort_by(|a, b| a.rev.cmp(&b.rev).then_with(|| a.path.cmp(&b.path)));
    let files: Vec<serde_json::Value> = files
        .iter()
        .map(|e| serde_json::json!({ "path": e.path, "hash": e.hash, "rev": e.rev }))
        .collect();
    json_response(
        200,
        serde_json::json!({ "rev": vault_state.rev, "files": files }),
    )
}

fn handle_get_file(state: &State, vault: &str, path: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    let Some(arc) = state.vault(vault, false) else {
        return not_found();
    };
    let vault_state = arc.lock().unwrap();
    match vault_state.files.get(path) {
        Some(Some(_)) => {}
        _ => return not_found(),
    }
    match std::fs::read(state.vault_dir(vault).join(path)) {
        Ok(bytes) => {
            let hash = sha256_hex(&bytes);
            Response::from_data(bytes)
                .with_header(Header::from_bytes(b"X-Hash", hash.as_bytes()).unwrap())
                .with_header(
                    Header::from_bytes(b"Content-Type", b"application/octet-stream").unwrap(),
                )
        }
        Err(_) => not_found(),
    }
}

fn read_body(reader: &mut dyn Read) -> Result<Vec<u8>, u64> {
    let mut body = Vec::new();
    match reader.take(MAX_BODY + 1).read_to_end(&mut body) {
        Ok(_) => {}
        Err(_) => return Err(0),
    }
    if body.len() as u64 > MAX_BODY {
        return Err(MAX_BODY + 1);
    }
    Ok(body)
}

fn handle_put(
    state: &State,
    vault: &str,
    path: &str,
    headers: &[(String, String)],
    reader: &mut dyn Read,
) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = match read_body(reader) {
        Ok(body) => body,
        Err(0) => return server_error(),
        Err(_) => return text_response(413, "too large\n"),
    };
    let base = base_hash(headers);
    let Some(arc) = state.vault(vault, true) else {
        return server_error();
    };
    let mut vault_state = arc.lock().unwrap();
    let current = vault_state.files.get(path).cloned().unwrap_or_default();
    if current != base {
        return conflict(&current);
    }
    let hash = sha256_hex(&body);
    if current.as_deref() == Some(hash.as_str()) {
        // Same bytes as now: no new rev.
        return json_response(
            200,
            serde_json::json!({ "rev": vault_state.rev, "hash": hash }),
        );
    }
    let dir = state.vault_dir(vault);
    if write_atomic(&dir.join(path), &body).is_err() {
        return server_error();
    }
    let entry = Entry {
        rev: vault_state.rev + 1,
        path: path.to_owned(),
        hash: Some(hash.clone()),
    };
    if append_log(&dir, &entry).is_err() {
        return server_error();
    }
    vault_state.rev = entry.rev;
    vault_state
        .files
        .insert(path.to_owned(), Some(hash.clone()));
    vault_state.entries.push(entry);
    json_response(
        200,
        serde_json::json!({ "rev": vault_state.rev, "hash": hash }),
    )
}

fn handle_delete(
    state: &State,
    vault: &str,
    path: &str,
    headers: &[(String, String)],
) -> Response<std::io::Cursor<Vec<u8>>> {
    let base = base_hash(headers);
    let Some(arc) = state.vault(vault, false) else {
        // An unknown vault is empty, so only a delete based on nothing matches.
        return if base.is_none() {
            json_response(200, serde_json::json!({ "rev": 0, "hash": null }))
        } else {
            conflict(&None)
        };
    };
    let mut vault_state = arc.lock().unwrap();
    let current = vault_state.files.get(path).cloned().unwrap_or_default();
    if current != base {
        return conflict(&current);
    }
    if current.is_none() {
        // Already absent or deleted: nothing to log.
        return json_response(
            200,
            serde_json::json!({ "rev": vault_state.rev, "hash": null }),
        );
    }
    let dir = state.vault_dir(vault);
    let src = dir.join(path);
    if src.is_file() {
        let dest = trash_path(&dir.join(".sync").join("trash"), path);
        if let Some(parent) = dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::rename(&src, &dest).is_err() {
            return server_error();
        }
    }
    let entry = Entry {
        rev: vault_state.rev + 1,
        path: path.to_owned(),
        hash: None,
    };
    if append_log(&dir, &entry).is_err() {
        return server_error();
    }
    vault_state.rev = entry.rev;
    vault_state.files.insert(path.to_owned(), None);
    vault_state.entries.push(entry);
    json_response(
        200,
        serde_json::json!({ "rev": vault_state.rev, "hash": null }),
    )
}

fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

fn handle_static(
    state: &State,
    method: &Method,
    path_raw: &str,
) -> Response<std::io::Cursor<Vec<u8>>> {
    if *method != Method::Get && *method != Method::Head {
        return text_response(405, "method not allowed\n");
    }
    let decoded = match percent_decode(path_raw, false) {
        Ok(d) => d,
        Err(()) => return bad_request(),
    };
    if decoded.contains('\\') || decoded.contains('\0') {
        return bad_request();
    }
    let rel = decoded.trim_start_matches('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return bad_request();
        }
        parts.push(part);
    }
    if !state.web.is_dir() {
        let note = format!(
            "Whorl sync server running. No web app in {} yet.\n",
            state.web.display()
        );
        return if parts.is_empty() {
            text_response(200, &note)
        } else {
            text_response(404, &note)
        };
    }
    let mut dest = state.web.clone();
    for part in &parts {
        dest.push(part);
    }
    if dest.is_dir() {
        dest.push("index.html");
    }
    if parts.is_empty() {
        dest = state.web.join("index.html");
    }
    if !dest.is_file() {
        return not_found();
    }
    let Ok(bytes) = std::fs::read(&dest) else {
        return server_error();
    };
    let type_ = content_type(&dest);
    if *method == Method::Head {
        let len = bytes.len().to_string();
        return Response::from_data(Vec::new())
            .with_header(Header::from_bytes(b"Content-Type", type_.as_bytes()).unwrap())
            .with_header(Header::from_bytes(b"Content-Length", len.as_bytes()).unwrap());
    }
    Response::from_data(bytes)
        .with_header(Header::from_bytes(b"Content-Type", type_.as_bytes()).unwrap())
}

fn dispatch(
    state: &State,
    method: &Method,
    url: &str,
    headers: &[(String, String)],
    reader: &mut dyn Read,
) -> Response<std::io::Cursor<Vec<u8>>> {
    let (path_raw, query) = match url.split_once('?') {
        Some((p, q)) => (p, q),
        None => (url, ""),
    };
    let is_api = path_raw == "/api" || path_raw.starts_with("/api/");
    if !is_api {
        return handle_static(state, method, path_raw);
    }
    if !authorized(headers, &state.data) {
        return text_response(401, "unauthorized\n");
    }
    let segs: Vec<&str> = path_raw.split('/').collect();
    if segs.len() == 3 && segs[1] == "api" && segs[2] == "vaults" {
        if *method != Method::Get {
            return text_response(405, "method not allowed\n");
        }
        return json_response(200, serde_json::json!({ "vaults": state.vault_names() }));
    }
    if segs.len() < 5 || segs[1] != "api" || segs[2] != "v" {
        return not_found();
    }
    let vault = match percent_decode(segs[3], false) {
        Ok(v) if valid_vault(&v) => v,
        _ => return bad_request(),
    };
    match segs[4] {
        "changes" if segs.len() == 5 => {
            if *method != Method::Get {
                return text_response(405, "method not allowed\n");
            }
            let since = query_param(query, "since")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            handle_changes(state, &vault, since)
        }
        "file" if segs.len() >= 6 => {
            let rel_raw = segs[5..].join("/");
            let path = match percent_decode(&rel_raw, false) {
                Ok(p) if syncable(&p) => p,
                _ => return bad_request(),
            };
            match method {
                Method::Get => handle_get_file(state, &vault, &path),
                Method::Put => handle_put(state, &vault, &path, headers, reader),
                Method::Delete => handle_delete(state, &vault, &path, headers),
                _ => text_response(405, "method not allowed\n"),
            }
        }
        _ => not_found(),
    }
}

fn handle(mut request: tiny_http::Request, state: Arc<State>) {
    let method = request.method().clone();
    let url = request.url().to_owned();
    let headers: Vec<(String, String)> = request
        .headers()
        .iter()
        .map(|h| {
            (
                h.field.as_str().as_str().to_ascii_lowercase(),
                h.value.as_str().to_owned(),
            )
        })
        .collect();
    let response = {
        let mut reader = request.as_reader();
        dispatch(&state, &method, &url, &headers, &mut reader)
    };
    let _ = request.respond(response);
}

const USAGE: &str = "whorl-server [--data DIR] [--port PORT] [--listen HOST] [--web DIR]
  add-device NAME       print a new device token, once
  remove-device NAME
  devices               list device names

Defaults: data ./data, port 8080, listen 127.0.0.1, web folder `web` beside the data folder.
WHORL_DATA, WHORL_PORT, WHORL_LISTEN and WHORL_WEB work too.";

struct Options {
    data: PathBuf,
    port: u16,
    listen: String,
    web: Option<PathBuf>,
}

enum Command {
    Serve,
    AddDevice(String),
    RemoveDevice(String),
    Devices,
}

fn parse_args() -> Result<(Options, Command), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut data: Option<PathBuf> = None;
    let mut port: Option<String> = None;
    let mut listen: Option<String> = None;
    let mut web: Option<PathBuf> = None;
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_owned(), Some(v.to_owned())),
            _ => (arg.clone(), None),
        };
        let value = |args: &Vec<String>, i: &mut usize| -> Result<String, String> {
            if let Some(v) = &inline {
                return Ok(v.clone());
            }
            *i += 1;
            args.get(*i).cloned().ok_or_else(|| USAGE.to_owned())
        };
        match flag.as_str() {
            "--data" => data = Some(PathBuf::from(value(&args, &mut i)?)),
            "--port" => port = Some(value(&args, &mut i)?),
            "--listen" => listen = Some(value(&args, &mut i)?),
            "--web" => web = Some(PathBuf::from(value(&args, &mut i)?)),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ if flag.starts_with('-') => return Err(format!("unknown option {flag}\n{USAGE}")),
            _ => positional.push(arg.clone()),
        }
        i += 1;
    }
    let data = data
        .or_else(|| std::env::var_os("WHORL_DATA").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("data"));
    let port_text = port
        .or_else(|| std::env::var("WHORL_PORT").ok())
        .unwrap_or_else(|| "8080".to_owned());
    let port: u16 = port_text
        .parse()
        .map_err(|_| format!("bad port {port_text}\n{USAGE}"))?;
    let listen = listen
        .or_else(|| std::env::var("WHORL_LISTEN").ok())
        .unwrap_or_else(|| "127.0.0.1".to_owned());
    let web = web.or_else(|| std::env::var_os("WHORL_WEB").map(PathBuf::from));
    let options = Options {
        data,
        port,
        listen,
        web,
    };
    let command = match positional.as_slice() {
        [] => Command::Serve,
        [cmd, name] if cmd == "add-device" => Command::AddDevice(name.clone()),
        [cmd, name] if cmd == "remove-device" => Command::RemoveDevice(name.clone()),
        [cmd] if cmd == "devices" => Command::Devices,
        _ => return Err(USAGE.to_owned()),
    };
    Ok((options, command))
}

fn default_web(data: &Path) -> PathBuf {
    match data.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join("web"),
        _ => PathBuf::from("web"),
    }
}

fn valid_device_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.contains('\n') && !name.contains('\r')
}

fn add_device(data: &Path, name: &str) -> i32 {
    if !valid_device_name(name) {
        eprintln!("bad device name");
        return 2;
    }
    let mut token = [0u8; 32];
    if getrandom::fill(&mut token).is_err() {
        eprintln!("could not make a random token");
        return 1;
    }
    let token = hex(&token);
    let mut devices = load_devices(data);
    let device = Device {
        name: name.to_owned(),
        hash: sha256_hex(token.as_bytes()),
    };
    // A name that is already there gets a new token, and the old one stops working.
    match devices.iter_mut().find(|d| d.name == name) {
        Some(existing) => existing.hash = device.hash,
        None => devices.push(device),
    }
    match save_devices(data, &devices) {
        Ok(()) => {
            println!("{token}");
            0
        }
        Err(e) => {
            eprintln!("could not save devices: {e}");
            1
        }
    }
}

fn remove_device(data: &Path, name: &str) -> i32 {
    let mut devices = load_devices(data);
    let before = devices.len();
    devices.retain(|d| d.name != name);
    if devices.len() == before {
        eprintln!("no device named {name}");
        return 1;
    }
    match save_devices(data, &devices) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("could not save devices: {e}");
            1
        }
    }
}

fn serve(options: Options) -> i32 {
    let data = options.data.clone();
    if let Err(e) = std::fs::create_dir_all(data.join("vaults")) {
        eprintln!("could not make {}: {e}", data.display());
        return 1;
    }
    let web = options
        .web
        .clone()
        .unwrap_or_else(|| default_web(&options.data));
    let state = Arc::new(State {
        data: options.data.clone(),
        web,
        vaults: Mutex::new(HashMap::new()),
    });
    // Rebuild every vault's index from its log.
    state.vault_names();
    let server = match Server::http((options.listen.as_str(), options.port)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!(
                "could not listen on {}:{}: {e}",
                options.listen, options.port
            );
            return 1;
        }
    };
    println!(
        "whorl-server listening on http://{}:{} (data: {})",
        options.listen,
        options.port,
        options.data.display()
    );
    let _ = std::io::stdout().flush();
    for request in server.incoming_requests() {
        let state = state.clone();
        std::thread::spawn(move || handle(request, state));
    }
    0
}

fn main() {
    let (options, command) = match parse_args() {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    let code = match command {
        Command::Serve => serve(options),
        Command::AddDevice(name) => add_device(&options.data, &name),
        Command::RemoveDevice(name) => remove_device(&options.data, &name),
        Command::Devices => {
            for device in load_devices(&options.data) {
                println!("{}", device.name);
            }
            0
        }
    };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syncable_paths() {
        assert!(syncable("2026-12-07.whorl"));
        assert!(syncable("Notes/Bread.whorl"));
        assert!(syncable("Attachments/cat.png"));
        assert!(syncable("Attachments/sub/cat.png"));
        assert!(syncable(".whorl-lock"));
        assert!(!syncable(
            ".history/2026-12-07.whorl/2026-12-07 14.03.22.whorl"
        ));
        assert!(!syncable(".sync/log"));
        assert!(!syncable(".sync/Notes/Bread.whorl"));
        assert!(!syncable("notes.txt"));
        assert!(!syncable("Notes/Bread.whorl.part"));
        assert!(!syncable("../evil.whorl"));
        assert!(!syncable("Notes/../../evil.whorl"));
        assert!(!syncable("/2026-12-07.whorl"));
        assert!(!syncable("Notes\\Bread.whorl"));
        assert!(!syncable("Attachments"));
        assert!(!syncable(""));
        assert!(!syncable(".whorl-lock/extra"));
        assert!(!syncable("sub/.whorl-lock"));
    }

    #[test]
    fn vault_names() {
        assert!(valid_vault("Journal"));
        assert!(valid_vault("My Journal-2_x"));
        assert!(!valid_vault(""));
        assert!(!valid_vault(".."));
        assert!(!valid_vault("a/b"));
        assert!(!valid_vault("a.b"));
        assert!(!valid_vault("   "));
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(
            percent_decode("Notes%2FBread.whorl", false).unwrap(),
            "Notes/Bread.whorl"
        );
        assert_eq!(percent_decode("My%20Vault", false).unwrap(), "My Vault");
        assert_eq!(percent_decode("%2e%2e%2fevil", false).unwrap(), "../evil");
        assert_eq!(percent_decode("a+b", false).unwrap(), "a+b");
        assert_eq!(percent_decode("a+b", true).unwrap(), "a b");
        assert!(percent_decode("%zz", false).is_err());
        assert!(percent_decode("%2", false).is_err());
    }
}
