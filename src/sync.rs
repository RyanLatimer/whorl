//! Syncing this vault with a whorl-server, as SYNC.md sets out. The deciding is plain
//! functions over hashes; the talking is done on a thread, so the window never waits on
//! the network. Nothing here writes to the page that's being written in: files are put
//! on disk and the app's watch for outside changes picks them up.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

/// The state file in the vault. It's a dotfile, so nothing in it syncs.
pub const STATE_FILE: &str = ".whorl-sync";

/// A file's hash: the lowercase hex SHA-256 of its bytes.
pub fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `path` (relative to the vault, with `/` between parts) is one that syncs,
/// as SYNC.md sets out: `.whorl-lock`, every `*.whorl`, and everything in
/// `Attachments/`, with no part empty, starting with `.` or over 255 bytes, no
/// `\` or NUL, and no `.part`/`.tmp` name. All case-sensitive.
pub fn is_syncable(path: &str) -> bool {
    if path == ".whorl-lock" {
        return true;
    }
    if path.is_empty() || path.contains('\\') || path.contains('\0') {
        return false;
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.iter().any(|p| p.is_empty() || p.starts_with('.') || p.len() > 255) {
        return false;
    }
    let name = parts[parts.len() - 1];
    if name.ends_with(".part") || name.ends_with(".tmp") {
        return false;
    }
    (parts.len() > 1 && parts[0] == "Attachments") || name.ends_with(".whorl")
}

/// Percent-encodes `path` for a URL, keeping `/` between its parts.
pub fn encode_path(path: &str) -> String {
    path.split('/').map(encode_segment).collect::<Vec<_>>().join("/")
}

/// Percent-encodes one part of a path or a vault name.
pub fn encode_segment(part: &str) -> String {
    let mut out = String::new();
    for &b in part.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// What a change from the server asks for, given what's here and what was last synced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pull {
    /// Here is as it was at the last sync: take the server's version, or delete the file.
    Apply,
    /// Here already is the server's version: just record it.
    Already,
    /// Both sides changed since the base, or there's no base yet and they differ: keep
    /// what's here as a copy, then take the server's version. With no base, this is a
    /// first sync, so connecting another device never loses either side.
    Conflict,
}

/// The pull decision in SYNC.md, from hashes alone. `None` is a file that isn't there.
pub fn decide_pull(local: Option<&str>, base: Option<&str>, remote: Option<&str>) -> Pull {
    if local == remote {
        Pull::Already
    } else if local == base {
        Pull::Apply
    } else {
        Pull::Conflict
    }
}

/// What to send the server for one path, if anything.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Push {
    Put,
    Delete,
}

/// The push decision: whatever differs from the base goes up, new or deleted alike.
pub fn decide_push(local: Option<&str>, base: Option<&str>) -> Option<Push> {
    if local == base {
        None
    } else if local.is_some() {
        Some(Push::Put)
    } else {
        Some(Push::Delete)
    }
}

/// One path's latest change on the server.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteFile {
    pub path: String,
    /// `None` when it was deleted there.
    pub hash: Option<String>,
    pub rev: u64,
}

/// What `GET changes` answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Changes {
    pub rev: u64,
    pub files: Vec<RemoteFile>,
}

/// What a `PUT` or `DELETE` answers.
#[derive(Clone, Debug, PartialEq)]
pub enum WriteOutcome {
    Done { rev: u64, hash: Option<String> },
    /// The server's hash isn't the base we sent: stop, and let the next pull sort it out.
    Conflict { hash: Option<String> },
}

/// Talking to one server. The real one is over HTTP; tests can be anything.
pub trait Server {
    fn changes(&self, vault: &str, since: u64) -> Result<Changes, String>;
    fn fetch(&self, vault: &str, path: &str) -> Result<Option<Vec<u8>>, String>;
    fn put(&self, vault: &str, path: &str, bytes: &[u8], base: Option<&str>) -> Result<WriteOutcome, String>;
    fn erase(&self, vault: &str, path: &str, base: Option<&str>) -> Result<WriteOutcome, String>;
}

/// This vault's place on a server: where it is, what it's called there, the last rev
/// seen, and the hash of each path as of the last sync. Kept in `.whorl-sync`; the
/// token is in the app's prefs, never here.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncState {
    pub server: String,
    pub vault: String,
    pub device: String,
    pub rev: u64,
    pub base: BTreeMap<String, String>,
    /// When the last sync finished, as seconds since the epoch.
    pub last: Option<i64>,
}

impl SyncState {
    /// The state for `folder`, from its `.whorl-sync` if there is one. `server` and
    /// `vault` fall back to empty and the folder's name, and nothing is written yet.
    pub fn load(folder: &Path) -> SyncState {
        let mut state = SyncState {
            server: String::new(),
            vault: crate::app::vault_name(folder),
            device: device_name(),
            rev: 0,
            base: BTreeMap::new(),
            last: None,
        };
        let Ok(text) = crate::vfs::read_to_string(folder.join(STATE_FILE)) else { return state };
        // A `v\t2` first line means fields are escaped (see `escape_field`).
        let mut escaped = false;
        let value = |v: &str, escaped: bool| if escaped { unescape_field(v) } else { v.to_owned() };
        for line in text.lines() {
            let mut fields = line.splitn(3, '\t');
            match (fields.next(), fields.next(), fields.next()) {
                (Some("v"), Some("2"), _) => escaped = true,
                (Some("server"), Some(v), _) => state.server = value(v, escaped),
                (Some("vault"), Some(v), _) => state.vault = value(v, escaped),
                (Some("device"), Some(v), _) => state.device = value(v, escaped),
                (Some("rev"), Some(v), _) => state.rev = v.trim().parse().unwrap_or(0),
                (Some("last"), Some(v), _) => state.last = v.trim().parse().ok(),
                (Some("base"), Some(h), Some(p)) => {
                    let path = value(p, escaped);
                    state.base.insert(path, h.trim().to_owned());
                }
                _ => {}
            }
        }
        if state.vault.trim().is_empty() {
            state.vault = crate::app::vault_name(folder);
        }
        if state.device.trim().is_empty() {
            state.device = device_name();
        }
        state
    }

    /// Writes `.whorl-sync` beside itself first, then swaps it in.
    pub fn save(&self, folder: &Path) -> std::io::Result<()> {
        let mut out = format!(
            "v\t2\nserver\t{}\nvault\t{}\ndevice\t{}\nrev\t{}\n",
            escape_field(&self.server),
            escape_field(&self.vault),
            escape_field(&self.device),
            self.rev
        );
        if let Some(last) = self.last {
            out.push_str(&format!("last\t{last}\n"));
        }
        for (path, hash) in &self.base {
            out.push_str(&format!("base\t{hash}\t{}\n", escape_field(path)));
        }
        let part = folder.join(format!("{STATE_FILE}.part"));
        crate::vfs::write(&part, out)?;
        crate::vfs::rename(&part, folder.join(STATE_FILE))
    }

    /// Whether this vault is set up to sync somewhere.
    pub fn configured(&self) -> bool {
        !self.server.trim().is_empty() && vault_name_ok(&self.vault)
    }
}

/// Escapes a state field so tabs and newlines in it (a path can hold both) stay in its line.
fn escape_field(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}

fn unescape_field(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => out.push_str(&format!("\\{other}")),
            None => out.push('\\'),
        }
    }
    out
}

