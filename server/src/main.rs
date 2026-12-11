use base64::Engine;
use flate2::write::GzEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tiny_http::{Header, Method, Response, Server};

mod web;

const MAX_BODY: u64 = 256 * 1024 * 1024;
/// Total file bytes in one batched read answer (SYNC.md): past this the
/// server stops at a whole file and the client asks again for the rest.
const BATCH_READ_CAP: usize = 4 * 1024 * 1024;
/// Responses smaller than this go out as they are, gzip or not.
const GZIP_MIN: usize = 512;
/// The empty file that stands for its folder, so empty folders sync too.
const FOLDER_MARK: &str = ".folder";
/// Where the signed release list lives (the same one the apps update from),
/// unless `--update-url`/`WHORL_UPDATE_URL` says otherwise.
const UPDATE_SITE: &str = "https://ryanlatimer.dev/whorl";
/// The public half of the key `tools/publish.sh` signs `latest.txt` with,
/// as in the apps (`src/update.rs`), unless `--update-key` says otherwise.
const UPDATE_KEY: &str = "RWRIjN2vBZobboLX9oPyPMSfY6hYfK7I4Pqsdx9l62xZdKzW6rK/H2y6";
const UPDATE_LIST_CAP: u64 = 1024 * 1024;
const UPDATE_FILE_CAP: u64 = 512 * 1024 * 1024;
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// One self-update in flight (or the last attempt's failure), for `GET /api/server`.
#[derive(Default)]
struct UpdateState {
    updating: bool,
    /// The version being installed, while one is.
    latest: Option<String>,
    error: Option<String>,
}

/// A newer server release from the signed list: its version, archive file
/// name, and the hash the signature vouches for.
struct NewRelease {
    version: String,
    file: String,
    sha256: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Lock, recovering from a poisoned mutex so one bad request cannot wedge
/// a vault (or every vault) for the life of the process.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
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

/// Only what SYNC.md says syncs: `.whorl-lock`, every `*.whorl`, and everything
/// in `Attachments/`, with no part empty, starting with `.` or over 255 bytes,
/// no `\` or NUL, and no `.part`/`.tmp` name. All case-sensitive.
fn syncable(path: &str) -> bool {
    if path == ".whorl-lock" {
        return true;
    }
    if path.is_empty() || path.contains('\\') || path.contains('\0') {
        return false;
    }
    let parts: Vec<&str> = path.split('/').collect();
    let (name, folders) = parts.split_last().unwrap_or((&"", &[]));
    if !folders.is_empty() && *name == FOLDER_MARK && folders.iter().all(|p| !p.is_empty() && !p.starts_with('.') && p.len() <= 255) {
        return true;
    }
    if parts.iter().any(|p| p.is_empty() || p.starts_with('.') || p.len() > 255) {
        return false;
    }
    if name.ends_with(".part") || name.ends_with(".tmp") {
        return false;
    }
    (!folders.is_empty() && parts[0] == "Attachments") || name.ends_with(".whorl")
}

#[derive(Clone)]
struct Entry {
    rev: u64,
    path: String,
    hash: Option<String>,
}

struct VaultState {
    rev: u64,
    // Latest entry per path; its hash is None after a delete.
    latest: HashMap<String, Entry>,
    // Hash chain over the log (SYNC.md): chains[r] is the chain at rev r,
    // chains[0] the genesis. Rebuilt from the log as it loads, so logs
    // written before chains carry no extra field.
    chains: Vec<String>,
}

impl VaultState {
    /// Records `entry` as landed: rev, latest per path, and the chain step
    /// over it. Revs land in order here; a gap (a torn log's doing) repeats
    /// the previous chain so indices stay aligned.
    fn commit(&mut self, entry: Entry) {
        let prev = chain_at(&self.chains, self.rev);
        let chain = chain_step(&prev, &entry);
        while self.chains.len() < entry.rev as usize {
            self.chains.push(prev.clone());
        }
        if self.chains.len() == entry.rev as usize {
            self.chains.push(chain);
        } else {
            self.chains[entry.rev as usize] = chain;
        }
        if entry.rev > self.rev {
            self.rev = entry.rev;
        }
        self.latest.insert(entry.path.clone(), entry);
    }
}

/// The chain before any entry: SHA-256 of nothing.
fn genesis_chain() -> String {
    sha256_hex(b"")
}

/// One step of the chain over a log entry (SYNC.md): SHA-256 of the previous
/// chain, the rev, the path and the hash (empty for a delete), one per line.
fn chain_step(prev: &str, entry: &Entry) -> String {
    sha256_hex(format!("{prev}\n{}\n{}\n{}", entry.rev, entry.path, entry.hash.as_deref().unwrap_or("")).as_bytes())
}

/// The chain at `rev`: the last one recorded when `rev` is past the log's end
/// (a client asking from beyond a restored server's rev resets anyway).
fn chain_at(chains: &[String], rev: u64) -> String {
    chains.get(rev as usize).cloned().unwrap_or_else(|| chains.last().cloned().unwrap_or_else(genesis_chain))
}

struct Device {
    name: String,
    hash: String,
}

struct State {
    data: PathBuf,
    web: PathBuf,
    vaults: Mutex<HashMap<String, Arc<Mutex<VaultState>>>>,
    /// Folder holding `latest.txt` for self-updates, and its signing key.
    update_url: String,
    update_key: String,
    update: Mutex<UpdateState>,
}

impl State {
    fn vault_dir(&self, vault: &str) -> PathBuf {
        self.data.join("vaults").join(vault)
    }