/// Saves `state` unless the settings in its file changed under it mid-sync:
/// another server or vault was pointed at while this sync was running, and
/// that newer file must not be overwritten with this sync's older place.
fn save_state(folder: &Path, state: &SyncState) {
    if let Ok(text) = crate::vfs::read_to_string(folder.join(STATE_FILE)) {
        let mut escaped = false;
        for line in text.lines() {
            let mut fields = line.splitn(2, '\t');
            let (key, value) = (fields.next(), fields.next());
            match (key, value) {
                (Some("v"), Some("2")) => escaped = true,
                (Some("server"), Some(v)) if unescape_field_if(v, escaped) != state.server => return,
                (Some("vault"), Some(v)) if unescape_field_if(v, escaped) != state.vault => return,
                _ => {}
            }
        }
    }
    let _ = state.save(folder);
}

fn unescape_field_if(text: &str, escaped: bool) -> String {
    if escaped { unescape_field(text) } else { text.to_owned() }
}

/// A vault name on the server is letters, digits, spaces, `-` and `_`, with a
/// letter or digit somewhere and at most 255 bytes, as the server asks.
pub fn vault_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name.chars().any(|c| c.is_alphanumeric())
        && name.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '-' || c == '_')
}

/// A device name as it can sit in a title: controls and file-name characters
/// out, spaces single, at most 30 characters.
fn clean_device(device: &str) -> String {
    let plain: String = device.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).collect();
    plain.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(30).collect::<String>().trim().to_owned()
}

fn device_label(device: &str) -> String {
    let cleaned = clean_device(device);
    if cleaned.is_empty() { device_name() } else { cleaned }
}

/// This device's name, for a conflict copy's title: the machine's, or just the platform's.
pub fn device_name() -> String {
    for var in ["WHORL_DEVICE", "COMPUTERNAME", "HOSTNAME"] {
        if let Some(name) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            let cleaned = clean_device(&name.to_string_lossy());
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
    }
    if cfg!(target_os = "macos") {
        "Mac".into()
    } else if cfg!(windows) {
        "Windows".into()
    } else if cfg!(target_os = "android") {
        "Android".into()
    } else {
        "Desktop".into()
    }
}

/// Every syncable file in the vault and its hash, by its path with `/` between parts.
pub fn scan(folder: &Path) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut dirs = vec![folder.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in crate::vfs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let held = entry.file_type().ok();
            // Not through links to folders, which could go round in circles.
            if held.is_some_and(|t| t.is_dir()) {
                if !entry.file_name().to_string_lossy().starts_with('.') {
                    dirs.push(path);
                }
            } else if held.is_some_and(|t| t.is_file() || t.is_symlink()) {
                let Ok(rel) = path.strip_prefix(folder) else { continue };
                let name = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
                if is_syncable(&name)
                    && let Ok(bytes) = crate::vfs::read(&path)
                {
                    found.insert(name, hash(&bytes));
                }
            }
        }
    }
    found
}

/// What's at `path` in the vault, or nothing if it isn't there.
pub fn read_local(folder: &Path, path: &str) -> Option<Vec<u8>> {
    crate::vfs::read(folder.join(path)).ok()
}

/// Writes `bytes` at `path` in the vault, beside itself first and then swapped in, so
/// a crash never leaves half a file.
pub fn write_local(folder: &Path, path: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let there = folder.join(path);
    if let Some(parent) = there.parent() {
        crate::vfs::create_dir_all(parent)?;
    }
    let mut name = there.file_name().unwrap_or_default().to_owned();
    name.push(".part");
    let part = there.with_file_name(name);
    crate::vfs::write(&part, bytes)?;
    crate::vfs::rename(&part, &there)?;
    Ok(there)
}

/// Removes `path` from the vault. Already gone is fine.
pub fn delete_local(folder: &Path, path: &str) -> std::io::Result<()> {
    match crate::vfs::remove_file(folder.join(path)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// When it is now, as a conflict title has it: `2026-12-09 14.03`.
pub fn now_stamp() -> String {
    jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H.%M").to_string()
}

/// What to call a page in a conflict copy: a day by its ISO date, a note by its
/// heading or its file, anything sealed or unreadable by its file.
pub fn page_title(path: &str, bytes: &[u8]) -> String {
    let file = Path::new(path);
    let stem = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    if !path.contains('/') && stem.parse::<jiff::civil::Date>().is_ok() {
        return stem;
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        let (title, _) = crate::journal::titled(text, file);
        if !title.is_empty() {
            return title;
        }
        return stem;
    }
    stem
}

/// A conflict copy's title: `<page title> (conflict <device> <when>)`.
pub fn conflict_title(path: &str, bytes: &[u8], device: &str, when: &str) -> String {
    format!("{} (conflict {} {})", page_title(path, bytes), device_label(device), when)
}

/// Keeps `bytes`, which is what's here at `path`, as its own copy before the server's
/// version takes its place. A page becomes a note in `Notes`, titled as SYNC.md says
/// the way `keep_copy` names one; a sealed page keeps its sealed bytes under that
/// name; anything else is kept beside itself. `.whorl-lock` has no copy: it's the
/// vault's lock, not writing. The copy is a new file, so the push that follows sends
/// it like any other, and neither side is lost.
pub fn write_conflict_copy(folder: &Path, path: &str, bytes: &[u8], device: &str, when: &str) -> Option<PathBuf> {
    if path == ".whorl-lock" {
        return None;
    }
    if path.ends_with(".whorl") {
        let label = conflict_title(path, bytes, device, when);
        let notes = folder.join("Notes");
        crate::vfs::create_dir_all(&notes).ok()?;
        let file = crate::journal::free(&notes, &label, None);
        let kept = if crate::seal::is_sealed(bytes) {
            crate::vfs::write(&file, bytes)
        } else if let Ok(text) = std::str::from_utf8(bytes) {
            // A day has no heading to strip; a note's heading is replaced by the label's.
            let body = match Path::new(path).file_stem().and_then(|s| s.to_str()).filter(|_| !path.contains('/')).and_then(|s| s.parse::<jiff::civil::Date>().ok()) {
                Some(_) => text,
                None => crate::journal::titled(text, Path::new(path)).1,
            };
            let body = body.trim_start_matches(['\n', '\r']);
            let source = if body.trim().is_empty() { format!("# {label}\n") } else { format!("# {label}\n\n{body}") };
            crate::vfs::write(&file, source)
        } else {
            crate::vfs::write(&file, bytes)
        };
        return kept.ok().map(|()| file);
    }
    // Pictures and the like: kept beside the original, under the same name with the
    // conflict in it, numbered if that name is taken.
    let there = folder.join(path);
    let parent = there.parent().unwrap_or(folder);
    let name = there.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (stem, ext) = match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at..]),
        _ => (name.as_str(), ""),
    };
    let label = format!("{stem} (conflict {} {when}){ext}", device_label(device));
    let mut file = parent.join(&label);
    for n in 2u32.. {
        if !crate::vfs::exists(&file) {
            break;
        }
        file = parent.join(format!("{stem} (conflict {} {when}) {n}{ext}", device_label(device)));
    }
    crate::vfs::create_dir_all(parent).ok()?;
    crate::vfs::write(&file, bytes).ok().map(|()| file)
}

/// What one sync did.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub pulled: usize,
    pub pushed: usize,
    /// Paths kept as a conflict copy.
    pub conflicts: Vec<String>,
    /// `false` when a push met a newer server version and stopped: the next sync's
    /// pull is what sorts it out.
    pub complete: bool,
    /// The state as it finished, rev and base included.
    pub state: SyncState,
}

impl Outcome {
    /// Whether `err` only says the server couldn't be reached.
    pub fn offline(err: &str) -> bool {
        err.starts_with("offline:")
    }
}

/// One sync: pull the server's changes, then push ours, as SYNC.md says. Pulling
/// writes files and keeps conflict copies; rev and base are saved as it goes, so a
/// failure part way loses nothing and the next try carries on.
pub fn sync_once(folder: &Path, state: &mut SyncState, server: &dyn Server) -> Result<Outcome, String> {
    let when = now_stamp();
    let mut out = Outcome { pulled: 0, pushed: 0, conflicts: vec![], complete: true, state: state.clone() };
    // Rounds of pull-then-push. `since` only ever takes a rev a `changes` answer
    // gave: a push answer's rev may already cover a change that landed before
    // our push and that we have not seen, so one more pull (since the last
    // `changes`) confirms it and brings rev up to date.
    let mut since = state.rev;
    for _ in 0..4 {
        out.complete = true;
        let changes = server.changes(&state.vault, since)?;
        if changes.rev < since {
            // The server's rev went backwards (it was reset or replaced):
            // forget ours and start again, so nothing there is skipped for good.
            state.rev = 0;
            state.base.clear();
            since = 0;
            save_state(folder, state);
            continue;
        }
        for remote in &changes.files {
            if !is_syncable(&remote.path) {
                continue;
            }
            let local_bytes = read_local(folder, &remote.path);
            let local = local_bytes.as_deref().map(hash);
            let base = state.base.get(&remote.path).cloned();
            let action = decide_pull(local.as_deref(), base.as_deref(), remote.hash.as_deref());
            match action {
                Pull::Already => record(&mut state.base, &remote.path, &remote.hash),
                Pull::Apply | Pull::Conflict => {
                    let force = action == Pull::Conflict;
                    let kept;
                    match &remote.hash {
                        Some(want) => {
                            let bytes = server.fetch(&state.vault, &remote.path)?.ok_or_else(|| format!("{} is on the server's list but not there", remote.path))?;
                            if hash(&bytes) != *want {
                                return Err(format!("{} came down different from its hash", remote.path));
                            }
                            kept = keep_copy(folder, &remote.path, &local_bytes, &remote.hash, force, &state.device, &when)?;
                            write_local(folder, &remote.path, &bytes).map_err(|e| format!("couldn't write {}: {e}", remote.path))?;
                        }
                        None => {
                            kept = keep_copy(folder, &remote.path, &local_bytes, &remote.hash, force, &state.device, &when)?;
                            delete_local(folder, &remote.path).map_err(|e| format!("couldn't delete {}: {e}", remote.path))?;
                        }
                    }
                    record(&mut state.base, &remote.path, &remote.hash);
                    out.pulled += 1;
                    if force || kept {
                        out.conflicts.push(remote.path.clone());
                    }
                }
            }
        }
        state.rev = changes.rev;
        since = changes.rev;
        save_state(folder, state);

        // Push whatever's here that the base doesn't have.
        let here = scan(folder);
        let mut paths: Vec<String> = here.keys().chain(state.base.keys()).cloned().collect();
        paths.sort();
        paths.dedup();
        let mut stopped = false;
        let mut pushed = false;
        for path in &paths {
            let base = state.base.get(path).cloned();
            match decide_push(here.get(path).map(String::as_str), base.as_deref()) {
                None => {}
                Some(Push::Put) => {
                    let Some(bytes) = read_local(folder, path) else { continue };
                    let mine = hash(&bytes);
                    match server.put(&state.vault, path, &bytes, base.as_deref())? {
                        WriteOutcome::Done { .. } => {
                            state.base.insert(path.clone(), mine);
                            out.pushed += 1;
                            pushed = true;
                        }
                        WriteOutcome::Conflict { .. } => {
                            stopped = true;
                            break;
                        }
                    }
                }
                Some(Push::Delete) => match server.erase(&state.vault, path, base.as_deref())? {
                    WriteOutcome::Done { .. } => {
                        state.base.remove(path);
                        out.pushed += 1;
                        pushed = true;
                    }
                    WriteOutcome::Conflict { .. } => {
                        stopped = true;
                        break;
                    }
                },
            }
        }
        if stopped {
            out.complete = false;
            continue;
        }
        if !pushed {
            break;
        }
        // Ours went up: pull once more so rev covers our pushes (and any change
        // that landed while they went up) before we call this done.
    }
    if out.complete {
        state.last = Some(jiff::Timestamp::now().as_second());
    }
    save_state(folder, state);
    out.state = state.clone();
    Ok(out)
}

fn record(base: &mut BTreeMap<String, String>, path: &str, hash: &Option<String>) {
    match hash {
        Some(h) => drop(base.insert(path.to_owned(), h.clone())),
        None => drop(base.remove(path)),
    }
}

/// Keeps what's here now at `path` as a conflict copy when the server's version
/// is about to take its place: always on a conflict (`force`, with what's here
/// as first read), and also when the file changed since that read — an edit
/// saved while the download was in flight — and differs from the server's.
/// True when a copy was made. Fails rather than overwrite when a needed copy
/// can't be written.
fn keep_copy(folder: &Path, path: &str, snapshot: &Option<Vec<u8>>, remote: &Option<String>, force: bool, device: &str, when: &str) -> Result<bool, String> {
    let fresh = read_local(folder, path);
    let changed = fresh.as_deref().map(hash) != snapshot.as_deref().map(hash);
    let local = if changed { &fresh } else { snapshot };
    let Some(bytes) = local else { return Ok(false) };
    if path == ".whorl-lock" {
        return Ok(false);
    }
    if !force && !(changed && local.as_deref().map(hash).as_deref() != remote.as_deref()) {
        return Ok(false);
    }
    write_conflict_copy(folder, path, bytes, device, when).map(|_| true).ok_or_else(|| format!("couldn't keep a conflict copy of {path}"))
}

// ---- running it in the background ----

/// What a background sync finished with, and for which vault and attempt.
pub struct SyncResult {
    pub folder: PathBuf,
    pub attempt: u64,
    pub result: Result<Outcome, String>,
}

#[cfg(not(target_arch = "wasm32"))]
static TELL: OnceLock<Box<dyn Fn(SyncResult) + Send + Sync>> = OnceLock::new();

/// Says what a background sync finished with. Set once, at startup.
#[cfg(not(target_arch = "wasm32"))]
pub fn start(tell: impl Fn(SyncResult) + Send + Sync + 'static) {
    let _ = TELL.set(Box::new(tell));
}

/// Runs one sync on its own thread, then tells `start`'s callback. Nothing if there's
/// nowhere to sync to.
#[cfg(not(target_arch = "wasm32"))]
pub fn spawn(folder: PathBuf, state: SyncState, token: String, attempt: u64) {
    if !state.configured() || token.trim().is_empty() {
        return;
    }
    let _ = std::thread::Builder::new().name("sync".into()).spawn(move || {
        let server = UreqServer::new(&state.server, &token);
        let mut state = state;
        let result = sync_once(&folder, &mut state, &server);
        if let Some(tell) = TELL.get() {
            tell(SyncResult { folder, attempt, result });
        }
    });
}

// In a browser there's no thread to run it on: `spawn_local` runs the same sync over
// `fetch`, one request at a time, and tells the same callback when it's done.
#[cfg(target_arch = "wasm32")]
thread_local! {
    static TELL: std::cell::RefCell<Option<Box<dyn Fn(SyncResult)>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(target_arch = "wasm32")]
pub fn start(tell: impl Fn(SyncResult) + 'static) {
    TELL.with(|slot| *slot.borrow_mut() = Some(Box::new(tell)));
}