    /// The state for a vault, loaded from its log. With `create`, the vault's
    /// folders are made if they are not there yet.
    fn vault(&self, name: &str, create: bool) -> Option<Arc<Mutex<VaultState>>> {
        let mut vaults = lock(&self.vaults);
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
        let mut names: HashSet<String> = lock(&self.vaults).keys().cloned().collect();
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

/// Hash a file by streaming it, so a big attachment loads in constant memory.
fn file_hash(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            return Some(hex(&hasher.finalize()));
        }
        hasher.update(&buffer[..read]);
    }
}

/// Rebuild a vault's index from its `.sync/log`, then make the log match the
/// files that are actually there. A crash between the log and the file write
/// (either order a crash can land) leaves the two disagreeing; the disk is
/// what can be served, so a corrective entry is logged for each such path.
fn load_vault(dir: &Path) -> VaultState {
    let mut state = VaultState {
        rev: 0,
        latest: HashMap::new(),
        chains: vec![genesis_chain()],
    };
    if let Ok(bytes) = std::fs::read(dir.join(".sync").join("log")) {
        // Per line, as bytes: a torn last line (even one split inside a
        // multi-byte character) is skipped, not allowed to lose the log.
        for line in bytes.split(|b| *b == b'\n') {
            let Ok(line) = std::str::from_utf8(line) else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let (Some(rev), Some(path)) = (
                value.get("rev").and_then(|v| v.as_u64()),
                value.get("path").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            if !syncable(path) {
                continue;
            }
            let hash = match value.get("hash") {
                Some(serde_json::Value::String(h)) => Some(h.clone()),
                Some(serde_json::Value::Null) => None,
                _ => continue,
            };
            state.commit(Entry {
                rev,
                path: path.to_owned(),
                hash,
            });
        }
    }
    let mut paths: Vec<String> = state.latest.keys().cloned().collect();
    paths.sort();
    for path in paths {
        let on_disk = dir.join(&path);
        // The hash of what is on disk, or None if nothing is there.
        let disk_hash = if on_disk.is_file() {
            match file_hash(&on_disk) {
                Some(hash) => Some(hash),
                None => continue,
            }
        } else if on_disk.exists() {
            continue;
        } else {
            None
        };
        if disk_hash == state.latest[&path].hash {
            continue;
        }
        state.rev += 1;
        let entry = Entry {
            rev: state.rev,
            path: path.clone(),
            hash: disk_hash,
        };
        let _ = append_log(dir, &entry);
        state.commit(entry);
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

/// Best effort: make a rename or a new file in this folder survive a crash.
fn sync_dir(dir: &Path) {
    if let Ok(dir) = std::fs::File::open(dir) {
        let _ = dir.sync_all();
    }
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
                    .and_then(|()| std::fs::rename(&tmp, path))
                    .map(|()| sync_dir(parent));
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
    let folder = dir.join(".sync");
    std::fs::create_dir_all(&folder)?;
    let mut text = serde_json::json!({
        "rev": entry.rev,
        "path": entry.path,
        "hash": entry.hash,
    })
    .to_string();
    text.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(folder.join("log"))?;
    // A crash can leave a torn last line with no newline; start this entry
    // on its own line instead of gluing it to the torn one.
    if file.metadata()?.len() > 0 {
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0u8; 1];
        if file.read(&mut last)? == 1 && last[0] != b'\n' {
            file.write_all(b"\n")?;
        }
    }
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    sync_dir(&folder);
    Ok(())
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
    let Ok(bytes) = std::fs::read(devices_path(data)) else {
        return Vec::new();
    };
    // Lossy on purpose: one bad byte in a name must not lock every device out.
    let text = String::from_utf8_lossy(&bytes);
    text.lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(hash, name)| Device {
            hash: hash.trim().to_ascii_lowercase(),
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
    let Some(scheme) = value.get(..7) else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("bearer ") {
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

fn accepts_gzip(headers: &[(String, String)]) -> bool {
    header(headers, "accept-encoding").is_some_and(|v| {
        v.split(',')
            .any(|t| t.trim().split(';').next().is_some_and(|t| t.eq_ignore_ascii_case("gzip")))
    })
}

/// JSON as `json_response`, gzipped when the client accepts it and the body
/// is worth it (changes and batch answers, mostly).
fn json_response_h(
    headers: &[(String, String)],
    status: u16,
    value: serde_json::Value,
) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = value.to_string().into_bytes();
    let mut response =
        Response::from_data(body.clone())
            .with_status_code(status)
            .with_header(Header::from_bytes(b"Content-Type", b"application/json").unwrap());
    if body.len() >= GZIP_MIN && accepts_gzip(headers) {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        if encoder.write_all(&body).is_ok()
            && let Ok(gzipped) = encoder.finish()
        {
            response = Response::from_data(gzipped)
                .with_status_code(status)
                .with_header(Header::from_bytes(b"Content-Type", b"application/json").unwrap())
                .with_header(Header::from_bytes(b"Content-Encoding", b"gzip").unwrap());
        }
    }
    response
}

/// The vault rev and its chain as an ETag: `"rev-7-<chain>"`. Carrying the
/// chain means a restored server whose rev climbed back to the client's
/// doesn't answer a poll 304 as if nothing had changed.
fn rev_etag(rev: u64, chain: &str) -> String {
    format!("\"rev-{rev}-{chain}\"")
}

fn etag_response(rev: u64, chain: &str) -> Header {
    Header::from_bytes(b"ETag", rev_etag(rev, chain).as_bytes()).unwrap()
}

/// Whether `If-None-Match` asks for exactly this rev at this chain. The
/// older `"rev-7"` form (no chain) is accepted too, so a client from before
/// chains still gets its cheap 304 from a newer server.
fn if_none_match(headers: &[(String, String)], rev: u64, chain: &str) -> bool {
    let legacy = format!("\"rev-{rev}\"");
    header(headers, "if-none-match").is_some_and(|v| {
        let v = v.trim();
        let v = v.strip_prefix("W/").map_or(v, |w| w.trim());
        v == rev_etag(rev, chain) || v == legacy
    })
}

fn not_modified(rev: u64, chain: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_data(Vec::new())
        .with_status_code(304)
        .with_header(etag_response(rev, chain))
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

// ---- Self-update (POST /api/update) ----
//
// The server updates itself the way the desktop apps do (src/update.rs): it
// reads the signed `latest.txt` from the release site, and only the archive
// that list names, at the hash the signature vouches for, is downloaded,
// unpacked beside the running program and swapped in — the new binary and
// the web app together — after which this process replaces itself with the
// new one (`exec`, so the supervisor and the listening socket stay put).
// Nothing is installed unless the signature verifies against the key above.
// Where the program and web folder can't be written (a read-only install),
// the attempt fails and says so in `GET /api/server`'s `error`; the old
// server keeps running throughout.

fn version_number(v: &str) -> Option<Vec<u32>> {
    let parts: Vec<u32> = v.split('.').map(|n| n.parse().ok()).collect::<Option<Vec<_>>>()?;
    (parts.len() == 3).then_some(parts)
}

/// What the signed `list` has for the server, if it's newer than `now`: a
/// `version` line then `server <sha256> <file>`, as the apps read theirs.
fn newer_release(list: &str, signature: &str, key: &str, now: &str) -> Result<Option<NewRelease>, String> {
    let key = minisign_verify::PublicKey::from_base64(key).map_err(|e| e.to_string())?;
    let signature = minisign_verify::Signature::decode(signature).map_err(|e| e.to_string())?;
    key.verify(list.as_bytes(), &signature, false).map_err(|e| e.to_string())?;
    parse_release(list, now)
}

/// The server line of an already-verified list (see `newer_release`).
fn parse_release(list: &str, now: &str) -> Result<Option<NewRelease>, String> {
    let line = |name: &str| list.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(' '));
    let bad = || "the release list doesn't read right".to_owned();
    let version = line("version").ok_or_else(bad)?;
    let number = |v: &str| version_number(v).ok_or_else(bad);
    if number(version)? <= number(now)? {
        return Ok(None);
    }
    let (sha256, file) = line("server").and_then(|l| l.split_once(' ')).ok_or_else(bad)?;
    let plain = file.starts_with("whorl-") && file.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !plain {
        return Err(bad());
    }
    Ok(Some(NewRelease { version: version.into(), file: file.into(), sha256: sha256.into() }))
}

fn fetch_update(url: &str, cap: u64) -> Result<Vec<u8>, String> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(600)))
            .build(),
    );
    let mut response = agent.get(url).call().map_err(|e| format!("couldn't fetch {url}: {e}"))?;
    response
        .body_mut()
        .with_config()
        .limit(cap)
        .read_to_vec()
        .map_err(|e| format!("couldn't read {url}: {e}"))
}

/// The release `latest.txt` at `site` offers this server, if any.
fn check_latest(site: &str, key: &str) -> Result<Option<NewRelease>, String> {
    let base = site.trim_end_matches('/');
    let list = String::from_utf8(fetch_update(&format!("{base}/latest.txt"), UPDATE_LIST_CAP)?)
        .map_err(|_| "the release list wasn't text".to_owned())?;
    let signature = String::from_utf8(fetch_update(&format!("{base}/latest.txt.minisig"), UPDATE_LIST_CAP)?)
        .map_err(|_| "the release signature wasn't text".to_owned())?;
    newer_release(&list, &signature, key, env!("CARGO_PKG_VERSION"))
}

/// Move `src` to `dst`, copying when a rename can't cross filesystems.
fn move_path(src: &Path, dst: &Path) -> std::io::Result<()> {
    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            if src.is_dir() {
                copy_dir(src, dst)?;
                std::fs::remove_dir_all(src)
            } else {
                std::fs::copy(src, dst)?;
                if let Ok(meta) = std::fs::metadata(src) {
                    let _ = std::fs::set_permissions(dst, meta.permissions());
                }
                std::fs::remove_file(src)
            }
        }
        Err(e) => Err(e),
    }
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let there = dst.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), there.as_path())?;
        } else {
            std::fs::copy(entry.path(), there)?;
        }
    }
    Ok(())
}