#[cfg(target_arch = "wasm32")]
pub fn spawn(folder: PathBuf, state: SyncState, token: String, attempt: u64) {
    if !state.configured() || token.trim().is_empty() {
        return;
    }
    wasm_bindgen_futures::spawn_local(async move {
        let result = sync_web(&folder, state, &token).await;
        crate::web::remember_state(&folder);
        TELL.with(|slot| {
            if let Some(tell) = slot.borrow().as_ref() {
                tell(SyncResult { folder, attempt, result });
            }
        });
    });
}

/// One request to the server, with the token and, for a write, the base hash. `offline:` when
/// the browser couldn't reach it, as the desktop client says the same.
#[cfg(target_arch = "wasm32")]
pub(crate) async fn http(method: &str, url: &str, token: &str, base: Option<&str>, body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let window = web_sys::window().ok_or_else(|| "offline: no window".to_owned())?;
    let headers = web_sys::Headers::new().map_err(|e| format!("offline: {e:?}"))?;
    headers.set("Authorization", &format!("Bearer {}", token.trim())).map_err(|e| format!("offline: {e:?}"))?;
    if let Some(base) = base {
        headers.set("X-Base", base).map_err(|e| format!("offline: {e:?}"))?;
    }
    let init = web_sys::RequestInit::new();
    init.set_method(method);
    init.set_headers_headers(&headers);
    if let Some(bytes) = body {
        init.set_body(&wasm_bindgen::JsValue::from(js_sys::Uint8Array::from(bytes)));
    }
    let promise = window.fetch_with_str_and_init(url, &init);
    let fetched = JsFuture::from(promise).await.map_err(|e| format!("offline: {e:?}"))?;
    let resp: web_sys::Response = fetched.dyn_into().map_err(|_| "offline: the answer wasn't a response".to_owned())?;
    let status = resp.status();
    let buffered = resp.array_buffer().map_err(|e| format!("offline: {e:?}"))?;
    let bytes = JsFuture::from(buffered).await.map_err(|e| format!("offline: {e:?}"))?;
    Ok((status, js_sys::Uint8Array::new(&bytes).to_vec()))
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn url_for(state: &SyncState, rest: &str) -> String {
    format!("{}/api/v/{}/{rest}", state.server.trim_end_matches('/'), encode_segment(&state.vault))
}

/// One sync in a browser: `sync_once`'s decisions, with each request awaited instead of
/// blocking a thread that isn't there.
#[cfg(target_arch = "wasm32")]
async fn sync_web(folder: &Path, mut state: SyncState, token: &str) -> Result<Outcome, String> {
    let when = now_stamp();
    let mut out = Outcome { pulled: 0, pushed: 0, conflicts: vec![], complete: true, state: state.clone() };
    let mut since = state.rev;
    for _ in 0..4 {
        out.complete = true;
        let url = url_for(&state, &format!("changes?since={since}"));
        let (status, bytes) = http("GET", &url, token, None, None).await?;
        let changes = match status {
            200 => parse_changes(&bytes)?,
            401 => return Err("the server said the token isn't one of its devices".into()),
            code => return Err(format!("the server answered {code} for its changes")),
        };
        if changes.rev < since {
            state.rev = 0;
            state.base.clear();
            since = 0;
            save_state(folder, &state);
            continue;
        }
        for remote in &changes.files {
            if !is_syncable(&remote.path) {
                continue;
            }
            let local_bytes = read_local(folder, &remote.path);
            let local = local_bytes.as_deref().map(hash);
            let base = state.base.get(&remote.path).cloned();
            let action = decide_pull(local.as_deref(), base.as_deref(), remote.hash.as_deref());
            match action {
                Pull::Already => record(&mut state.base, &remote.path, &remote.hash),
                Pull::Apply | Pull::Conflict => {
                    let force = action == Pull::Conflict;
                    let kept;
                    match &remote.hash {
                        Some(want) => {
                            let url = url_for(&state, &format!("file/{}", encode_path(&remote.path)));
                            let (status, bytes) = http("GET", &url, token, None, None).await?;
                            match status {
                                200 => {}
                                404 => return Err(format!("{} is on the server's list but not there", remote.path)),
                                401 => return Err("the server said the token isn't one of its devices".into()),
                                code => return Err(format!("the server answered {code} for {}", remote.path)),
                            }
                            if hash(&bytes) != *want {
                                return Err(format!("{} came down different from its hash", remote.path));
                            }
                            kept = keep_copy(folder, &remote.path, &local_bytes, &remote.hash, force, &state.device, &when)?;
                            write_local(folder, &remote.path, &bytes).map_err(|e| format!("couldn't write {}: {e}", remote.path))?;
                        }
                        None => {
                            kept = keep_copy(folder, &remote.path, &local_bytes, &remote.hash, force, &state.device, &when)?;
                            delete_local(folder, &remote.path).map_err(|e| format!("couldn't delete {}: {e}", remote.path))?;
                        }
                    }
                    record(&mut state.base, &remote.path, &remote.hash);
                    out.pulled += 1;
                    if force || kept {
                        out.conflicts.push(remote.path.clone());
                    }
                }
            }
        }
        state.rev = changes.rev;
        since = changes.rev;
        save_state(folder, &state);

        let here = scan(folder);
        let mut paths: Vec<String> = here.keys().chain(state.base.keys()).cloned().collect();
        paths.sort();
        paths.dedup();
        let mut stopped = false;
        let mut pushed = false;
        for path in &paths {
            let base = state.base.get(path).cloned();
            match decide_push(here.get(path).map(String::as_str), base.as_deref()) {
                None => {}
                Some(Push::Put) => {
                    let Some(bytes) = read_local(folder, path) else { continue };
                    let mine = hash(&bytes);
                    let url = url_for(&state, &format!("file/{}", encode_path(path)));
                    let (status, body) = http("PUT", &url, token, Some(base.as_deref().unwrap_or("none")), Some(&bytes)).await?;
                    match parse_write(status, &body)? {
                        WriteOutcome::Done { .. } => {
                            state.base.insert(path.clone(), mine);
                            out.pushed += 1;
                            pushed = true;
                        }
                        WriteOutcome::Conflict { .. } => {
                            stopped = true;
                            break;
                        }
                    }
                }
                Some(Push::Delete) => {
                    let url = url_for(&state, &format!("file/{}", encode_path(path)));
                    let (status, body) = http("DELETE", &url, token, Some(base.as_deref().unwrap_or("none")), None).await?;
                    match parse_write(status, &body)? {
                        WriteOutcome::Done { .. } => {
                            state.base.remove(path);
                            out.pushed += 1;
                            pushed = true;
                        }
                        WriteOutcome::Conflict { .. } => {
                            stopped = true;
                            break;
                        }
                    }
                }
            }
        }
        if stopped {
            out.complete = false;
            continue;
        }
        if !pushed {
            break;
        }
    }
    if out.complete {
        state.last = Some(jiff::Timestamp::now().as_second());
    }
    save_state(folder, &state);
    out.state = state.clone();
    Ok(out)
}

// ---- the server over HTTP ----

/// The answers, read as JSON. `hash` may be a string or null, and `rev` counts up.
fn parse_changes(bytes: &[u8]) -> Result<Changes, String> {
    let bad = |what: &str| format!("the server's changes didn't read: {what}");
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| format!("the server's changes didn't read: {e}"))?;
    let rev = value.get("rev").and_then(|v| v.as_u64()).ok_or_else(|| bad("no rev"))?;
    let list = value.get("files").and_then(|v| v.as_array()).ok_or_else(|| bad("no files"))?;
    let mut files = vec![];
    for entry in list {
        let path = entry.get("path").and_then(|v| v.as_str()).ok_or_else(|| bad("a file with no path"))?;
        // A missing or non-string hash is not a delete: read strictly, or stop.
        let hash = match entry.get("hash") {
            Some(serde_json::Value::String(h)) => Some(h.to_ascii_lowercase()),
            Some(serde_json::Value::Null) => None,
            _ => return Err(bad("a file with no hash")),
        };
        files.push(RemoteFile { path: path.to_owned(), hash, rev: entry.get("rev").and_then(|v| v.as_u64()).unwrap_or(0) });
    }
    Ok(Changes { rev, files })
}