/// Swap the unpacked `new_binary` (and `new_web`, when there is one) in for
/// the running `exe` and `web`, keeping the old pair under `staging` until
/// both have landed, so a failure part way puts the old pair back. Returns a
/// plain sentence for the client on failure.
fn install_release(new_binary: &Path, new_web: Option<&Path>, exe: &Path, web: &Path, staging: &Path) -> Result<(), String> {
    let err = |what: &str, e: &std::io::Error| format!("couldn't {what}: {e}");
    let (old_binary, old_web) = (staging.join("old-server"), staging.join("old-web"));
    let mut web_taken = false;
    if let Some(new_web) = new_web {
        if web.exists() {
            move_path(web, &old_web).map_err(|e| err("set the old web app aside", &e))?;
            web_taken = true;
        }
        if let Some(parent) = web.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = move_path(new_web, web) {
            if web_taken {
                let _ = move_path(&old_web, web);
            }
            return Err(err("put the new web app in place", &e));
        }
    }
    let rollback_web = |web_taken: bool| {
        if web_taken {
            let _ = std::fs::remove_dir_all(web);
            let _ = move_path(&old_web, web);
        }
    };
    if let Err(e) = move_path(exe, &old_binary) {
        rollback_web(web_taken);
        return Err(err("set the old server aside", &e));
    }
    if let Err(e) = move_path(new_binary, exe) {
        let _ = move_path(&old_binary, exe);
        rollback_web(web_taken);
        return Err(err("put the new server in place", &e));
    }
    Ok(())
}

/// Download `release`, check it, and put it in place of `exe`. Runs on its
/// own thread while this process keeps answering; `exec` at the end is what
/// ends it. `exe` is read before anything moves: afterwards `/proc` would
/// name the set-aside copy, in a staging folder this is about to delete.
/// `Err` is a sentence a client can be shown.
fn download_and_install(state: &State, release: &NewRelease, exe: &Path) -> Result<(), String> {
    let err_line = "the server couldn't update itself";
    let exe = exe.to_owned();
    let Some(exe_dir) = exe.parent().map(Path::to_owned) else {
        return Err(format!("{err_line}: the server has no folder"));
    };
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let staging = exe_dir.join(format!(".whorl-server-update-{}-{n}", std::process::id()));
    let fresh = staging.join("new");
    let installed = (|| -> Result<(), String> {
        std::fs::create_dir_all(&fresh).map_err(|e| format!("couldn't set up the update: {e}"))?;
        let base = state.update_url.trim_end_matches('/');
        let archive = fetch_update(&format!("{base}/{}", release.file), UPDATE_FILE_CAP)?;
        let archive_path = staging.join(&release.file);
        std::fs::write(&archive_path, &archive).map_err(|e| format!("couldn't save the download: {e}"))?;
        if file_hash(&archive_path).as_deref() != Some(release.sha256.as_str()) {
            return Err("the download isn't the one that was signed".into());
        }
        // `tar` comes with the systems the server runs on, as in src/update.rs.
        let unpacked = std::process::Command::new("tar")
            .args(["-xzf"])
            .arg(&archive_path)
            .arg("-C")
            .arg(&fresh)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        match unpacked {
            Ok(s) if s.success() => {}
            _ => return Err("the download couldn't be unpacked".into()),
        }
        let new_binary = fresh.join("whorl-server");
        if !new_binary.is_file() {
            return Err("the download has no server in it".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&new_binary, std::fs::Permissions::from_mode(0o755));
        }
        // A server that doesn't run at all must not replace this one.
        let runs = std::process::Command::new(&new_binary)
            .arg("--help")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !runs {
            return Err("the downloaded server doesn't run".into());
        }
        // Only a server that serves the web app gets the new one: without
        // one (the systemd setup), its default folder may not be writable.
        let new_web = fresh.join("web");
        let new_web = (new_web.is_dir() && state.web.is_dir()).then_some(new_web.as_path());
        install_release(&new_binary, new_web, &exe, &state.web, &staging)?;
        if let Some(parent) = exe.parent() {
            sync_dir(parent);
        }
        if let Some(parent) = state.web.parent() {
            sync_dir(parent);
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&staging);
    installed
}

/// Become the program now in `exe`'s place, with this one's arguments.
/// Only returns when it couldn't.
#[cfg(unix)]
fn exec_self(exe: &Path) -> String {
    use std::os::unix::process::CommandExt;
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let error = std::process::Command::new(exe).args(&args).exec();
    format!("couldn't restart itself ({error})")
}

#[cfg(not(unix))]
fn exec_self(_exe: &Path) -> String {
    "couldn't restart itself on this system — restart whorl-server by hand".into()
}

fn run_update(state: Arc<State>, release: NewRelease) {
    let failed = |state: &State, message: String| {
        let mut update = lock(&state.update);
        update.updating = false;
        update.latest = None;
        update.error = Some(message);
    };
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return failed(&state, format!("the server couldn't update itself: {e}")),
    };
    match download_and_install(&state, &release, &exe) {
        Ok(()) => {
            // Wait out every write under way and hold the vaults, so `exec`
            // never lands half way through one.
            let vaults: Vec<_> = lock(&state.vaults).values().cloned().collect();
            let held: Vec<_> = vaults.iter().map(|v| lock(v)).collect();
            let message = exec_self(&exe);
            drop(held);
            failed(&state, format!("the new server is in place, but it {message}"));
        }
        Err(message) => failed(&state, message),
    }
}

fn update_json(status: &str, latest: Option<&str>, error: Option<&str>) -> Response<std::io::Cursor<Vec<u8>>> {
    let code = match status {
        "current" => 200,
        "updating" => 202,
        _ => 502,
    };
    json_response(
        code,
        serde_json::json!({ "status": status, "version": env!("CARGO_PKG_VERSION"), "latest": latest, "error": error }),
    )
}

/// `GET /api/server`: this server's version, and whether an update is under way.
fn handle_server_info(state: &State) -> Response<std::io::Cursor<Vec<u8>>> {
    let update = lock(&state.update);
    json_response(
        200,
        serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            // Takes `.folder` markers (older servers refuse them).
            "folders": true,
            "updating": update.updating,
            "latest": update.latest,
            "error": update.error,
        }),
    )
}

/// `POST /api/update`: check the signed release now; if there's a newer
/// server, fetch and install it in the background and answer `updating`.
fn handle_update(state: &Arc<State>) -> Response<std::io::Cursor<Vec<u8>>> {
    {
        let update = lock(&state.update);
        if update.updating {
            return update_json("updating", update.latest.as_deref(), None);
        }
    }
    let checked = check_latest(&state.update_url, &state.update_key);
    // Another ask may have started an install while this one checked.
    let mut update = lock(&state.update);
    if update.updating {
        return update_json("updating", update.latest.as_deref(), None);
    }
    match checked {
        Err(e) => {
            update.error = Some(e.clone());
            update_json("failed", None, Some(&e))
        }
        Ok(None) => {
            update.error = None;
            update_json("current", None, None)
        }
        Ok(Some(release)) => {
            let latest = release.version.clone();
            *update = UpdateState { updating: true, latest: Some(latest.clone()), error: None };
            let thread_state = state.clone();
            std::thread::spawn(move || run_update(thread_state, release));
            update_json("updating", Some(&latest), None)
        }
    }
}

fn handle_changes(
    state: &State,
    vault: &str,
    since: u64,
    headers: &[(String, String)],
) -> Response<std::io::Cursor<Vec<u8>>> {
    let Some(arc) = state.vault(vault, false) else {
        let genesis = genesis_chain();
        if since == 0 && if_none_match(headers, 0, &genesis) {
            return not_modified(0, &genesis);
        }
        return json_response_h(
            headers,
            200,
            serde_json::json!({ "rev": 0, "chain": genesis, "since_chain": genesis, "files": [] }),
        )
        .with_header(etag_response(0, &genesis));
    };
    let vault_state = lock(&arc);
    let chain = chain_at(&vault_state.chains, vault_state.rev);
    // Cheap poll: the client already has this rev (at this chain — the ETag
    // carries it) and asks with its ETag. `since` must be the rev itself, so
    // a reset server still answers 200 and the client starts again.
    if since == vault_state.rev && if_none_match(headers, vault_state.rev, &chain) {
        return not_modified(vault_state.rev, &chain);
    }
    let mut files: Vec<&Entry> = vault_state
        .latest
        .values()
        .filter(|e| e.rev > since)
        .collect();
    files.sort_by(|a, b| a.rev.cmp(&b.rev).then_with(|| a.path.cmp(&b.path)));
    let files: Vec<serde_json::Value> = files
        .iter()
        .map(|e| serde_json::json!({ "path": e.path, "hash": e.hash, "rev": e.rev }))
        .collect();
    let since_chain = chain_at(&vault_state.chains, since);
    json_response_h(
        headers,
        200,
        serde_json::json!({ "rev": vault_state.rev, "chain": chain, "since_chain": since_chain, "files": files }),
    )
    .with_header(etag_response(vault_state.rev, &chain))
}