fn parse_write(status: u16, bytes: &[u8]) -> Result<WriteOutcome, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).unwrap_or(serde_json::Value::Null);
    let hash = value.get("hash").and_then(|v| v.as_str()).map(str::to_owned);
    let rev = value.get("rev").and_then(|v| v.as_u64()).unwrap_or(0);
    match status {
        200 => Ok(WriteOutcome::Done { rev, hash }),
        409 => Ok(WriteOutcome::Conflict { hash }),
        401 => Err("the server said the token isn't one of its devices".into()),
        404 => Err("the server doesn't have that vault or file".into()),
        code => Err(format!("the server answered {code}")),
    }
}

/// The server as ureq talks to it, with rustls underneath.
#[cfg(not(target_arch = "wasm32"))]
pub struct UreqServer {
    agent: ureq::Agent,
    base: String,
    token: String,
}

#[cfg(not(target_arch = "wasm32"))]
impl UreqServer {
    pub fn new(server: &str, token: &str) -> UreqServer {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .build();
        UreqServer { agent: ureq::Agent::new_with_config(config), base: server.trim_end_matches('/').to_owned(), token: token.trim().to_owned() }
    }

    fn url(&self, vault: &str, rest: &str) -> String {
        format!("{}/api/v/{}/{rest}", self.base, encode_segment(vault))
    }