fn handle_get_file(state: &State, vault: &str, path: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    let Some(arc) = state.vault(vault, false) else {
        return not_found();
    };
    let vault_state = lock(&arc);
    let Some(expected) = vault_state.latest.get(path).and_then(|e| e.hash.clone()) else {
        return not_found();
    };
    match std::fs::read(state.vault_dir(vault).join(path)) {
        Ok(bytes) => {
            let hash = sha256_hex(&bytes);
            if hash != expected {
                // The disk and the log disagree (edited outside the server,
                // say). Do not hand out bytes under the wrong hash.
                return server_error();
            }
            Response::from_data(bytes)
                .with_header(Header::from_bytes(b"X-Hash", hash.as_bytes()).unwrap())
                .with_header(
                    Header::from_bytes(b"Content-Type", b"application/octet-stream").unwrap(),
                )
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => not_found(),
        Err(_) => server_error(),
    }
}

/// The hash the log last recorded for a path, if it is present.
fn current_hash(vault_state: &VaultState, path: &str) -> Option<String> {
    vault_state.latest.get(path).and_then(|e| e.hash.clone())
}

/// The log entry was appended but the file side failed, so log the old hash
/// again and leave memory matching the log.
fn roll_back(vault_state: &mut VaultState, dir: &Path, committed: Entry, current: Option<String>) {
    let back = Entry {
        rev: committed.rev + 1,
        path: committed.path.clone(),
        hash: current,
    };
    if append_log(dir, &back).is_ok() {
        // Both lines are in the log now, so the chain steps over both, as
        // it will when the log is read back.
        vault_state.commit(committed);
        vault_state.commit(back);
    } else {
        vault_state.commit(committed);
    }
}

/// Err(0) is an IO error; Err(MAX_BODY + 1) means the body was too large.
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

/// One write's fate, shared by the single-file endpoints and the batch one.
enum Applied {
    /// `chain` is the vault's chain at `rev` once the write has landed (or
    /// already stood there, for same-bytes writes).
    Done { rev: u64, hash: Option<String>, chain: String },
    Conflict { hash: Option<String> },
}

/// Writes `body` at `path` if the server's hash is still `base`. Err(()) is
/// an IO failure (the entry was rolled back, as the single endpoints do).
fn apply_put(
    state: &State,
    vault: &str,
    vault_state: &mut VaultState,
    path: &str,
    body: &[u8],
    base: Option<String>,
) -> Result<Applied, ()> {
    let current = current_hash(vault_state, path);
    if current != base {
        return Ok(Applied::Conflict { hash: current });
    }
    let hash = sha256_hex(body);
    if current.as_deref() == Some(hash.as_str()) {
        // Same bytes as now: no new rev.
        return Ok(Applied::Done {
            rev: vault_state.rev,
            hash: Some(hash),
            chain: chain_at(&vault_state.chains, vault_state.rev),
        });
    }
    let dir = state.vault_dir(vault);
    let entry = Entry {
        rev: vault_state.rev + 1,
        path: path.to_owned(),
        hash: Some(hash.clone()),
    };
    // Log first, then write the file. A crash in between is rolled back
    // against the disk when the vault next loads (see load_vault).
    if append_log(&dir, &entry).is_err() {
        return Err(());
    }
    if write_atomic(&dir.join(path), body).is_err() {
        roll_back(vault_state, &dir, entry, current);
        return Err(());
    }
    let rev = entry.rev;
    vault_state.commit(entry);
    Ok(Applied::Done {
        rev,
        hash: Some(hash),
        chain: chain_at(&vault_state.chains, rev),
    })
}

/// Deletes `path` if the server's hash is still `base`; moves it to trash.
fn apply_delete(
    state: &State,
    vault: &str,
    vault_state: &mut VaultState,
    path: &str,
    base: Option<String>,
) -> Result<Applied, ()> {
    let current = current_hash(vault_state, path);
    if current != base {
        return Ok(Applied::Conflict { hash: current });
    }
    if current.is_none() {
        // Already absent or deleted: nothing to log.
        return Ok(Applied::Done {
            rev: vault_state.rev,
            hash: None,
            chain: chain_at(&vault_state.chains, vault_state.rev),
        });
    }
    let dir = state.vault_dir(vault);
    let entry = Entry {
        rev: vault_state.rev + 1,
        path: path.to_owned(),
        hash: None,
    };
    // Log first, then move the file (see apply_put).
    if append_log(&dir, &entry).is_err() {
        return Err(());
    }
    let src = dir.join(path);
    if src.is_file() {
        let dest = trash_path(&dir.join(".sync").join("trash"), path);
        if let Some(parent) = dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::rename(&src, &dest).is_err() {
            roll_back(vault_state, &dir, entry, current);
            return Err(());
        }
    }
    let rev = entry.rev;
    vault_state.commit(entry);
    Ok(Applied::Done {
        rev,
        hash: None,
        chain: chain_at(&vault_state.chains, rev),
    })
}

fn applied_response(applied: &Applied) -> Response<std::io::Cursor<Vec<u8>>> {
    match applied {
        Applied::Done { rev, hash, chain } => {
            json_response(200, serde_json::json!({ "rev": rev, "hash": hash, "chain": chain }))
        }
        Applied::Conflict { hash } => conflict(hash),
    }
}

fn applied_json(path: &str, applied: &Applied) -> serde_json::Value {
    match applied {
        Applied::Done { rev, hash, chain } => {
            serde_json::json!({ "path": path, "status": "ok", "rev": rev, "hash": hash, "chain": chain })
        }
        Applied::Conflict { hash } => {
            serde_json::json!({ "path": path, "status": "conflict", "hash": hash })
        }
    }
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
    // A conflict on a vault that does not exist is still just a conflict:
    // do not create the vault for a write that is not going to happen.
    let arc = match state.vault(vault, false) {
        Some(arc) => arc,
        None if base.is_none() => match state.vault(vault, true) {
            Some(arc) => arc,
            None => return server_error(),
        },
        None => return conflict(&None),
    };
    let mut vault_state = lock(&arc);
    match apply_put(state, vault, &mut vault_state, path, &body, base) {
        Ok(applied) => applied_response(&applied),
        Err(()) => server_error(),
    }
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
            json_response(200, serde_json::json!({ "rev": 0, "hash": null, "chain": genesis_chain() }))
        } else {
            conflict(&None)
        };
    };
    let mut vault_state = lock(&arc);
    match apply_delete(state, vault, &mut vault_state, path, base) {
        Ok(applied) => applied_response(&applied),
        Err(()) => server_error(),
    }
}

/// One validated batch-write op: `body` None is a delete, `base` None a new file.
struct WriteOp {
    path: String,
    body: Option<Vec<u8>>,
    base: Option<String>,
}

fn read_json_body(
    reader: &mut dyn Read,
) -> Result<serde_json::Value, Response<std::io::Cursor<Vec<u8>>>> {
    let bytes = match read_body(reader) {
        Ok(bytes) => bytes,
        Err(0) => return Err(server_error()),
        Err(_) => return Err(text_response(413, "too large\n")),
    };
    serde_json::from_slice(&bytes).map_err(|_| bad_request())
}

/// `POST /api/v/<vault>/files`: many files in one answer (see SYNC.md).
fn handle_batch_read(
    state: &State,
    vault: &str,
    headers: &[(String, String)],
    reader: &mut dyn Read,
) -> Response<std::io::Cursor<Vec<u8>>> {
    let value = match read_json_body(reader) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Some(raw_paths) = value.get("paths").and_then(|v| v.as_array()) else {
        return bad_request();
    };
    let mut paths: Vec<&str> = Vec::with_capacity(raw_paths.len());
    for path in raw_paths {
        match path.as_str().filter(|p| syncable(p)) {
            Some(path) => paths.push(path),
            None => return bad_request(),
        }
    }
    let absent = |path: &str| serde_json::json!({ "path": path, "hash": null, "body": null });
    let Some(arc) = state.vault(vault, false) else {
        let files: Vec<serde_json::Value> = paths.iter().copied().map(absent).collect();
        return json_response_h(headers, 200, serde_json::json!({ "files": files }));
    };
    let vault_state = lock(&arc);
    let dir = state.vault_dir(vault);
    let mut files: Vec<serde_json::Value> = Vec::new();
    let mut total = 0usize;
    for path in &paths {
        let Some(expected) = current_hash(&vault_state, path) else {
            files.push(absent(path));
            continue;
        };
        let bytes = match std::fs::read(dir.join(path)) {
            Ok(bytes) => bytes,
            // Logged but not on disk: hand out no body under its hash.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                files.push(serde_json::json!({ "path": path, "hash": expected, "body": null }));
                continue;
            }
            Err(_) => return server_error(),
        };
        if sha256_hex(&bytes) != expected {
            return server_error();
        }
        // Stop at a whole file past the cap; an empty answer when the first
        // file alone is over it tells the client to fetch that one singly.
        if total + bytes.len() > BATCH_READ_CAP {
            break;
        }
        total += bytes.len();
        let body = base64::engine::general_purpose::STANDARD.encode(&bytes);
        files.push(serde_json::json!({ "path": path, "hash": expected, "body": body }));
    }
    json_response_h(headers, 200, serde_json::json!({ "files": files }))
}

/// `POST /api/v/<vault>/writes`: several PUTs/DELETEs in one request (SYNC.md).
fn handle_batch_write(
    state: &State,
    vault: &str,
    headers: &[(String, String)],
    reader: &mut dyn Read,
) -> Response<std::io::Cursor<Vec<u8>>> {
    let value = match read_json_body(reader) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Some(raw_ops) = value.get("ops").and_then(|v| v.as_array()) else {
        return bad_request();
    };
    // Validate every op before any of them lands.
    let mut ops: Vec<WriteOp> = Vec::with_capacity(raw_ops.len());
    for op in raw_ops {
        let path = match op.get("path").and_then(|v| v.as_str()).filter(|p| syncable(p)) {
            Some(path) => path.to_owned(),
            None => return bad_request(),
        };
        let base = match op.get("base") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(h)) => Some(h.to_ascii_lowercase()),
            Some(_) => return bad_request(),
        };
        let body = match op.get("body") {
            None => return bad_request(),
            Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(s)) => {
                match base64::engine::general_purpose::STANDARD.decode(s) {
                    Ok(bytes) => Some(bytes),
                    Err(_) => return bad_request(),
                }
            }
            Some(_) => return bad_request(),
        };
        ops.push(WriteOp { path, body, base });
    }
    // Like the single endpoints: a write based on nothing may create the
    // vault; one based on a hash the empty vault hasn't got just conflicts.
    let arc = match state.vault(vault, false) {
        Some(arc) => arc,
        None if ops.iter().any(|op| op.base.is_none()) => match state.vault(vault, true) {
            Some(arc) => arc,
            None => return server_error(),
        },
        None => {
            let results: Vec<serde_json::Value> = ops
                .iter()
                .map(|op| applied_json(&op.path, &Applied::Conflict { hash: None }))
                .collect();
            return json_response_h(
                headers,
                200,
                serde_json::json!({ "rev": 0, "chain": genesis_chain(), "results": results }),
            );
        }
    };
    let mut vault_state = lock(&arc);
    let mut results: Vec<serde_json::Value> = Vec::with_capacity(ops.len());
    for op in &ops {
        let applied = match &op.body {
            Some(bytes) => apply_put(state, vault, &mut vault_state, &op.path, bytes, op.base.clone()),
            None => apply_delete(state, vault, &mut vault_state, &op.path, op.base.clone()),
        };
        match applied {
            Ok(applied) => results.push(applied_json(&op.path, &applied)),
            // Ops before this one already landed; the client's next pull
            // reconciles the rest (see SYNC.md).
            Err(()) => return server_error(),
        }
    }
    let chain = chain_at(&vault_state.chains, vault_state.rev);
    json_response_h(
        headers,
        200,
        serde_json::json!({ "rev": vault_state.rev, "chain": chain, "results": results }),
    )
}