    fn send(&self, req: ureq::RequestBuilder<ureq::typestate::WithoutBody>) -> Result<(u16, Vec<u8>), String> {
        let resp = req.header("Authorization", format!("Bearer {}", self.token)).call().map_err(|e| format!("offline: {e}"))?;
        let status = resp.status().as_u16();
        let bytes = resp.into_body().read_to_vec().map_err(|e| format!("offline: {e}"))?;
        Ok((status, bytes))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Server for UreqServer {
    fn changes(&self, vault: &str, since: u64) -> Result<Changes, String> {
        let (status, bytes) = self.send(self.agent.get(&self.url(vault, &format!("changes?since={since}"))))?;
        match status {
            200 => parse_changes(&bytes),
            401 => Err("the server said the token isn't one of its devices".into()),
            code => Err(format!("the server answered {code} for its changes")),
        }
    }

    fn fetch(&self, vault: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
        let (status, bytes) = self.send(self.agent.get(&self.url(vault, &format!("file/{}", encode_path(path))))) ?;
        match status {
            200 => Ok(Some(bytes)),
            404 => Ok(None),
            401 => Err("the server said the token isn't one of its devices".into()),
            code => Err(format!("the server answered {code} for {path}")),
        }
    }

    fn put(&self, vault: &str, path: &str, bytes: &[u8], base: Option<&str>) -> Result<WriteOutcome, String> {
        let req = self
            .agent
            .put(&self.url(vault, &format!("file/{}", encode_path(path))))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("X-Base", base.unwrap_or("none"));
        let resp = req.send(bytes).map_err(|e| format!("offline: {e}"))?;
        let status = resp.status().as_u16();
        let body = resp.into_body().read_to_vec().map_err(|e| format!("offline: {e}"))?;
        parse_write(status, &body)
    }

    fn erase(&self, vault: &str, path: &str, base: Option<&str>) -> Result<WriteOutcome, String> {
        let req = self.agent.delete(&self.url(vault, &format!("file/{}", encode_path(path)))).header("X-Base", base.unwrap_or("none"));
        let (status, body) = self.send(req)?;
        parse_write(status, &body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("whorl-sync-test-{}-{name}", std::process::id()));
        let _ = crate::vfs::remove_dir_all(&dir);
        crate::vfs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(folder: &Path, path: &str, text: &str) {
        let there = folder.join(path);
        crate::vfs::create_dir_all(there.parent().unwrap()).unwrap();
        crate::vfs::write(there, text).unwrap();
    }

    #[test]
    fn hashes_are_sha_256_hex() {
        assert_eq!(hash(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hash(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }

    #[test]
    fn what_syncs_is_what_sync_md_says() {
        for path in ["2026-12-07.whorl", "Notes/Bread.whorl", "Notes/Food/Soup.whorl", "Attachments/2026-12-09-143210.png", "Attachments/a/b.gif", ".whorl-lock"] {
            assert!(is_syncable(path), "{path}");
        }
        for path in [".history/2026-12-07.whorl/x.whorl", ".whorl-sync", ".sync/log", "Notes/Bread.whorl.part", "Attachments/x.png.tmp", "README.md", "../evil.whorl", ".hidden/Notes/x.whorl", ""] {
            assert!(!is_syncable(path), "{path}");
        }
    }

    #[test]
    fn pull_decisions_cover_both_sides() {
        let (a, b, c) = ("aaa", "bbb", "ccc");
        // Here's unchanged since the last sync: take the server's, changed or deleted.
        assert_eq!(decide_pull(Some(a), Some(a), Some(b)), Pull::Apply);
        assert_eq!(decide_pull(Some(a), Some(a), None), Pull::Apply);
        // Both deleted, or both the same new thing: already there.
        assert_eq!(decide_pull(None, Some(a), None), Pull::Already);
        assert_eq!(decide_pull(Some(b), Some(a), Some(b)), Pull::Already);
        assert_eq!(decide_pull(None, None, None), Pull::Already);
        // Both changed: conflict.
        assert_eq!(decide_pull(Some(b), Some(a), Some(c)), Pull::Conflict);
        // Deleted here, changed there, and the other way round: conflict.
        assert_eq!(decide_pull(None, Some(a), Some(b)), Pull::Conflict);
        assert_eq!(decide_pull(Some(b), Some(a), None), Pull::Conflict);
        // First sync, no base: everything here that differs there is a conflict,
        // and what's only there comes down clean.
        assert_eq!(decide_pull(Some(a), None, Some(b)), Pull::Conflict);
        assert_eq!(decide_pull(Some(a), None, None), Pull::Conflict);
        assert_eq!(decide_pull(None, None, Some(b)), Pull::Apply);
        assert_eq!(decide_pull(Some(b), None, Some(b)), Pull::Already);
    }

    #[test]
    fn push_decisions_cover_new_changed_and_gone() {
        assert_eq!(decide_push(Some("a"), Some("a")), None);
        assert_eq!(decide_push(None, None), None);
        assert_eq!(decide_push(Some("b"), Some("a")), Some(Push::Put));
        assert_eq!(decide_push(Some("b"), None), Some(Push::Put));
        assert_eq!(decide_push(None, Some("a")), Some(Push::Delete));
    }

    #[test]
    fn urls_are_encoded_part_by_part() {
        assert_eq!(encode_path("Notes/My Bread.whorl"), "Notes/My%20Bread.whorl");
        assert_eq!(encode_path("Attachments/café.png"), "Attachments/caf%C3%A9.png");
        assert_eq!(encode_segment("My Journal-1_2"), "My%20Journal-1_2");
        assert_eq!(encode_segment("a+b&c"), "a%2Bb%26c");
    }

    #[test]
    fn conflict_titles_name_the_page_device_and_when() {
        assert_eq!(
            conflict_title("Notes/Bread.whorl", b"# Bread\n\nFlour.\n", "Desktop", "2026-12-09 14.03"),
            "Bread (conflict Desktop 2026-12-09 14.03)"
        );
        // A day is called by its ISO date, as Android calls it.
        assert!(conflict_title("2026-12-07.whorl", b"Walked to work.\n", "Phone", "2026-12-09 14.03").starts_with("2026-12-07 (conflict Phone 2026-12-09 14.03)"));
        // No heading: the file's name.
        assert_eq!(conflict_title("Notes/Soup.whorl", b"Hot.\n", "Desktop", "2026-12-09 14.03"), "Soup (conflict Desktop 2026-12-09 14.03)");
    }

    #[test]
    fn a_conflict_copy_is_a_note_in_notes() {
        let folder = temp("copy");
        let kept = write_conflict_copy(&folder, "Notes/Bread.whorl", b"# Bread\n\nFlour.\n", "Desktop", "2026-12-09 14.03").unwrap();
        assert_eq!(kept.parent().unwrap(), folder.join("Notes").as_path());
        assert_eq!(crate::vfs::read_to_string(&kept).unwrap(), "# Bread (conflict Desktop 2026-12-09 14.03)\n\nFlour.\n");
        // Again in the same minute: another name, no overwriting.
        let again = write_conflict_copy(&folder, "Notes/Bread.whorl", b"# Bread\n\nWater.\n", "Desktop", "2026-12-09 14.03").unwrap();
        assert_ne!(kept, again);
        assert!(crate::vfs::read_to_string(&again).unwrap().contains("Water."));
        // A picture is kept beside itself, and the lock file has no copy.
        let kept = write_conflict_copy(&folder, "Attachments/cat.png", b"png?", "Desktop", "2026-12-09 14.03").unwrap();
        assert_eq!(kept, folder.join("Attachments/cat (conflict Desktop 2026-12-09 14.03).png"));
        assert_eq!(write_conflict_copy(&folder, ".whorl-lock", b"lock", "Desktop", "2026-12-09 14.03"), None);
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_sealed_pages_conflict_copy_stays_sealed() {
        let folder = temp("sealed");
        let (_, key) = crate::seal::Lock::new("a long passphrase");
        let sealed = key.seal("# Bread\n\nFlour.\n");
        let kept = write_conflict_copy(&folder, "Notes/Bread.whorl", &sealed, "Desktop", "2026-12-09 14.03").unwrap();
        assert_eq!(crate::vfs::read(&kept).unwrap(), sealed);
        assert!(kept.to_string_lossy().contains("Bread (conflict Desktop 2026-12-09 14.03)"));
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn state_round_trips_through_its_file() {
        let folder = temp("state");
        let mut state = SyncState::load(&folder);
        assert_eq!(state.vault, folder.file_name().unwrap().to_string_lossy());
        state.server = "http://127.0.0.1:8080".into();
        state.vault = "My Journal".into();
        state.device = "Desktop".into();
        state.rev = 7;
        state.last = Some(42);
        state.base.insert("Notes/My Bread.whorl".into(), "abc".into());
        state.save(&folder).unwrap();
        assert!(!folder.join(".whorl-sync.part").exists());
        assert_eq!(SyncState::load(&folder), state);
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn scanning_finds_syncable_files_only() {
        let folder = temp("scan");
        put(&folder, "2026-12-07.whorl", "Walked.\n");
        put(&folder, "Notes/Bread.whorl", "# Bread\n");
        put(&folder, "Attachments/cat.png", "?PNG");
        put(&folder, ".history/2026-12-07.whorl/2026-12-07 14.03.22.whorl", "Old.\n");
        put(&folder, "Notes/Bread.whorl.part", "half");
        put(&folder, ".whorl-sync", "rev\t0\n");
        put(&folder, "README.md", "no\n");
        let found = scan(&folder);
        assert_eq!(
            found.keys().cloned().collect::<Vec<_>>(),
            ["2026-12-07.whorl", "Attachments/cat.png", "Notes/Bread.whorl"]
        );
        assert_eq!(found["Notes/Bread.whorl"], hash(b"# Bread\n"));
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    /// A server in memory, speaking SYNC.md's rules: revs count up, a write whose base
    /// isn't what's there now is a 409, and the same bytes again make no new rev.
    struct Fake {
        inner: std::sync::Mutex<FakeInner>,
    }

    struct FakeInner {
        files: BTreeMap<String, Vec<u8>>,
        log: Vec<RemoteFile>,
        rev: u64,
        /// Move this onto the server the first time a put is tried, to force a 409.
        hijack: Option<(String, Vec<u8>)>,
    }

    impl FakeInner {
        fn seed(&mut self, path: &str, bytes: &[u8]) {
            self.rev += 1;
            self.log.push(RemoteFile { path: path.into(), hash: Some(hash(bytes)), rev: self.rev });
            self.files.insert(path.into(), bytes.to_vec());
        }

        fn current(&self, path: &str) -> Option<String> {
            self.files.get(path).map(|b| hash(b))
        }
    }

    impl Fake {
        fn new() -> Fake {
            Fake { inner: std::sync::Mutex::new(FakeInner { files: BTreeMap::new(), log: vec![], rev: 0, hijack: None }) }
        }

        fn seed(&self, path: &str, text: &str) {
            self.inner.lock().unwrap().seed(path, text.as_bytes());
        }

        fn seed_gone(&self, path: &str) {
            let mut inner = self.inner.lock().unwrap();
            inner.rev += 1;
            let rev = inner.rev;
            inner.log.push(RemoteFile { path: path.into(), hash: None, rev });
            inner.files.remove(path);
        }

        fn files(&self) -> BTreeMap<String, Vec<u8>> {
            self.inner.lock().unwrap().files.clone()
        }

        fn rev(&self) -> u64 {
            self.inner.lock().unwrap().rev
        }
    }

    impl Server for Fake {
        fn changes(&self, _vault: &str, since: u64) -> Result<Changes, String> {
            let inner = self.inner.lock().unwrap();
            let mut latest: BTreeMap<String, RemoteFile> = BTreeMap::new();
            for entry in &inner.log {
                if entry.rev > since {
                    latest.insert(entry.path.clone(), entry.clone());
                }
            }
            let mut files: Vec<_> = latest.into_values().collect();
            files.sort_by_key(|f| f.rev);
            Ok(Changes { rev: inner.rev, files })
        }

        fn fetch(&self, _vault: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(self.inner.lock().unwrap().files.get(path).cloned())
        }

        fn put(&self, _vault: &str, path: &str, bytes: &[u8], base: Option<&str>) -> Result<WriteOutcome, String> {
            let mut inner = self.inner.lock().unwrap();
            if let Some((hijack_path, hijack_bytes)) = inner.hijack.take() {
                inner.seed(&hijack_path, &hijack_bytes);
            }
            let current = inner.current(path);
            if current.as_deref() != base {
                return Ok(WriteOutcome::Conflict { hash: current });
            }
            if current.as_deref() == Some(hash(bytes).as_str()) {
                return Ok(WriteOutcome::Done { rev: inner.rev, hash: current });
            }
            inner.seed(path, bytes);
            Ok(WriteOutcome::Done { rev: inner.rev, hash: Some(hash(bytes)) })
        }

        fn erase(&self, _vault: &str, path: &str, base: Option<&str>) -> Result<WriteOutcome, String> {
            let mut inner = self.inner.lock().unwrap();
            let current = inner.current(path);
            if current.as_deref() != base {
                return Ok(WriteOutcome::Conflict { hash: current });
            }
            if current.is_none() {
                return Ok(WriteOutcome::Done { rev: inner.rev, hash: None });
            }
            inner.rev += 1;
            let rev = inner.rev;
            inner.log.push(RemoteFile { path: path.into(), hash: None, rev });
            inner.files.remove(path);
            Ok(WriteOutcome::Done { rev: inner.rev, hash: None })
        }
    }

    /// Edits a local file the first time it's fetched, as the app saving while a sync runs.
    struct EditOnFetch {
        server: Fake,
        folder: PathBuf,
        edited: std::cell::Cell<bool>,
    }

    impl Server for EditOnFetch {
        fn changes(&self, vault: &str, since: u64) -> Result<Changes, String> {
            self.server.changes(vault, since)
        }
        fn fetch(&self, vault: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
            if self.edited.take() {
                put(&self.folder, path, "# Bread\n\nEdited during sync.\n");
            }
            self.server.fetch(vault, path)
        }
        fn put(&self, vault: &str, path: &str, bytes: &[u8], base: Option<&str>) -> Result<WriteOutcome, String> {
            self.server.put(vault, path, bytes, base)
        }
        fn erase(&self, vault: &str, path: &str, base: Option<&str>) -> Result<WriteOutcome, String> {
            self.server.erase(vault, path, base)
        }
    }

    /// Points the vault's state file at another server the first time changes are asked.
    struct ChangeSettingsOnChanges {
        server: Fake,
        folder: PathBuf,
    }

    impl Server for ChangeSettingsOnChanges {
        fn changes(&self, vault: &str, since: u64) -> Result<Changes, String> {
            let mut other = state_for(&self.folder);
            other.server = "http://new.test".into();
            other.vault = "Other".into();
            other.save(&self.folder).unwrap();
            self.server.changes(vault, since)
        }
        fn fetch(&self, vault: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
            self.server.fetch(vault, path)
        }
        fn put(&self, vault: &str, path: &str, bytes: &[u8], base: Option<&str>) -> Result<WriteOutcome, String> {
            self.server.put(vault, path, bytes, base)
        }
        fn erase(&self, vault: &str, path: &str, base: Option<&str>) -> Result<WriteOutcome, String> {
            self.server.erase(vault, path, base)
        }
    }

    fn state_for(folder: &Path) -> SyncState {
        let mut state = SyncState::load(folder);
        state.server = "http://example.test".into();
        state.vault = "Journal".into();
        state.device = "Desktop".into();
        state
    }

    #[test]
    fn a_first_sync_keeps_both_sides_of_a_conflict_and_pushes_the_rest() {
        let folder = temp("first");
        put(&folder, "2026-12-07.whorl", "Mine.\n");
        put(&folder, "Notes/Bread.whorl", "# Bread\n\nMine.\n");
        let server = Fake::new();
        server.seed("2026-12-07.whorl", "Theirs.\n");
        server.seed("Notes/Soup.whorl", "# Soup\n\nTheirs.\n");
        let mut state = state_for(&folder);
        let out = sync_once(&folder, &mut state, &server).unwrap();
        assert!(out.complete);
        // The server's day is here, and mine is kept as a note.
        assert_eq!(crate::vfs::read_to_string(folder.join("2026-12-07.whorl")).unwrap(), "Theirs.\n");
        let copies: Vec<_> = crate::vfs::read_dir(folder.join("Notes")).unwrap().flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().contains("conflict")).collect();
        assert_eq!(copies.len(), 1);
        assert!(crate::vfs::read_to_string(&copies[0]).unwrap().contains("Mine."));
        // Theirs-only came down, ours-only went up, and the copy went up too.
        assert!(folder.join("Notes/Soup.whorl").exists());
        assert_eq!(server.files()["Notes/Bread.whorl"], b"# Bread\n\nMine.\n");
        let copy_path = copies[0].strip_prefix(&folder).unwrap().to_string_lossy().replace('\\', "/");
        assert!(server.files().contains_key(&copy_path), "{copy_path}");
        assert_eq!(state.base["2026-12-07.whorl"], hash(b"Theirs.\n"));
        // Syncing again changes nothing: no new revs, no new copies.
        let rev = server.rev();
        let again = sync_once(&folder, &mut state, &server).unwrap();
        assert_eq!((again.pulled, again.pushed), (0, 0));
        assert_eq!(server.rev(), rev);
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_remote_delete_applies_and_a_local_edit_conflicts_with_it() {
        let folder = temp("delete");
        put(&folder, "Notes/A.whorl", "# A\n\nOne.\n");
        put(&folder, "Notes/B.whorl", "# B\n\nOne.\n");
        let server = Fake::new();
        server.seed("Notes/A.whorl", "# A\n\nOne.\n");
        server.seed("Notes/B.whorl", "# B\n\nOne.\n");
        let mut state = state_for(&folder);
        sync_once(&folder, &mut state, &server).unwrap();
        // A is deleted there untouched here; B is edited here and deleted there.
        put(&folder, "Notes/B.whorl", "# B\n\nEdited here.\n");
        server.seed_gone("Notes/A.whorl");
        server.seed_gone("Notes/B.whorl");
        let out = sync_once(&folder, &mut state, &server).unwrap();
        assert_eq!(out.conflicts, ["Notes/B.whorl"]);
        assert!(!folder.join("Notes/A.whorl").exists());
        assert!(!folder.join("Notes/B.whorl").exists());
        let names: Vec<String> = crate::vfs::read_dir(folder.join("Notes")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(names.iter().any(|n| n.starts_with("B (conflict")), "{names:?}");
        assert!(names.iter().any(|n| n.starts_with("B (conflict")) && !names.iter().any(|n| n.starts_with("A (conflict")), "{names:?}");
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn edits_and_deletes_push_with_their_base() {
        let folder = temp("push");
        put(&folder, "Notes/Bread.whorl", "# Bread\n\nOne.\n");
        let server = Fake::new();
        let mut state = state_for(&folder);
        sync_once(&folder, &mut state, &server).unwrap();
        assert_eq!(server.files()["Notes/Bread.whorl"], b"# Bread\n\nOne.\n");
        put(&folder, "Notes/Bread.whorl", "# Bread\n\nTwo.\n");
        sync_once(&folder, &mut state, &server).unwrap();
        assert_eq!(server.files()["Notes/Bread.whorl"], b"# Bread\n\nTwo.\n");
        crate::vfs::remove_file(folder.join("Notes/Bread.whorl")).unwrap();
        sync_once(&folder, &mut state, &server).unwrap();
        assert!(!server.files().contains_key("Notes/Bread.whorl"));
        assert!(!state.base.contains_key("Notes/Bread.whorl"));
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_push_that_meets_a_newer_server_version_is_sorted_by_the_next_pull() {
        let folder = temp("race");
        put(&folder, "Notes/Bread.whorl", "# Bread\n\nMine.\n");
        let server = Fake::new();
        server.inner.lock().unwrap().hijack = Some(("Notes/Bread.whorl".into(), b"# Bread\n\nTheirs.\n".to_vec()));
        let mut state = state_for(&folder);
        // The put meets Theirs and answers 409; the pull that follows keeps Mine as a
        // copy, takes Theirs, and pushes the copy.
        let out = sync_once(&folder, &mut state, &server).unwrap();
        assert_eq!(crate::vfs::read_to_string(folder.join("Notes/Bread.whorl")).unwrap(), "# Bread\n\nTheirs.\n");
        assert_eq!(out.conflicts, ["Notes/Bread.whorl"]);
        assert!(server.files().values().any(|b| b.starts_with(b"# Bread (conflict")));
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn syncable_paths_are_case_sensitive_and_have_no_dot_parts() {
        for path in ["Attachments/cat.PNG.PART", "Notes/Café/déjà.whorl", "Notes/My Bread.whorl"] {
            assert!(is_syncable(path), "{path}");
        }
        for path in [
            ".hidden/x.whorl",
            "Notes/.draft.whorl",
            "Attachments/.cat.png",
            "X.WHORL",
            "Notes/Bread.Whorl",
            "Attachments/cat.png.part",
            "Attachments/cat.png.tmp",
            "Notes/a\\b.whorl",
            "Notes/./Bread.whorl",
        ] {
            assert!(!is_syncable(path), "{path}");
        }
        assert!(!is_syncable(&format!("Notes/{}.whorl", "a".repeat(252))));
    }

    #[test]
    fn a_days_conflict_title_is_its_iso_date() {
        assert_eq!(
            conflict_title("2026-12-07.whorl", b"# A heading\n\nWalked.\n", "Phone", "2026-12-09 14.03"),
            "2026-12-07 (conflict Phone 2026-12-09 14.03)"
        );
        // A device name can't break the heading or the file name.
        assert_eq!(
            conflict_title("Notes/Bread.whorl", b"# Bread\n", "My\tMac\nPro/x", "2026-12-09 14.03"),
            "Bread (conflict My Mac Pro x 2026-12-09 14.03)"
        );
    }

    #[test]
    fn vault_names_need_a_letter_or_digit_and_fit() {
        assert!(!vault_name_ok("---"));
        assert!(!vault_name_ok("___"));
        assert!(!vault_name_ok(&"a".repeat(256)));
        assert!(vault_name_ok("Café"));
    }

    #[test]
    fn state_survives_paths_with_tabs_newlines_and_backslashes() {
        let folder = temp("awkward");
        let mut state = SyncState::load(&folder);
        state.server = "http://127.0.0.1:8080".into();
        state.vault = " Journal ".into();
        state.device = "My Mac".into();
        state.rev = 3;
        for path in ["Notes/a\nb\tc.whorl", "Notes/a\\nb.whorl", "Notes/trail\\.whorl", "Notes/ leading.whorl"] {
            state.base.insert(path.into(), "abc".into());
        }
        state.save(&folder).unwrap();
        assert_eq!(SyncState::load(&folder), state);
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_change_without_a_hash_is_not_a_delete() {
        assert!(parse_changes(br#"{"rev":1,"files":[{"path":"Notes/A.whorl","rev":1}]}"#).is_err());
        assert!(parse_changes(br#"{"files":[]}"#).is_err());
    }

    #[test]
    fn scanning_doesnt_turn_a_backslash_in_a_name_into_a_folder() {
        let folder = temp("backslash");
        put(&folder, "Notes/a\\b.whorl", "# A\n");
        put(&folder, "Notes/Bread.whorl", "# Bread\n");
        let found = scan(&folder);
        assert!(!found.contains_key("Notes/a/b.whorl"), "{found:?}");
        assert!(!found.contains_key("Notes/a\\b.whorl"), "{found:?}");
        assert!(found.contains_key("Notes/Bread.whorl"));
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_server_whose_rev_went_backwards_starts_again() {
        let folder = temp("reset");
        put(&folder, "Notes/A.whorl", "# A\n\nOne.\n");
        put(&folder, "Notes/B.whorl", "# B\n\nOne.\n");
        let server = Fake::new();
        server.seed("Notes/A.whorl", "# A\n\nOne.\n");
        server.seed("Notes/B.whorl", "# B\n\nOne.\n");
        let mut state = state_for(&folder);
        sync_once(&folder, &mut state, &server).unwrap();
        // The server is reset and rebuilt: rev 1, holding a new A and no B.
        {
            let mut inner = server.inner.lock().unwrap();
            inner.files.clear();
            inner.log.clear();
            inner.rev = 0;
            inner.seed("Notes/A.whorl", b"# A\n\nReset.\n");
        }
        let out = sync_once(&folder, &mut state, &server).unwrap();
        assert!(out.complete);
        assert_eq!(crate::vfs::read_to_string(folder.join("Notes/A.whorl")).unwrap(), "# A\n\nReset.\n");
        // B was only here: it goes back up, and the old A is kept as a copy.
        assert_eq!(server.files()["Notes/B.whorl"], b"# B\n\nOne.\n");
        assert!(server.files().values().any(|b| b.starts_with(b"# A (conflict")));
        assert_eq!(state.rev, server.rev());
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_push_rev_doesnt_skip_a_change_that_landed_before_it() {
        let folder = temp("skip");
        put(&folder, "Notes/A.whorl", "# A\n\nMine.\n");
        put(&folder, "Notes/B.whorl", "# B\n\nMine.\n");
        let server = Fake::new();
        // Pushing A first lands Theirs-B on the server, then A gets a higher rev.
        server.inner.lock().unwrap().hijack = Some(("Notes/B.whorl".into(), b"# B\n\nTheirs.\n".to_vec()));
        let mut state = state_for(&folder);
        let out = sync_once(&folder, &mut state, &server).unwrap();
        assert!(out.complete, "{out:?}");
        assert_eq!(crate::vfs::read_to_string(folder.join("Notes/B.whorl")).unwrap(), "# B\n\nTheirs.\n");
        assert!(server.files().values().any(|b| b.starts_with(b"# B (conflict")));
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_edit_saved_during_the_pull_is_kept() {
        let folder = temp("fresh");
        put(&folder, "Notes/Bread.whorl", "# Bread\n\nOne.\n");
        let inner = Fake::new();
        inner.seed("Notes/Bread.whorl", "# Bread\n\nOne.\n");
        let wrapper = EditOnFetch { server: inner, folder: folder.clone(), edited: std::cell::Cell::new(false) };
        let mut state = state_for(&folder);
        sync_once(&folder, &mut state, &wrapper).unwrap();
        wrapper.server.seed("Notes/Bread.whorl", "# Bread\n\nTwo.\n");
        wrapper.edited.set(true);
        let out = sync_once(&folder, &mut state, &wrapper).unwrap();
        assert_eq!(out.conflicts, ["Notes/Bread.whorl"]);
        assert_eq!(crate::vfs::read_to_string(folder.join("Notes/Bread.whorl")).unwrap(), "# Bread\n\nTwo.\n");
        assert!(wrapper.server.files().values().any(|b| b.windows(18).any(|w| w == b"Edited during sync")), "{:?}", wrapper.server.files());
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_conflict_copy_that_cant_be_kept_stops_the_overwrite() {
        let folder = temp("nocopy");
        put(&folder, "2026-12-07.whorl", "Mine.\n");
        // Notes is a file, so no copy can be kept in it.
        put(&folder, "Notes", "not a folder\n");
        let server = Fake::new();
        server.seed("2026-12-07.whorl", "Theirs.\n");
        let mut state = state_for(&folder);
        let err = sync_once(&folder, &mut state, &server).unwrap_err();
        assert!(err.contains("conflict"), "{err}");
        assert_eq!(crate::vfs::read_to_string(folder.join("2026-12-07.whorl")).unwrap(), "Mine.\n");
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn settings_changed_mid_sync_are_not_overwritten() {
        let folder = temp("midset");
        put(&folder, "Notes/Bread.whorl", "# Bread\n\nMine.\n");
        let inner = Fake::new();
        let wrapper = ChangeSettingsOnChanges { server: inner, folder: folder.clone() };
        let mut state = state_for(&folder);
        let _ = sync_once(&folder, &mut state, &wrapper).unwrap();
        let saved = SyncState::load(&folder);
        assert_eq!(saved.server, "http://new.test");
        assert_eq!(saved.vault, "Other");
        crate::vfs::remove_dir_all(folder).unwrap();
    }
}