fn dispatch(
    state: &Arc<State>,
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
        return web::handle_static(&state.web, method, path_raw, headers);
    }
    if !authorized(headers, &state.data) {
        return text_response(401, "unauthorized\n");
    }
    let segs: Vec<&str> = path_raw.split('/').collect();
    if segs.len() == 3 && segs[1] == "api" && segs[2] == "server" {
        if *method != Method::Get {
            return text_response(405, "method not allowed\n");
        }
        return handle_server_info(state);
    }
    if segs.len() == 3 && segs[1] == "api" && segs[2] == "update" {
        if *method != Method::Post {
            return text_response(405, "method not allowed\n");
        }
        return handle_update(state);
    }
    if segs.len() == 3 && segs[1] == "api" && segs[2] == "vaults" {
        if *method != Method::Get {
            return text_response(405, "method not allowed\n");
        }
        return json_response_h(
            headers,
            200,
            serde_json::json!({ "vaults": state.vault_names() }),
        );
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
            handle_changes(state, &vault, since, headers)
        }
        "files" if segs.len() == 5 => {
            if *method != Method::Post {
                return text_response(405, "method not allowed\n");
            }
            handle_batch_read(state, &vault, headers, reader)
        }
        "writes" if segs.len() == 5 => {
            if *method != Method::Post {
                return text_response(405, "method not allowed\n");
            }
            handle_batch_write(state, &vault, headers, reader)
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
                     [--update-url URL] [--update-key KEY]
  add-device NAME       print a new device token, once
  remove-device NAME
  devices               list device names

Defaults: data ./data, port 8080, listen 127.0.0.1, web folder `web` beside the data folder.
WHORL_DATA, WHORL_PORT, WHORL_LISTEN, WHORL_WEB, WHORL_UPDATE_URL and WHORL_UPDATE_KEY work too.
A client can ask the server to update itself (`POST /api/update`, see SYNC.md); the
update is fetched from --update-url (default https://ryanlatimer.dev/whorl).";

struct Options {
    data: PathBuf,
    port: u16,
    listen: String,
    web: Option<PathBuf>,
    update_url: Option<String>,
    update_key: Option<String>,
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
    let mut update_url: Option<String> = None;
    let mut update_key: Option<String> = None;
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
            "--update-url" => update_url = Some(value(&args, &mut i)?),
            "--update-key" => update_key = Some(value(&args, &mut i)?),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ if flag.starts_with('-') => return Err(format!("unknown option {flag}\n{USAGE}")),
            _ => positional.push(arg.clone()),
        }
        i += 1;
    }
    // An empty WHORL_* variable counts as unset.
    let data = data
        .or_else(|| {
            std::env::var_os("WHORL_DATA")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from("data"));
    let port_text = port
        .or_else(|| std::env::var("WHORL_PORT").ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "8080".to_owned());
    let port: u16 = port_text
        .parse()
        .map_err(|_| format!("bad port {port_text}\n{USAGE}"))?;
    let listen = listen
        .or_else(|| std::env::var("WHORL_LISTEN").ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "127.0.0.1".to_owned());
    let web = web.or_else(|| {
        std::env::var_os("WHORL_WEB")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });
    let update_url = update_url
        .or_else(|| std::env::var("WHORL_UPDATE_URL").ok().filter(|v| !v.is_empty()));
    let update_key = update_key
        .or_else(|| std::env::var("WHORL_UPDATE_KEY").ok().filter(|v| !v.is_empty()));
    let options = Options {
        data,
        port,
        listen,
        web,
        update_url,
        update_key,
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
    !name.is_empty() && name.trim() == name && !name.contains('\n') && !name.contains('\r')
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
    devices.retain(|d| d.name != name);
    devices.push(device);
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
        update_url: options.update_url.clone().unwrap_or_else(|| UPDATE_SITE.to_owned()),
        update_key: options.update_key.clone().unwrap_or_else(|| UPDATE_KEY.to_owned()),
        update: Mutex::new(UpdateState::default()),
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
        assert!(syncable("Notes/Kitchen/.folder"));
        assert!(syncable("Deleted/Kitchen/Tins/.folder"));
        assert!(!syncable(".folder"));
        assert!(!syncable(".history/Notes/.folder"));
        assert!(!syncable("Notes/.folder/x.whorl"));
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
        // No dot parts anywhere, case-sensitive throughout, as on the clients.
        assert!(!syncable(".hidden/x.whorl"));
        assert!(!syncable("Notes/.draft.whorl"));
        assert!(!syncable("Attachments/.cat.png"));
        assert!(!syncable("X.WHORL"));
        assert!(!syncable("Notes/Bread.Whorl"));
        assert!(syncable("Attachments/cat.PNG.PART"));
        assert!(!syncable("Attachments/cat.png.part"));
        assert!(!syncable("Attachments/cat.png.tmp"));
        // A component longer than any filesystem allows is a 400, not a 500.
        assert!(!syncable(&format!("Notes/{}.whorl", "a".repeat(300))));
        assert!(!syncable(&format!("Attachments/{}", "a".repeat(300))));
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

    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "whorl-server-unit-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn non_ascii_authorization_does_not_panic() {
        // Bytes 0..7 of this value cut a multi-byte character in half.
        let headers = vec![("authorization".to_owned(), "éééé".to_owned())];
        assert!(!authorized(&headers, Path::new("no-such-data-dir")));
        let headers = vec![("authorization".to_owned(), "Béarer x".to_owned())];
        assert!(!authorized(&headers, Path::new("no-such-data-dir")));
    }

    #[test]
    fn authorized_tolerates_a_messy_devices_file() {
        let data = temp_dir("devices");
        let laptop = sha256_hex(b"laptop-token");
        let phone = sha256_hex(b"phone-token");
        let mut bytes = format!(
            "{laptop_upper} Test laptop\n",
            laptop_upper = laptop.to_uppercase()
        )
        .into_bytes();
        // A name with invalid UTF-8 must not lock every other device out.
        bytes.extend_from_slice(phone.as_bytes());
        bytes.push(b' ');
        bytes.push(0xff);
        bytes.push(b'\n');
        std::fs::write(data.join("devices"), bytes).unwrap();
        for token in ["laptop-token", "phone-token"] {
            let headers = vec![("authorization".to_owned(), format!("Bearer {token}"))];
            assert!(authorized(&headers, &data), "{token}");
        }
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn torn_last_log_line_keeps_the_log_and_the_next_append() {
        let dir = temp_dir("tornlog");
        std::fs::create_dir_all(dir.join(".sync")).unwrap();
        std::fs::create_dir_all(dir.join("Notes")).unwrap();
        std::fs::write(dir.join("Notes/Café.whorl"), "# Café\n".as_bytes()).unwrap();
        let hash = sha256_hex("# Café\n".as_bytes());
        let mut bytes =
            format!("{{\"rev\":1,\"path\":\"Notes/Café.whorl\",\"hash\":\"{hash}\"}}\n")
                .into_bytes();
        // A crash halfway through writing rev 2: invalid UTF-8, no newline.
        bytes.extend_from_slice(b"{\"rev\":2,\"path\":\"Notes/\xc3");
        std::fs::write(dir.join(".sync/log"), bytes).unwrap();

        let state = load_vault(&dir);
        assert_eq!(state.rev, 1);
        assert_eq!(
            state.latest["Notes/Café.whorl"].hash.as_deref(),
            Some(hash.as_str())
        );

        // The next append lands on its own line and survives a reload.
        let day_hash = sha256_hex(b"day\n");
        std::fs::write(dir.join("2026-12-07.whorl"), b"day\n").unwrap();
        append_log(
            &dir,
            &Entry {
                rev: 2,
                path: "2026-12-07.whorl".to_owned(),
                hash: Some(day_hash.clone()),
            },
        )
        .unwrap();
        let state = load_vault(&dir);
        assert_eq!(state.rev, 2);
        assert_eq!(
            state.latest["2026-12-07.whorl"].hash.as_deref(),
            Some(day_hash.as_str())
        );
        assert_eq!(
            state.latest["Notes/Café.whorl"].hash.as_deref(),
            Some(hash.as_str())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_vault_rolls_uncommitted_entries_back_to_disk() {
        let dir = temp_dir("diverged");
        std::fs::create_dir_all(dir.join(".sync")).unwrap();
        std::fs::create_dir_all(dir.join("Notes")).unwrap();
        // The log says "old" but the disk has "new" (a write that never logged,
        // or a logged write that never landed — either way the disk is what
        // is actually there, so the log is corrected to match it).
        std::fs::write(dir.join("Notes/Bread.whorl"), b"new\n").unwrap();
        std::fs::write(dir.join("Deleted.whorl"), b"back\n").unwrap();
        let old = sha256_hex(b"old\n");
        let gone = sha256_hex(b"gone\n");
        let log = format!(
            "{{\"rev\":1,\"path\":\"Notes/Bread.whorl\",\"hash\":\"{old}\"}}\n\
             {{\"rev\":2,\"path\":\"Gone.whorl\",\"hash\":\"{gone}\"}}\n\
             {{\"rev\":3,\"path\":\"Deleted.whorl\",\"hash\":null}}\n\
             {{\"rev\":4,\"path\":\"../evil.whorl\",\"hash\":\"{old}\"}}\n"
        );
        std::fs::write(dir.join(".sync/log"), log).unwrap();

        let state = load_vault(&dir);
        assert_eq!(
            state.latest["Notes/Bread.whorl"].hash.as_deref(),
            Some(sha256_hex(b"new\n").as_str())
        );
        // Logged as deleted but still on disk: it is back.
        assert_eq!(
            state.latest["Deleted.whorl"].hash.as_deref(),
            Some(sha256_hex(b"back\n").as_str())
        );
        // Logged as present but missing on disk: a tombstone.
        assert_eq!(state.latest["Gone.whorl"].hash, None);
        // A path that could never sync is not served to clients.
        assert!(!state.latest.contains_key("../evil.whorl"));

        // Reloading is a no-op: the corrections were logged.
        let rev = state.rev;
        let state = load_vault(&dir);
        assert_eq!(state.rev, rev);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn add_device_replaces_every_copy_of_a_name() {
        let data = temp_dir("dedupe");
        let file = format!(
            "{} Laptop\n{} Laptop\n",
            sha256_hex(b"old-one"),
            sha256_hex(b"old-two")
        );
        std::fs::write(data.join("devices"), file).unwrap();
        assert_eq!(add_device(&data, "Laptop"), 0);
        let devices = load_devices(&data);
        assert_eq!(devices.iter().filter(|d| d.name == "Laptop").count(), 1);
        let _ = std::fs::remove_dir_all(&data);
    }

    // Signed with a key made for this test and thrown away (the same vectors
    // src/update.rs tests the apps' updater with). That list names no
    // `server` line, so `newer_release` on it verifies, then refuses the
    // list for want of one — which is also how a list from before server
    // releases were published reads.
    const TEST_KEY: &str = "RWTjbkMPS0/k+mLkEvmW9f3cLjHDcyZPI+W0vfbymCgbeK3uyYqPcZnO";
    const LIST: &str = "version 0.10.0\nlinux abc whorl-linux.tar.xz\nwindows abc ../whorl-x.zip\n";
    const SIGNATURE: &str = "untrusted comment: signature from rsign secret key\nRUTjbkMPS0/k+gy6bXQsXJyEhpwZem2v/3y6tKxXGLU2u+Bi0w1PEJO+PWE9GHiXlppoDmHI+XrP3GdGDHoczW/uOytFv5Ve8QU=\ntrusted comment: timestamp:1796785565\tfile:/tmp/tmp.EjcHJwJf7R/l\tprehashed\ny9xXVLHxriXSJ4QyyOypa907Oa9kBBNdAg/eeCP1rx9N71rcvaBX6zPrf5oWrXxl+fzleSk8O1ToHRp/s8ifDA==\n";

    #[test]
    fn only_a_newer_signed_server_release_will_do() {
        let server_list = "version 0.10.0\nserver abc whorl-server-linux-x86_64.tar.gz\n";
        let parsed = parse_release(server_list, "0.9.9").unwrap();
        assert_eq!(parsed.as_ref().map(|r| r.version.as_str()), Some("0.10.0"));
        assert_eq!(parsed.as_ref().map(|r| r.file.as_str()), Some("whorl-server-linux-x86_64.tar.gz"));
        assert_eq!(parsed.as_ref().map(|r| r.sha256.as_str()), Some("abc"));
        assert!(parse_release(server_list, "0.10.0").unwrap().is_none());
        assert!(parse_release(server_list, "1.0.0").unwrap().is_none());
        // No server line, a path for a file, or a malformed version: refused.
        assert!(parse_release(LIST, "0.9.9").is_err());
        assert!(parse_release("version 0.10.0\nserver abc ../evil.tar.gz\n", "0.9.9").is_err());
        assert!(parse_release("version x\nserver abc whorl-server.tar.gz\n", "0.9.9").is_err());
        // The signature is checked before any of that is believed.
        assert!(newer_release(LIST, SIGNATURE, TEST_KEY, "0.9.9").is_err());
        assert!(newer_release(&LIST.replace("abc", "abd"), SIGNATURE, TEST_KEY, "0.9.9").is_err());
        assert!(newer_release(LIST, SIGNATURE, UPDATE_KEY, "0.9.9").is_err());
    }

    #[test]
    fn an_update_swaps_the_binary_and_web_app_and_rolls_back() {
        let dir = temp_dir("install");
        let exe_dir = dir.join("bin");
        let staging = exe_dir.join(".whorl-server-update-1");
        std::fs::create_dir_all(&fresh(&staging)).unwrap();
        let exe = exe_dir.join("whorl-server");
        std::fs::write(&exe, "old\n").unwrap();
        let web = dir.join("web");
        std::fs::create_dir_all(web.join("sub")).unwrap();
        std::fs::write(web.join("index.html"), "old").unwrap();
        let new_binary = fresh(&staging).join("whorl-server");
        std::fs::write(&new_binary, "new\n").unwrap();
        let new_web = fresh(&staging).join("web");
        std::fs::create_dir_all(&new_web).unwrap();
        std::fs::write(new_web.join("index.html"), "new").unwrap();

        install_release(&new_binary, Some(&new_web), &exe, &web, &staging).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new\n");
        assert_eq!(std::fs::read_to_string(web.join("index.html")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(staging.join("old-server")).unwrap(), "old\n");

        // A web folder that can't be taken aside (its parent is a file)
        // leaves the program exactly as it was.
        let blocked_web = dir.join("a-file").join("web");
        std::fs::write(dir.join("a-file"), "not a folder").unwrap();
        let newer = fresh(&staging).join("whorl-server-2");
        std::fs::write(&newer, "newer\n").unwrap();
        let newer_web = fresh(&staging).join("web-2");
        std::fs::create_dir_all(&newer_web).unwrap();
        let result = install_release(&newer, Some(&newer_web), &exe, &blocked_web, &staging);
        assert!(result.is_err());
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn fresh(staging: &Path) -> PathBuf {
        staging.join("new")
    }

    #[test]
    fn lock_recovers_from_poison() {
        let mutex = Arc::new(Mutex::new(1));
        let held = mutex.clone();
        let joined = std::thread::spawn(move || {
            let _guard = lock(&held);
            panic!("called out");
        })
        .join();
        assert!(joined.is_err());
        assert_eq!(*lock(&mutex), 1);
    }

    #[test]
    fn device_name_cases() {
        assert!(valid_device_name("Laptop"));
        assert!(valid_device_name("Test laptop"));
        assert!(!valid_device_name(" Laptop"));
        assert!(!valid_device_name("Laptop "));
        assert!(!valid_device_name(""));
        assert!(!valid_device_name("   "));
        assert!(!valid_device_name("a\nb"));
        assert!(!valid_device_name("a\rb"));
    }
}
