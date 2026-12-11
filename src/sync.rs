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

/// The empty file in every folder under `Notes` that stands for the folder, so
/// empty folders sync too. Never shown.
pub const FOLDER_MARK: &str = ".folder";

/// Whether `path` (relative to the vault, with `/` between parts) is one that syncs,
/// as SYNC.md sets out: `.whorl-lock`, every `*.whorl`, and everything in
/// `Attachments/`, with no part empty, starting with `.` or over 255 bytes, no
/// `\` or NUL, and no `.part`/`.tmp` name; and a folder's `.folder` marker. All
/// case-sensitive.
pub fn is_syncable(path: &str) -> bool {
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
    /// The vault rev as an ETag (`"rev-M-<chain>"` from a newer server,
    /// `"rev-M"` from an older one), when the server sent one: sent back as
    /// `If-None-Match` on the next poll.
    pub etag: String,
    /// The server answered 304: `since` already was its rev, nothing changed.
    pub not_modified: bool,
    /// The server's hash chain at `rev` (SYNC.md), or empty from a server
    /// that predates chains.
    pub chain: String,
    /// The server's hash chain at the `since` asked with, or empty as above.
    pub since_chain: String,
}

/// One file to write in a batch (`bytes` None is a delete), with the hash
/// it is based on (None for a new file), as SYNC.md's batched write takes.
#[derive(Clone, Debug, PartialEq)]
pub struct WriteOp {
    pub path: String,
    pub base: Option<String>,
    pub bytes: Option<Vec<u8>>,
}

/// About how many file bytes one batched request carries (SYNC.md): one
/// larger file still goes, alone.
pub const BATCH_BYTES: usize = 4 * 1024 * 1024;

/// How many pulled files are fetched in one go before they're written down.
const PULL_CHUNK: usize = 128;

/// Greedy slices of `ops` totalling at most `limit` file bytes each; one op
/// over the limit gets a slice of its own.
pub fn chunk_ops(ops: &[WriteOp], limit: usize) -> Vec<&[WriteOp]> {
    let mut chunks = vec![];
    let mut start = 0;
    let mut total = 0usize;
    for (i, op) in ops.iter().enumerate() {
        let size = op.bytes.as_ref().map_or(0, Vec::len);
        if i > start && total + size > limit {
            chunks.push(&ops[start..i]);
            start = i;
            total = 0;
        }
        total += size;
    }
    if start < ops.len() {
        chunks.push(&ops[start..]);
    }
    chunks
}

/// What a `PUT` or `DELETE` answers.
#[derive(Clone, Debug, PartialEq)]
pub enum WriteOutcome {
    /// `chain` is the server's hash chain at `rev` (SYNC.md), or empty from
    /// a server that predates chains.
    Done { rev: u64, hash: Option<String>, chain: String },
    /// The server's hash isn't the base we sent: stop, and let the next pull sort it out.
    Conflict { hash: Option<String> },
}

/// Talking to one server. The real one is over HTTP; tests can be anything.
/// The batched calls default to one-at-a-time, which is also the fallback
/// when a server has no batch endpoints (SYNC.md).
pub trait Server {
    fn changes(&self, vault: &str, since: u64, etag: &str) -> Result<Changes, String>;
    fn fetch(&self, vault: &str, path: &str) -> Result<Option<Vec<u8>>, String>;
    fn put(&self, vault: &str, path: &str, bytes: &[u8], base: Option<&str>) -> Result<WriteOutcome, String>;
    fn erase(&self, vault: &str, path: &str, base: Option<&str>) -> Result<WriteOutcome, String>;

    /// Every path's bytes, in the order asked (None where the server hasn't got it).
    fn fetch_many(&self, vault: &str, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>, String> {
        paths.iter().map(|p| self.fetch(vault, p)).collect()
    }

    /// Whether the server takes `.folder` markers (older ones refuse them).
    fn takes_folders(&self) -> bool {
        true
    }

    /// One outcome per op, in order; a conflict doesn't stop the rest.
    fn write_many(&self, vault: &str, ops: &[WriteOp]) -> Result<Vec<WriteOutcome>, String> {
        ops.iter()
            .map(|op| match &op.bytes {
                Some(bytes) => self.put(vault, &op.path, bytes, op.base.as_deref()),
                None => self.erase(vault, &op.path, op.base.as_deref()),
            })
            .collect()
    }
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
    /// The last changes ETag, for the next poll's `If-None-Match`.
    pub etag: String,
    /// The server's hash chain at `rev`, as a `changes` answer last reported
    /// it (empty with an older server, which sends none).
    pub chain: String,
    /// The highest rev a push answer ever reported for this vault, and the
    /// chain at it: proof the server once held that history, so a server now
    /// below it (or with a different chain there) was restored (SYNC.md).
    pub pushed_rev: u64,
    pub pushed_chain: String,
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
            etag: String::new(),
            chain: String::new(),
            pushed_rev: 0,
            pushed_chain: String::new(),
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
                (Some("etag"), Some(v), _) => state.etag = value(v, escaped),
                (Some("chain"), Some(v), _) => state.chain = value(v, escaped),
                (Some("pushed"), Some(r), Some(c)) => {
                    state.pushed_rev = r.trim().parse().unwrap_or(0);
                    state.pushed_chain = value(c, escaped);
                }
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
        if !self.etag.is_empty() {
            out.push_str(&format!("etag\t{}\n", escape_field(&self.etag)));
        }
        if !self.chain.is_empty() {
            out.push_str(&format!("chain\t{}\n", escape_field(&self.chain)));
        }
        if self.pushed_rev > 0 || !self.pushed_chain.is_empty() {
            out.push_str(&format!("pushed\t{}\t{}\n", self.pushed_rev, escape_field(&self.pushed_chain)));
        }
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

/// A file's hash for `scan`. In a browser the in-memory vault stamps every
/// write with a strictly later time, so a file unchanged since it was last
/// hashed (same time, same length) needn't be read and hashed again: after
/// a save, only the edited file is re-hashed.
fn scan_hash(path: &Path) -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    {
        use std::cell::RefCell;
        use std::time::SystemTime;
        thread_local! {
            static CACHE: RefCell<BTreeMap<String, (u64, SystemTime, String)>> = RefCell::new(BTreeMap::new());
        }
        let meta = crate::vfs::metadata(path).ok()?;
        let (len, modified) = (meta.len(), meta.modified().ok()?);
        let key = path.to_string_lossy().into_owned();
        let hit = CACHE.with(|c| c.borrow().get(&key).filter(|(l, t, _)| *l == len && *t == modified).map(|(_, _, h)| h.clone()));
        if let Some(h) = hit {
            return Some(h);
        }
        let bytes = crate::vfs::read(path).ok()?;
        let h = hash(&bytes);
        CACHE.with(|c| c.borrow_mut().insert(key, (len, modified, h.clone())));
        Some(h)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::vfs::read(path).ok().map(|b| hash(&b))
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
                    && let Some(h) = scan_hash(&path)
                {
                    found.insert(name, h);
                }
            }
        }
    }
    found
}

/// Gives every folder under `Notes` its marker, so folders made before
/// markers, or outside Whorl, sync too.
pub fn mark_folders(folder: &Path) {
    let mut dirs = vec![folder.join("Notes")];
    while let Some(dir) = dirs.pop() {
        for entry in crate::vfs::read_dir(&dir).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) && !entry.file_name().to_string_lossy().starts_with('.') {
                let mark = entry.path().join(FOLDER_MARK);
                if !crate::vfs::exists(&mark) {
                    let _ = crate::vfs::write(&mark, b"");
                }
                dirs.push(entry.path());
            }
        }
    }
}

fn is_mark(path: &str) -> bool {
    path.rsplit('/').next() == Some(FOLDER_MARK)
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

/// Removes `path` from the vault. Already gone is fine. Folders don't sync, only the files in
/// them, so a folder this leaves empty goes too: a folder deleted or moved on another device
/// would otherwise stay here, empty, for good. `Notes`, `Deleted` and `Attachments` themselves
/// stay.
pub fn delete_local(folder: &Path, path: &str) -> std::io::Result<()> {
    match crate::vfs::remove_file(folder.join(path)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut dir = folder.join(path);
    while dir.pop() && dir != folder && dir.parent().is_some_and(|p| p != folder) && dir.starts_with(folder) {
        let empty = crate::vfs::read_dir(&dir).is_ok_and(|mut entries| entries.next().is_none());
        if !empty || crate::vfs::remove_dir(&dir).is_err() {
            break;
        }
    }
    Ok(())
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

/// Whether a `changes` answer says the server's history is not the one this
/// state was built on (SYNC.md): its rev went backwards, the chain at our rev
/// is a different one (it was restored and climbed back), or it no longer
/// reaches a rev a push answer once reported — or reports a different chain
/// there. Older servers send no chains, and only the rev checks apply then.
fn restored(state: &SyncState, since: u64, changes: &Changes) -> bool {
    if changes.rev < since {
        return true;
    }
    if !state.chain.is_empty() && !changes.since_chain.is_empty() && changes.since_chain != state.chain {
        return true;
    }
    if state.pushed_rev > 0 && changes.rev < state.pushed_rev {
        return true;
    }
    if !state.pushed_chain.is_empty() {
        if changes.rev == state.pushed_rev && !changes.chain.is_empty() && changes.chain != state.pushed_chain {
            return true;
        }
        if since == state.pushed_rev && !changes.since_chain.is_empty() && changes.since_chain != state.pushed_chain {
            return true;
        }
    }
    false
}

/// Whether a push answer's rev sits strictly inside this `changes` answer, so
/// its chain here can't be compared with the one the push reported: ask again
/// with `since` at that rev, whose answer reports the chain there.
fn push_unverified(state: &SyncState, since: u64, changes: &Changes) -> bool {
    state.pushed_rev > since && state.pushed_rev < changes.rev && !state.pushed_chain.is_empty() && !changes.chain.is_empty()
}

/// Forgets everything this state took from the server, so the next pull is a
/// first sync from rev 0 (which keeps conflict copies, so nothing is lost).
fn forget_history(state: &mut SyncState) {
    state.rev = 0;
    state.base.clear();
    state.chain.clear();
    state.pushed_rev = 0;
    state.pushed_chain.clear();
}

/// Remembers the highest rev a push answer reported, and the chain at it.
fn note_push(state: &mut SyncState, rev: u64, chain: &str) {
    if rev > state.pushed_rev {
        state.pushed_rev = rev;
        state.pushed_chain = chain.to_owned();
    } else if rev == state.pushed_rev && state.pushed_chain.is_empty() && !chain.is_empty() {
        state.pushed_chain = chain.to_owned();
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
    let mut takes_folders = None;
    for _ in 0..4 {
        out.complete = true;
        let changes = server.changes(&state.vault, since, &state.etag)?;
        if !changes.etag.is_empty() {
            state.etag = changes.etag.clone();
        }
        if restored(&state, since, &changes) {
            // The server was reset or restored from an older backup: forget
            // ours and start again, so nothing there is skipped for good.
            forget_history(&mut *state);
            since = 0;
            save_state(folder, state);
            continue;
        }
        if push_unverified(&state, since, &changes) {
            // A push answer once reported a rev inside this answer: ask for
            // the chain there before trusting the base that push built.
            let probe = server.changes(&state.vault, state.pushed_rev, "")?;
            if probe.rev < state.pushed_rev || (!probe.since_chain.is_empty() && probe.since_chain != state.pushed_chain) {
                forget_history(&mut *state);
                since = 0;
                save_state(folder, state);
                continue;
            }
        }
        if state.pushed_rev > 0 && state.pushed_rev <= changes.rev {
            // The server's rev reaches the push proof, and the comparisons
            // above passed (or a probe just verified the chain there).
            state.pushed_rev = 0;
            state.pushed_chain.clear();
        }
        // Files to fetch, in batches; a 304 answer has none to fetch.
        let mut pending: Vec<Pending> = vec![];
        let mut raced = false;
        // The base as this round found it, restored if the round races: files
        // applied before the raced one are already on disk (the next pull
        // records them again as Already), but the base must not claim past
        // the unmoved rev — a server restored in between would then skip
        // them for good instead of re-deciding them.
        let round_base = state.base.clone();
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
                    match &remote.hash {
                        Some(_) => {
                            pending.push(Pending { remote: remote.clone(), local_bytes, force });
                            if pending.len() >= PULL_CHUNK && apply_pending(folder, state, server, &mut pending, &when, &mut out)? {
                                raced = true;
                                break;
                            }
                        }
                        None => {
                            let kept = keep_copy(folder, &remote.path, &local_bytes, &remote.hash, force, &state.device, &when)?;
                            delete_local(folder, &remote.path).map_err(|e| format!("couldn't delete {}: {e}", remote.path))?;
                            record(&mut state.base, &remote.path, &remote.hash);
                            out.pulled += 1;
                            if force || kept {
                                out.conflicts.push(remote.path.clone());
                            }
                        }
                    }
                }
            }
        }
        if !raced && apply_pending(folder, state, server, &mut pending, &when, &mut out)? {
            raced = true;
        }
        if raced {
            // Another device pushed (or deleted) a file between the changes
            // answer and its fetch, so fetched bytes weren't the listed ones.
            // That file wasn't applied and nothing here overwrote or deleted
            // it; rev and base stay where they were, so the next round pulls
            // the new version. Incomplete until a round finishes clean.
            out.complete = false;
            state.base = round_base;
            save_state(folder, state);
            continue;
        }
        state.rev = changes.rev;
        if !changes.chain.is_empty() {
            state.chain.clone_from(&changes.chain);
        }
        since = changes.rev;
        save_state(folder, state);

        // Push whatever's here that the base doesn't have, in batches. Folder
        // markers only go to a server that takes them, asked once.
        mark_folders(folder);
        let mut here = scan(folder);
        if here.keys().any(|p| is_mark(p) && !state.base.contains_key(p)) && !*takes_folders.get_or_insert_with(|| server.takes_folders()) {
            here.retain(|p, _| !is_mark(p) || state.base.contains_key(p));
        }
        let mut paths: Vec<String> = here.keys().chain(state.base.keys()).cloned().collect();
        paths.sort();
        paths.dedup();
        let mut ops: Vec<WriteOp> = vec![];
        let mut mines: Vec<Option<String>> = vec![];
        for path in &paths {
            let base = state.base.get(path).cloned();
            match decide_push(here.get(path).map(String::as_str), base.as_deref()) {
                None => {}
                Some(Push::Put) => {
                    let Some(bytes) = read_local(folder, path) else { continue };
                    mines.push(Some(hash(&bytes)));
                    ops.push(WriteOp { path: path.clone(), base, bytes: Some(bytes) });
                }
                Some(Push::Delete) => {
                    mines.push(None);
                    ops.push(WriteOp { path: path.clone(), base, bytes: None });
                }
            }
        }
        let mut stopped = false;
        let mut pushed = false;
        // A push answer's rev/hash never moves the saved rev (see the rounds
        // above); the base only takes the hash we sent, which landed (or was
        // already there). A conflict stops this sync: the next pull sorts it.
        let outcomes = if ops.is_empty() { vec![] } else { server.write_many(&state.vault, &ops)? };
        for ((op, mine), outcome) in ops.iter().zip(&mines).zip(outcomes) {
            match outcome {
                WriteOutcome::Done { rev, chain, .. } => {
                    note_push(&mut *state, rev, &chain);
                    match mine {
                        Some(h) => drop(state.base.insert(op.path.clone(), h.clone())),
                        None => drop(state.base.remove(&op.path)),
                    }
                    out.pushed += 1;
                    pushed = true;
                }
                WriteOutcome::Conflict { .. } => stopped = true,
            }
        }
        if pushed {
            // Save the base and push proof now: if the confirming pull below
            // never arrives, the next sync still knows what the server once
            // reported, instead of trusting this base blindly (SYNC.md).
            save_state(folder, state);
        }
        if stopped {
            out.complete = false;
            save_state(folder, state);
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

/// A pulled file waiting for its bytes: what the server says, what was here
/// when it was decided, and whether keeping a copy is forced (a conflict).
struct Pending {
    remote: RemoteFile,
    local_bytes: Option<Vec<u8>>,
    force: bool,
}

/// Fetches a batch of pending files in one round trip (or a few, past the
/// server's cap) and applies them: conflict copies kept from what's here
/// now, then the server's bytes written in. True when the server moved on
/// mid-fetch — another device pushed a newer version of a file, or deleted
/// it, between the `changes` answer and this fetch, so the bytes that came
/// down aren't the listed ones (or aren't there): that file is left alone
/// here (nothing overwritten or deleted) and the caller goes round again,
/// rev unmoved, so the next pull picks up the new version.
fn apply_pending(
    folder: &Path,
    state: &mut SyncState,
    server: &dyn Server,
    pending: &mut Vec<Pending>,
    when: &str,
    out: &mut Outcome,
) -> Result<bool, String> {
    if pending.is_empty() {
        return Ok(false);
    }
    let paths: Vec<String> = pending.iter().map(|p| p.remote.path.clone()).collect();
    let fetched = server.fetch_many(&state.vault, &paths)?;
    if fetched.len() != pending.len() {
        return Err("the server sent the wrong number of files".into());
    }
    let mut raced = false;
    for (item, bytes) in pending.drain(..).zip(fetched) {
        let want = item.remote.hash.as_deref().unwrap_or_default();
        let Some(bytes) = bytes else {
            raced = true;
            break;
        };
        if hash(&bytes) != want {
            raced = true;
            break;
        }
        let kept = keep_copy(folder, &item.remote.path, &item.local_bytes, &item.remote.hash, item.force, &state.device, when)?;
        write_local(folder, &item.remote.path, &bytes).map_err(|e| format!("couldn't write {}: {e}", item.remote.path))?;
        record(&mut state.base, &item.remote.path, &item.remote.hash);
        out.pulled += 1;
        if item.force || kept {
            out.conflicts.push(item.remote.path.clone());
        }
    }
    pending.clear();
    Ok(raced)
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

// ---- updating the server itself ----
//
// Any client can ask its server to update itself: `POST /api/update` there
// checks the signed release, installs a newer server in the background and
// answers 202; the client then polls `GET /api/server` until the version
// changes (or the server reports why it couldn't). An older server answers
// 404 to both, which is `ServerOutcome::TooOld` here.

/// What `GET /api/server` answers.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerInfo {
    pub version: String,
    pub updating: bool,
    pub latest: Option<String>,
    pub error: Option<String>,
}

/// How asking the server about itself (or to update) came out.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerOutcome {
    /// Just looked: here's the server's state.
    Info(ServerInfo),
    /// Asked to update, and this already is the newest server.
    Current(String),
    /// Asked to update, and the server is now this version.
    Updated(String),
    /// The server has no `/api/update` endpoints: it predates updating itself.
    TooOld,
}

/// A background server look/update's answer, with its attempt.
pub struct ServerResult {
    pub attempt: u64,
    pub result: Result<ServerOutcome, String>,
}

/// Polls 3 s apart while the server updates: five minutes in all.
const SERVER_POLL_TRIES: usize = 100;

fn parse_server_info(bytes: &[u8]) -> Result<ServerInfo, String> {
    let bad = |what: &str| format!("the server's answer didn't read: {what}");
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| bad(&e.to_string()))?;
    let text = |key: &str| match value.get(key) {
        Some(serde_json::Value::String(s)) => Ok(Some(s.clone())),
        Some(serde_json::Value::Null) | None => Ok(None),
        _ => Err(bad(key)),
    };
    Ok(ServerInfo {
        version: text("version")?.ok_or_else(|| bad("version"))?,
        updating: value.get("updating").and_then(|v| v.as_bool()).ok_or_else(|| bad("updating"))?,
        latest: text("latest")?,
        error: text("error")?,
    })
}

fn server_error(status: u16, bytes: &[u8]) -> String {
    match status {
        401 => "the server said the token isn't one of its devices".into(),
        _ => serde_json::from_slice::<serde_json::Value>(bytes)
            .ok()
            .and_then(|v| v.get("error")?.as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("the server answered {status}")),
    }
}

/// Whether a `GET /api/server` answer says the server takes `.folder` markers.
fn folders_in(bytes: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes).is_ok_and(|v| v["folders"] == true)
}

/// What `GET /api/server` answered.
fn info_answer(status: u16, bytes: &[u8]) -> Result<ServerOutcome, String> {
    match status {
        200 => Ok(ServerOutcome::Info(parse_server_info(bytes)?)),
        404 => Ok(ServerOutcome::TooOld),
        _ => Err(server_error(status, bytes)),
    }
}

/// What `POST /api/update` answered. An install under way is `Info` with
/// `updating` set, at the version to poll away from.
fn update_answer(status: u16, bytes: &[u8]) -> Result<ServerOutcome, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).unwrap_or_default();
    let text = |key: &str| value.get(key).and_then(|v| v.as_str()).map(str::to_owned);
    match status {
        200 => Ok(ServerOutcome::Current(text("version").unwrap_or_default())),
        202 => Ok(ServerOutcome::Info(ServerInfo { version: text("version").unwrap_or_default(), updating: true, latest: text("latest"), error: None })),
        404 => Ok(ServerOutcome::TooOld),
        _ => Err(server_error(status, bytes)),
    }
}

/// What one look while the server updates settles: `None` while it's still
/// under way, or away (restarting), which is expected.
fn settled(from: &str, look: Result<ServerOutcome, String>) -> Option<Result<ServerOutcome, String>> {
    let Ok(ServerOutcome::Info(info)) = look else { return None };
    if info.version != from {
        Some(Ok(ServerOutcome::Updated(info.version)))
    } else if info.updating {
        None
    } else {
        Some(Err(info.error.unwrap_or_else(|| "the server stopped updating without a new version".into())))
    }
}

const STILL_UPDATING: &str = "the server is still updating — give it a minute, then check again";

/// Looks at the server, or asks it to update and polls until it has.
#[cfg(not(target_arch = "wasm32"))]
fn server_blocking(state: &SyncState, token: &str, update: bool) -> Result<ServerOutcome, String> {
    let server = UreqServer::new(&state.server, token);
    let look = || {
        let (status, bytes, _) = server.send(server.agent.get(&format!("{}/api/server", server.base)))?;
        info_answer(status, &bytes)
    };
    if !update {
        return look();
    }
    let (status, bytes) = server.post(&format!("{}/api/update", server.base), b"")?;
    let from = match update_answer(status, &bytes)? {
        ServerOutcome::Info(info) => info.version,
        done => return Ok(done),
    };
    for _ in 0..SERVER_POLL_TRIES {
        std::thread::sleep(std::time::Duration::from_secs(3));
        if let Some(done) = settled(&from, look()) {
            return done;
        }
    }
    Err(STILL_UPDATING.into())
}

#[cfg(not(target_arch = "wasm32"))]
static SERVER_TELL: OnceLock<Box<dyn Fn(ServerResult) + Send + Sync>> = OnceLock::new();

/// Says what a background server look/update finished with. Set once, at startup.
#[cfg(not(target_arch = "wasm32"))]
pub fn start_server(tell: impl Fn(ServerResult) + Send + Sync + 'static) {
    let _ = SERVER_TELL.set(Box::new(tell));
}

#[cfg(not(target_arch = "wasm32"))]
pub fn spawn_server(state: SyncState, token: String, attempt: u64, update: bool) {
    let _ = std::thread::Builder::new().name("server-update".into()).spawn(move || {
        let result = server_blocking(&state, &token, update);
        if let Some(tell) = SERVER_TELL.get() {
            tell(ServerResult { attempt, result });
        }
    });
}

/// A pause in a browser, so polling the server while it updates is paced.
#[cfg(target_arch = "wasm32")]
async fn sleep_ms(ms: i32) {
    let Some(window) = web_sys::window() else { return };
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

#[cfg(target_arch = "wasm32")]
async fn server_web(state: &SyncState, token: &str, update: bool) -> Result<ServerOutcome, String> {
    let url = |rest: &str| format!("{}/api/{rest}", state.server.trim_end_matches('/'));
    let look = || async {
        let (status, bytes) = http("GET", &url("server"), token, None, None).await?;
        info_answer(status, &bytes)
    };
    if !update {
        return look().await;
    }
    let (status, bytes) = http("POST", &url("update"), token, None, None).await?;
    let from = match update_answer(status, &bytes)? {
        ServerOutcome::Info(info) => info.version,
        done => return Ok(done),
    };
    for _ in 0..SERVER_POLL_TRIES {
        sleep_ms(3_000).await;
        if let Some(done) = settled(&from, look().await) {
            return done;
        }
    }
    Err(STILL_UPDATING.into())
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static SERVER_TELL: std::cell::RefCell<Option<Box<dyn Fn(ServerResult)>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(target_arch = "wasm32")]
pub fn start_server(tell: impl Fn(ServerResult) + 'static) {
    SERVER_TELL.with(|slot| *slot.borrow_mut() = Some(Box::new(tell)));
}

#[cfg(target_arch = "wasm32")]
pub fn spawn_server(state: SyncState, token: String, attempt: u64, update: bool) {
    wasm_bindgen_futures::spawn_local(async move {
        let result = server_web(&state, &token, update).await;
        SERVER_TELL.with(|slot| {
            if let Some(tell) = slot.borrow().as_ref() {
                tell(ServerResult { attempt, result });
            }
        });
    });
}

/// One request to the server, with the token and, for a write, the base hash. `offline:` when
/// the browser couldn't reach it, as the desktop client says the same.
#[cfg(target_arch = "wasm32")]
pub(crate) async fn http(method: &str, url: &str, token: &str, base: Option<&str>, body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String> {
    let (status, bytes, _) = http_h(method, url, token, base, body, &[]).await?;
    Ok((status, bytes))
}

/// As `http`, with extra headers (an `If-None-Match` poll). The browser
/// itself adds `Accept-Encoding` and undoes the server's gzip; see web.rs.
#[cfg(target_arch = "wasm32")]
pub(crate) async fn http_h(method: &str, url: &str, token: &str, base: Option<&str>, body: Option<&[u8]>, extra: &[(&str, &str)]) -> Result<(u16, Vec<u8>, String), String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let window = web_sys::window().ok_or_else(|| "offline: no window".to_owned())?;
    let headers = web_sys::Headers::new().map_err(|e| format!("offline: {e:?}"))?;
    headers.set("Authorization", &format!("Bearer {}", token.trim())).map_err(|e| format!("offline: {e:?}"))?;
    if let Some(base) = base {
        headers.set("X-Base", base).map_err(|e| format!("offline: {e:?}"))?;
    }
    for (name, value) in extra {
        headers.set(name, value).map_err(|e| format!("offline: {e:?}"))?;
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
    let etag = resp.headers().get("ETag").ok().flatten().unwrap_or_default();
    let buffered = resp.array_buffer().map_err(|e| format!("offline: {e:?}"))?;
    let bytes = JsFuture::from(buffered).await.map_err(|e| format!("offline: {e:?}"))?;
    Ok((status, js_sys::Uint8Array::new(&bytes).to_vec(), etag))
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn url_for(state: &SyncState, rest: &str) -> String {
    format!("{}/api/v/{}/{rest}", state.server.trim_end_matches('/'), encode_segment(&state.vault))
}

/// One file in a browser, or None where the server hasn't got it.
#[cfg(target_arch = "wasm32")]
async fn fetch_one_web(state: &SyncState, token: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
    let url = url_for(state, &format!("file/{}", encode_path(path)));
    let (status, bytes) = http("GET", &url, token, None, None).await?;
    match status {
        200 => Ok(Some(bytes)),
        404 => Ok(None),
        401 => Err("the server said the token isn't one of its devices".into()),
        code => Err(format!("the server answered {code} for {path}")),
    }
}

/// Many files in a browser, paging past the server's cap; one file at a
/// time where the server has no batch endpoint (404), as on desktop.
#[cfg(target_arch = "wasm32")]
async fn fetch_many_web(state: &SyncState, token: &str, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>, String> {
    let mut out: Vec<Option<Vec<u8>>> = vec![None; paths.len()];
    let mut remaining: Vec<usize> = (0..paths.len()).collect();
    while !remaining.is_empty() {
        let ask: Vec<String> = remaining.iter().map(|&i| paths[i].clone()).collect();
        let url = url_for(state, "files");
        let (status, bytes) = http("POST", &url, token, None, Some(&batch_read_body(&ask))).await?;
        match status {
            404 => {
                for &i in &remaining {
                    out[i] = fetch_one_web(state, token, &paths[i]).await?;
                }
                break;
            }
            401 => return Err("the server said the token isn't one of its devices".into()),
            200 => {}
            code => return Err(format!("the server answered {code} for its files")),
        }
        let got = parse_batch_read(&bytes)?;
        if got.is_empty() {
            let i = remaining[0];
            out[i] = fetch_one_web(state, token, &paths[i]).await?;
            remaining.remove(0);
            continue;
        }
        if got.len() > remaining.len() || got.iter().zip(&remaining).any(|(f, &i)| f.path != paths[i]) {
            return Err("the server sent files that weren't asked, or out of order".into());
        }
        let n = got.len();
        for (f, &i) in got.into_iter().zip(&remaining) {
            out[i] = f.body;
        }
        remaining.drain(..n);
    }
    Ok(out)
}

/// Several writes in a browser, in batches; one at a time on a 404.
#[cfg(target_arch = "wasm32")]
async fn write_many_web(state: &SyncState, token: &str, ops: &[WriteOp]) -> Result<Vec<WriteOutcome>, String> {
    let mut outcomes = vec![];
    for chunk in chunk_ops(ops, BATCH_BYTES) {
        let url = url_for(state, "writes");
        let (status, bytes) = http("POST", &url, token, None, Some(&batch_write_body(chunk))).await?;
        match status {
            404 => {
                for op in chunk {
                    let url = url_for(state, &format!("file/{}", encode_path(&op.path)));
                    let base = op.base.as_deref().unwrap_or("none");
                    let (status, body) = match &op.bytes {
                        Some(bytes) => http("PUT", &url, token, Some(base), Some(bytes)).await?,
                        None => http("DELETE", &url, token, Some(base), None).await?,
                    };
                    outcomes.push(parse_write(status, &body)?);
                }
            }
            401 => return Err("the server said the token isn't one of its devices".into()),
            200 => {
                let got = parse_batch_write(&bytes)?;
                if got.len() != chunk.len() {
                    return Err("the server sent the wrong number of write results".into());
                }
                outcomes.extend(got);
            }
            code => return Err(format!("the server answered {code} for its writes")),
        }
    }
    Ok(outcomes)
}

/// Applies one batch of fetched files in a browser, as `apply_pending` does
/// (true when the server moved on mid-fetch, as there).
#[cfg(target_arch = "wasm32")]
async fn apply_pending_web(
    folder: &Path,
    state: &mut SyncState,
    token: &str,
    pending: &mut Vec<Pending>,
    when: &str,
    out: &mut Outcome,
) -> Result<bool, String> {
    if pending.is_empty() {
        return Ok(false);
    }
    let paths: Vec<String> = pending.iter().map(|p| p.remote.path.clone()).collect();
    let fetched = fetch_many_web(state, token, &paths).await?;
    if fetched.len() != pending.len() {
        return Err("the server sent the wrong number of files".into());
    }
    let mut raced = false;
    for (item, bytes) in pending.drain(..).zip(fetched) {
        let want = item.remote.hash.as_deref().unwrap_or_default();
        let Some(bytes) = bytes else {
            raced = true;
            break;
        };
        if hash(&bytes) != want {
            raced = true;
            break;
        }
        let kept = keep_copy(folder, &item.remote.path, &item.local_bytes, &item.remote.hash, item.force, &state.device, when)?;
        write_local(folder, &item.remote.path, &bytes).map_err(|e| format!("couldn't write {}: {e}", item.remote.path))?;
        record(&mut state.base, &item.remote.path, &item.remote.hash);
        out.pulled += 1;
        if item.force || kept {
            out.conflicts.push(item.remote.path.clone());
        }
    }
    pending.clear();
    Ok(raced)
}

/// One sync in a browser: `sync_once`'s decisions, with each request awaited instead of
/// blocking a thread that isn't there.
#[cfg(target_arch = "wasm32")]
async fn sync_web(folder: &Path, mut state: SyncState, token: &str) -> Result<Outcome, String> {
    let when = now_stamp();
    let mut out = Outcome { pulled: 0, pushed: 0, conflicts: vec![], complete: true, state: state.clone() };
    let mut since = state.rev;
    let mut takes_folders = None;
    for _ in 0..4 {
        out.complete = true;
        let url = url_for(&state, &format!("changes?since={since}"));
        let extra: Vec<(&str, &str)> = if state.etag.is_empty() { vec![] } else { vec![("If-None-Match", state.etag.as_str())] };
        let was_etag = state.etag.clone();
        let (status, bytes, got_etag) = http_h("GET", &url, token, None, None, &extra).await?;
        let changes = match status {
            // A 304's rev is the `since` we polled with, the server's rev by SYNC.md.
            304 => Changes { rev: since, files: vec![], etag: if got_etag.is_empty() { was_etag } else { got_etag }, not_modified: true, chain: String::new(), since_chain: String::new() },
            200 => {
                let mut c = parse_changes(&bytes)?;
                c.etag = if !got_etag.is_empty() {
                    got_etag
                } else if c.chain.is_empty() {
                    format!("\"rev-{}\"", c.rev)
                } else {
                    format!("\"rev-{}-{}\"", c.rev, c.chain)
                };
                c
            }
            401 => return Err("the server said the token isn't one of its devices".into()),
            code => return Err(format!("the server answered {code} for its changes")),
        };
        if !changes.etag.is_empty() {
            state.etag = changes.etag.clone();
        }
        if restored(&state, since, &changes) {
            forget_history(&mut state);
            since = 0;
            save_state(folder, &state);
            continue;
        }
        if push_unverified(&state, since, &changes) {
            let url = url_for(&state, &format!("changes?since={}", state.pushed_rev));
            let (status, bytes) = http("GET", &url, token, None, None).await?;
            let probe = match status {
                200 => parse_changes(&bytes)?,
                _ => Changes { rev: state.pushed_rev, files: vec![], etag: String::new(), not_modified: true, chain: String::new(), since_chain: String::new() },
            };
            if probe.rev < state.pushed_rev || (!probe.since_chain.is_empty() && probe.since_chain != state.pushed_chain) {
                forget_history(&mut state);
                since = 0;
                save_state(folder, &state);
                continue;
            }
        }
        if state.pushed_rev > 0 && state.pushed_rev <= changes.rev {
            state.pushed_rev = 0;
            state.pushed_chain.clear();
        }
        let mut pending: Vec<Pending> = vec![];
        let mut raced = false;
        let round_base = state.base.clone();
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
                    match &remote.hash {
                        Some(_) => {
                            pending.push(Pending { remote: remote.clone(), local_bytes, force });
                            if pending.len() >= PULL_CHUNK && apply_pending_web(folder, &mut state, token, &mut pending, &when, &mut out).await? {
                                raced = true;
                                break;
                            }
                        }
                        None => {
                            let kept = keep_copy(folder, &remote.path, &local_bytes, &remote.hash, force, &state.device, &when)?;
                            delete_local(folder, &remote.path).map_err(|e| format!("couldn't delete {}: {e}", remote.path))?;
                            record(&mut state.base, &remote.path, &remote.hash);
                            out.pulled += 1;
                            if force || kept {
                                out.conflicts.push(remote.path.clone());
                            }
                        }
                    }
                }
            }
        }
        if !raced && apply_pending_web(folder, &mut state, token, &mut pending, &when, &mut out).await? {
            raced = true;
        }
        if raced {
            out.complete = false;
            state.base = round_base;
            save_state(folder, &state);
            continue;
        }
        state.rev = changes.rev;
        if !changes.chain.is_empty() {
            state.chain.clone_from(&changes.chain);
        }
        since = changes.rev;
        save_state(folder, &state);

        mark_folders(folder);
        let mut here = scan(folder);
        if here.keys().any(|p| is_mark(p) && !state.base.contains_key(p)) {
            if takes_folders.is_none() {
                let answer = http("GET", &format!("{}/api/server", state.server.trim_end_matches('/')), token, None, None).await;
                takes_folders = Some(answer.is_ok_and(|(status, bytes)| status == 200 && folders_in(&bytes)));
            }
            if takes_folders == Some(false) {
                here.retain(|p, _| !is_mark(p) || state.base.contains_key(p));
            }
        }
        let mut paths: Vec<String> = here.keys().chain(state.base.keys()).cloned().collect();
        paths.sort();
        paths.dedup();
        let mut ops: Vec<WriteOp> = vec![];
        let mut mines: Vec<Option<String>> = vec![];
        for path in &paths {
            let base = state.base.get(path).cloned();
            match decide_push(here.get(path).map(String::as_str), base.as_deref()) {
                None => {}
                Some(Push::Put) => {
                    let Some(bytes) = read_local(folder, path) else { continue };
                    mines.push(Some(hash(&bytes)));
                    ops.push(WriteOp { path: path.clone(), base, bytes: Some(bytes) });
                }
                Some(Push::Delete) => {
                    mines.push(None);
                    ops.push(WriteOp { path: path.clone(), base, bytes: None });
                }
            }
        }
        let mut stopped = false;
        let mut pushed = false;
        let outcomes = if ops.is_empty() { vec![] } else { write_many_web(&state, token, &ops).await? };
        for (index, outcome) in outcomes.into_iter().enumerate() {
            match outcome {
                WriteOutcome::Done { rev, chain, .. } => {
                    note_push(&mut state, rev, &chain);
                    match &mines[index] {
                        Some(h) => drop(state.base.insert(ops[index].path.clone(), h.clone())),
                        None => drop(state.base.remove(&ops[index].path)),
                    }
                    out.pushed += 1;
                    pushed = true;
                }
                WriteOutcome::Conflict { .. } => stopped = true,
            }
        }
        if pushed {
            save_state(folder, &state);
        }
        if stopped {
            out.complete = false;
            save_state(folder, &state);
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
    // Chains are newer than the rest of the answer: older servers omit
    // them, which reads as empty here and below.
    let chain_of = |key: &str| match value.get(key) {
        Some(serde_json::Value::String(s)) => Ok(s.to_ascii_lowercase()),
        None => Ok(String::new()),
        _ => Err(bad(key)),
    };
    Ok(Changes { rev, files, etag: String::new(), not_modified: false, chain: chain_of("chain")?, since_chain: chain_of("since_chain")? })
}

/// One entry of a batched read answer (SYNC.md): `body` None where the
/// entry's `hash` is also None means absent; hash with no body is logged
/// but missing on the server.
pub struct BatchFile {
    pub path: String,
    pub hash: Option<String>,
    pub body: Option<Vec<u8>>,
}

fn parse_batch_read(bytes: &[u8]) -> Result<Vec<BatchFile>, String> {
    use base64::Engine as _;
    let bad = |what: &str| format!("the server's files didn't read: {what}");
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| format!("the server's files didn't read: {e}"))?;
    let list = value.get("files").and_then(|v| v.as_array()).ok_or_else(|| bad("no files"))?;
    let mut files = vec![];
    for entry in list {
        let path = entry.get("path").and_then(|v| v.as_str()).ok_or_else(|| bad("a file with no path"))?;
        let hash = match entry.get("hash") {
            Some(serde_json::Value::String(h)) => Some(h.to_ascii_lowercase()),
            Some(serde_json::Value::Null) => None,
            _ => return Err(bad("a file with no hash")),
        };
        let body = match entry.get("body") {
            Some(serde_json::Value::String(s)) => Some(
                base64::engine::general_purpose::STANDARD
                    .decode(s)
                    .map_err(|_| bad("a file whose body isn't base64"))?,
            ),
            Some(serde_json::Value::Null) => None,
            _ => return Err(bad("a file with no body")),
        };
        files.push(BatchFile { path: path.to_owned(), hash, body });
    }
    Ok(files)
}

/// A batched write answer (SYNC.md): one outcome per op, in order.
fn parse_batch_write(bytes: &[u8]) -> Result<Vec<WriteOutcome>, String> {
    let bad = |what: &str| format!("the server's write results didn't read: {what}");
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| format!("the server's write results didn't read: {e}"))?;
    let list = value.get("results").and_then(|v| v.as_array()).ok_or_else(|| bad("no results"))?;
    let mut outcomes = vec![];
    for entry in list {
        let hash = match entry.get("hash") {
            Some(serde_json::Value::String(h)) => Some(h.to_ascii_lowercase()),
            Some(serde_json::Value::Null) => None,
            _ => return Err(bad("a result with no hash")),
        };
        let rev = entry.get("rev").and_then(|v| v.as_u64()).unwrap_or(0);
        let chain = match entry.get("chain") {
            Some(serde_json::Value::String(s)) => s.to_ascii_lowercase(),
            None => String::new(),
            _ => return Err(bad("a result with a bad chain")),
        };
        match entry.get("status").and_then(|v| v.as_str()) {
            Some("ok") => outcomes.push(WriteOutcome::Done { rev, hash, chain }),
            Some("conflict") => outcomes.push(WriteOutcome::Conflict { hash }),
            _ => return Err(bad("a result with no status")),
        }
    }
    Ok(outcomes)
}

/// The JSON body of a batched read: `{"paths":[…]}`.
fn batch_read_body(paths: &[String]) -> Vec<u8> {
    serde_json::json!({ "paths": paths }).to_string().into_bytes()
}

/// The JSON body of a batched write (SYNC.md).
fn batch_write_body(ops: &[WriteOp]) -> Vec<u8> {
    use base64::Engine as _;
    let ops: Vec<serde_json::Value> = ops
        .iter()
        .map(|op| {
            serde_json::json!({
                "path": op.path,
                "base": op.base,
                "body": op.bytes.as_ref().map(|b| base64::engine::general_purpose::STANDARD.encode(b)),
            })
        })
        .collect();
    serde_json::json!({ "ops": ops }).to_string().into_bytes()
}

fn parse_write(status: u16, bytes: &[u8]) -> Result<WriteOutcome, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).unwrap_or(serde_json::Value::Null);
    let hash = value.get("hash").and_then(|v| v.as_str()).map(str::to_owned);
    let rev = value.get("rev").and_then(|v| v.as_u64()).unwrap_or(0);
    let chain = value.get("chain").and_then(|v| v.as_str()).unwrap_or_default().to_ascii_lowercase();
    match status {
        200 => Ok(WriteOutcome::Done { rev, hash, chain }),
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

    fn send(&self, req: ureq::RequestBuilder<ureq::typestate::WithoutBody>) -> Result<(u16, Vec<u8>, String), String> {
        let resp = req.header("Authorization", format!("Bearer {}", self.token)).call().map_err(|e| format!("offline: {e}"))?;
        let status = resp.status().as_u16();
        let etag = resp.headers().get("etag").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
        let bytes = resp.into_body().read_to_vec().map_err(|e| format!("offline: {e}"))?;
        Ok((status, bytes, etag))
    }

    /// A POST with a JSON body, answered (status, bytes).
    fn post(&self, url: &str, body: &[u8]) -> Result<(u16, Vec<u8>), String> {
        let req = self
            .agent
            .post(url)
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/json");
        let resp = req.send(body).map_err(|e| format!("offline: {e}"))?;
        let status = resp.status().as_u16();
        let bytes = resp.into_body().read_to_vec().map_err(|e| format!("offline: {e}"))?;
        Ok((status, bytes))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Server for UreqServer {
    fn takes_folders(&self) -> bool {
        self.send(self.agent.get(&format!("{}/api/server", self.base))).is_ok_and(|(status, bytes, _)| status == 200 && folders_in(&bytes))
    }

    fn changes(&self, vault: &str, since: u64, etag: &str) -> Result<Changes, String> {
        let mut req = self.agent.get(&self.url(vault, &format!("changes?since={since}")));
        if !etag.is_empty() {
            req = req.header("If-None-Match", etag);
        }
        let (status, bytes, got_etag) = self.send(req)?;
        match status {
            200 => {
                let mut changes = parse_changes(&bytes)?;
                changes.etag = got_etag;
                Ok(changes)
            }
            304 => Ok(Changes { rev: since, files: vec![], etag: etag.to_owned(), not_modified: true, chain: String::new(), since_chain: String::new() }),
            401 => Err("the server said the token isn't one of its devices".into()),
            code => Err(format!("the server answered {code} for its changes")),
        }
    }

    fn fetch(&self, vault: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
        let (status, bytes, _) = self.send(self.agent.get(&self.url(vault, &format!("file/{}", encode_path(path)))))?;
        match status {
            200 => Ok(Some(bytes)),
            404 => Ok(None),
            401 => Err("the server said the token isn't one of its devices".into()),
            code => Err(format!("the server answered {code} for {path}")),
        }
    }

    fn fetch_many(&self, vault: &str, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>, String> {
        let mut out: Vec<Option<Vec<u8>>> = vec![None; paths.len()];
        let mut remaining: Vec<usize> = (0..paths.len()).collect();
        while !remaining.is_empty() {
            let ask: Vec<String> = remaining.iter().map(|&i| paths[i].clone()).collect();
            let (status, bytes) = self.post(&self.url(vault, "files"), &batch_read_body(&ask))?;
            match status {
                404 => {
                    // An older server, with no batch endpoint: one at a time.
                    for &i in &remaining {
                        out[i] = self.fetch(vault, &paths[i])?;
                    }
                    break;
                }
                401 => return Err("the server said the token isn't one of its devices".into()),
                200 => {}
                code => return Err(format!("the server answered {code} for its files")),
            }
            let got = parse_batch_read(&bytes)?;
            if got.is_empty() {
                // The first file alone is over the server's cap: fetch it singly.
                let i = remaining[0];
                out[i] = self.fetch(vault, &paths[i])?;
                remaining.remove(0);
                continue;
            }
            if got.len() > remaining.len()
                || got.iter().zip(&remaining).any(|(f, &i)| f.path != paths[i])
            {
                return Err("the server sent files that weren't asked, or out of order".into());
            }
            let n = got.len();
            for (f, &i) in got.into_iter().zip(&remaining) {
                out[i] = f.body;
            }
            remaining.drain(..n);
        }
        Ok(out)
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
        let (status, body, _) = self.send(req)?;
        parse_write(status, &body)
    }

    fn write_many(&self, vault: &str, ops: &[WriteOp]) -> Result<Vec<WriteOutcome>, String> {
        let mut outcomes = vec![];
        for chunk in chunk_ops(ops, BATCH_BYTES) {
            let (status, bytes) = self.post(&self.url(vault, "writes"), &batch_write_body(chunk))?;
            match status {
                404 => {
                    // An older server: write them one at a time.
                    for op in chunk {
                        outcomes.push(match &op.bytes {
                            Some(bytes) => self.put(vault, &op.path, bytes, op.base.as_deref())?,
                            None => self.erase(vault, &op.path, op.base.as_deref())?,
                        });
                    }
                }
                401 => return Err("the server said the token isn't one of its devices".into()),
                200 => {
                    let got = parse_batch_write(&bytes)?;
                    if got.len() != chunk.len() {
                        return Err("the server sent the wrong number of write results".into());
                    }
                    outcomes.extend(got);
                }
                code => return Err(format!("the server answered {code} for its writes")),
            }
        }
        Ok(outcomes)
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
        for path in ["2026-12-07.whorl", "Notes/Bread.whorl", "Notes/Food/Soup.whorl", "Attachments/2026-12-09-143210.png", "Attachments/a/b.gif", ".whorl-lock", "Notes/Food/.folder", "Deleted/Food/.folder"] {
            assert!(is_syncable(path), "{path}");
        }
        for path in [".history/2026-12-07.whorl/x.whorl", ".whorl-sync", ".sync/log", "Notes/Bread.whorl.part", "Attachments/x.png.tmp", "README.md", "../evil.whorl", ".hidden/Notes/x.whorl", "", ".folder", ".history/Notes/.folder", "Notes/.folder/x.whorl", "Notes//.folder"] {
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
        state.chain = "abc123".into();
        state.pushed_rev = 9;
        state.pushed_chain = "def456".into();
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
        put(&folder, "Notes/Kitchen/.folder", "");
        put(&folder, ".history/2026-12-07.whorl/2026-12-07 14.03.22.whorl", "Old.\n");
        put(&folder, "Notes/Bread.whorl.part", "half");
        put(&folder, ".whorl-sync", "rev\t0\n");
        put(&folder, "README.md", "no\n");
        let found = scan(&folder);
        assert_eq!(
            found.keys().cloned().collect::<Vec<_>>(),
            ["2026-12-07.whorl", "Attachments/cat.png", "Notes/Bread.whorl", "Notes/Kitchen/.folder"]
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
        chains: Vec<String>,
        /// Move this onto the server the first time a put is tried, to force a 409.
        hijack: Option<(String, Vec<u8>)>,
    }

    impl FakeInner {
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
            self.log.push(RemoteFile { path: path.into(), hash: Some(hash(bytes)), rev: self.rev });
            self.append_chain(path, Some(&hash(bytes)));
            self.files.insert(path.into(), bytes.to_vec());
        }

        fn current(&self, path: &str) -> Option<String> {
            self.files.get(path).map(|b| hash(b))
        }
    }

    impl Fake {
        fn new() -> Fake {
            Fake { inner: std::sync::Mutex::new(FakeInner { files: BTreeMap::new(), log: vec![], rev: 0, chains: vec![hash(b"")], hijack: None }) }
        }

        fn seed(&self, path: &str, text: &str) {
            self.inner.lock().unwrap().seed(path, text.as_bytes());
        }

        fn seed_gone(&self, path: &str) {
            let mut inner = self.inner.lock().unwrap();
            inner.rev += 1;
            let rev = inner.rev;
            inner.log.push(RemoteFile { path: path.into(), hash: None, rev });
            inner.append_chain(path, None);
            inner.files.remove(path);
        }

        fn chain_at(&self, rev: u64) -> String {
            self.inner.lock().unwrap().chain_at(rev)
        }

        fn reset(&self) {
            let mut inner = self.inner.lock().unwrap();
            inner.files.clear();
            inner.log.clear();
            inner.rev = 0;
            inner.chains = vec![hash(b"")];
        }

        fn files(&self) -> BTreeMap<String, Vec<u8>> {
            self.inner.lock().unwrap().files.clone()
        }

        fn rev(&self) -> u64 {
            self.inner.lock().unwrap().rev
        }
    }

    impl Server for Fake {
        fn changes(&self, _vault: &str, since: u64, etag: &str) -> Result<Changes, String> {
            let inner = self.inner.lock().unwrap();
            let mine = format!("\"rev-{}-{}\"", inner.rev, inner.chain_at(inner.rev));
            if since == inner.rev && etag == mine {
                return Ok(Changes { rev: since, files: vec![], etag: mine, not_modified: true, chain: inner.chain_at(since), since_chain: inner.chain_at(since) });
            }
            let mut latest: BTreeMap<String, RemoteFile> = BTreeMap::new();
            for entry in &inner.log {
                if entry.rev > since {
                    latest.insert(entry.path.clone(), entry.clone());
                }
            }
            let mut files: Vec<_> = latest.into_values().collect();
            files.sort_by_key(|f| f.rev);
            Ok(Changes { rev: inner.rev, files, etag: mine, not_modified: false, chain: inner.chain_at(inner.rev), since_chain: inner.chain_at(since) })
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
                return Ok(WriteOutcome::Done { rev: inner.rev, hash: current, chain: inner.chain_at(inner.rev) });
            }
            inner.seed(path, bytes);
            Ok(WriteOutcome::Done { rev: inner.rev, hash: Some(hash(bytes)), chain: inner.chain_at(inner.rev) })
        }

        fn erase(&self, _vault: &str, path: &str, base: Option<&str>) -> Result<WriteOutcome, String> {
            let mut inner = self.inner.lock().unwrap();
            let current = inner.current(path);
            if current.as_deref() != base {
                return Ok(WriteOutcome::Conflict { hash: current });
            }
            if current.is_none() {
                return Ok(WriteOutcome::Done { rev: inner.rev, hash: None, chain: inner.chain_at(inner.rev) });
            }
            inner.rev += 1;
            let rev = inner.rev;
            inner.log.push(RemoteFile { path: path.into(), hash: None, rev });
            inner.append_chain(path, None);
            inner.files.remove(path);
            Ok(WriteOutcome::Done { rev: inner.rev, hash: None, chain: inner.chain_at(inner.rev) })
        }
    }

    /// Edits a local file the first time it's fetched, as the app saving while a sync runs.
    struct EditOnFetch {
        server: Fake,
        folder: PathBuf,
        edited: std::cell::Cell<bool>,
    }

    impl Server for EditOnFetch {
        fn changes(&self, vault: &str, since: u64, etag: &str) -> Result<Changes, String> {
            self.server.changes(vault, since, etag)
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
        fn changes(&self, vault: &str, since: u64, etag: &str) -> Result<Changes, String> {
            let mut other = state_for(&self.folder);
            other.server = "http://new.test".into();
            other.vault = "Other".into();
            other.save(&self.folder).unwrap();
            self.server.changes(vault, since, etag)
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
    fn a_folder_deleted_elsewhere_goes_here_too() {
        let folder = temp("folder-gone");
        let server = Fake::new();
        server.seed("Notes/Kitchen/Cake.whorl", "# Cake\n");
        server.seed("Notes/Kitchen/Tins/Big.whorl", "# Big\n");
        server.seed("Notes/Garden/Roses.whorl", "# Roses\n");
        let mut state = state_for(&folder);
        sync_once(&folder, &mut state, &server).unwrap();
        // Kept here: an empty folder someone made, and one whose files aren't all going.
        crate::vfs::create_dir_all(folder.join("Notes/Empty")).unwrap();
        put(&folder, "Notes/Garden/Tulips.whorl", "# Tulips\n");
        // Deleted on another device, which moved it into Deleted.
        server.seed_gone("Notes/Kitchen/Cake.whorl");
        server.seed_gone("Notes/Kitchen/Tins/Big.whorl");
        server.seed_gone("Notes/Garden/Roses.whorl");
        server.seed_gone("Notes/Kitchen/.folder");
        server.seed_gone("Notes/Kitchen/Tins/.folder");
        server.seed("Deleted/Kitchen/Cake.whorl", "# Cake\n");
        sync_once(&folder, &mut state, &server).unwrap();
        assert!(!folder.join("Notes/Kitchen").exists());
        assert!(folder.join("Deleted/Kitchen/Cake.whorl").exists());
        assert!(folder.join("Notes/Garden/Tulips.whorl").exists() && folder.join("Notes/Empty").is_dir());
        // Emptied, Notes itself stays.
        server.seed_gone("Notes/Garden/Tulips.whorl");
        server.seed_gone("Notes/Garden/.folder");
        sync_once(&folder, &mut state, &server).unwrap();
        assert!(!folder.join("Notes/Garden").exists() && folder.join("Notes").is_dir());
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn empty_folders_sync_by_their_markers() {
        let (here, there) = (temp("marks-here"), temp("marks-there"));
        let server = Fake::new();
        let (mut mine, mut theirs) = (state_for(&here), state_for(&there));
        crate::vfs::create_dir_all(here.join("Notes/Empty/Inner")).unwrap();
        sync_once(&here, &mut mine, &server).unwrap();
        assert!(server.files().contains_key("Notes/Empty/Inner/.folder"));
        sync_once(&there, &mut theirs, &server).unwrap();
        assert!(there.join("Notes/Empty/Inner").is_dir());
        // Deleted here (moved to Deleted, markers and all): gone there too.
        crate::vfs::create_dir_all(here.join("Deleted")).unwrap();
        crate::vfs::rename(here.join("Notes/Empty"), here.join("Deleted/Empty")).unwrap();
        sync_once(&here, &mut mine, &server).unwrap();
        sync_once(&there, &mut theirs, &server).unwrap();
        assert!(!there.join("Notes/Empty").exists() && there.join("Deleted/Empty/Inner/.folder").exists());

        // A server from before markers never gets one, and nothing else stops.
        let old = OldServer(Fake::new());
        let folder = temp("marks-old");
        let mut state = state_for(&folder);
        put(&folder, "Notes/Kept/Bread.whorl", "# Bread\n");
        sync_once(&folder, &mut state, &old).unwrap();
        assert_eq!(old.0.files().keys().collect::<Vec<_>>(), ["Notes/Kept/Bread.whorl"]);
        for f in [here, there, folder] {
            crate::vfs::remove_dir_all(f).unwrap();
        }
    }

    /// A server that refuses `.folder` markers, as one from before them does.
    struct OldServer(Fake);

    impl Server for OldServer {
        fn takes_folders(&self) -> bool {
            false
        }
        fn changes(&self, vault: &str, since: u64, etag: &str) -> Result<Changes, String> {
            self.0.changes(vault, since, etag)
        }
        fn fetch(&self, vault: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
            self.0.fetch(vault, path)
        }
        fn put(&self, vault: &str, path: &str, bytes: &[u8], base: Option<&str>) -> Result<WriteOutcome, String> {
            assert!(!is_mark(path));
            self.0.put(vault, path, bytes, base)
        }
        fn erase(&self, vault: &str, path: &str, base: Option<&str>) -> Result<WriteOutcome, String> {
            self.0.erase(vault, path, base)
        }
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

    // Only Unix lets a file name hold a backslash; on Windows it's the separator.
    #[cfg(unix)]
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
        server.reset();
        server.seed("Notes/A.whorl", "# A\n\nReset.\n");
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
    fn a_server_restored_and_climbed_back_to_our_rev_starts_again() {
        let folder = temp("restore-climbed");
        put(&folder, "Notes/A.whorl", "# A\n\nOne.\n");
        put(&folder, "Notes/B.whorl", "# B\n\nOne.\n");
        let server = Fake::new();
        server.seed("Notes/A.whorl", "# A\n\nOne.\n");
        server.seed("Notes/B.whorl", "# B\n\nOne.\n");
        let mut state = state_for(&folder);
        sync_once(&folder, &mut state, &server).unwrap();
        assert_eq!(state.rev, 2);
        // Restored from an older backup, then built back to rev 2 with a
        // different history: the rev no longer says anything went backwards,
        // but the chain at our rev is a different one.
        server.reset();
        server.seed("Notes/A.whorl", "# A\n\nReset.\n");
        server.seed("Notes/C.whorl", "# C\n\nNew.\n");
        let out = sync_once(&folder, &mut state, &server).unwrap();
        assert!(out.complete, "{out:?}");
        assert_eq!(crate::vfs::read_to_string(folder.join("Notes/A.whorl")).unwrap(), "# A\n\nReset.\n");
        // A first sync again: the old A is kept as a copy, B goes back up.
        assert!(server.files().values().any(|b| b.starts_with(b"# A (conflict")));
        assert_eq!(server.files()["Notes/B.whorl"], b"# B\n\nOne.\n");
        assert_eq!(state.rev, server.rev());
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_push_proof_catches_a_server_restored_to_zero_under_us() {
        let folder = temp("push-proof");
        put(&folder, "Notes/A.whorl", "# A\n\nMine.\n");
        let server = Fake::new();
        let mut state = state_for(&folder);
        sync_once(&folder, &mut state, &server).unwrap();
        // As if the push landed (rev 1) but the confirming pull never did:
        // saved rev 0, a base claiming the file is up, and the push proof.
        state.rev = 0;
        state.chain = hash(b"");
        state.etag.clear();
        state.pushed_rev = 1;
        state.pushed_chain = server.chain_at(1);
        // The server is restored to rev 0, where the file isn't.
        server.reset();
        let out = sync_once(&folder, &mut state, &server).unwrap();
        assert!(out.complete, "{out:?}");
        assert_eq!(server.files()["Notes/A.whorl"], b"# A\n\nMine.\n");
        assert_eq!(state.base["Notes/A.whorl"], hash(b"# A\n\nMine.\n"));
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_push_proof_catches_a_server_restored_and_rebuilt_past_it() {
        let folder = temp("push-proof-rebuilt");
        put(&folder, "Notes/A.whorl", "# A\n\nMine.\n");
        let server = Fake::new();
        let mut state = state_for(&folder);
        sync_once(&folder, &mut state, &server).unwrap();
        state.rev = 0;
        state.chain = hash(b"");
        state.etag.clear();
        state.pushed_rev = 1;
        state.pushed_chain = server.chain_at(1);
        // Restored to 0 and rebuilt past rev 1 with other files: only asking
        // for the chain at rev 1 shows our push never landed there.
        server.reset();
        server.seed("Notes/X.whorl", "# X\n\nTheirs.\n");
        server.seed("Notes/Y.whorl", "# Y\n\nTheirs.\n");
        let out = sync_once(&folder, &mut state, &server).unwrap();
        assert!(out.complete, "{out:?}");
        assert_eq!(server.files()["Notes/A.whorl"], b"# A\n\nMine.\n");
        assert_eq!(state.base["Notes/A.whorl"], hash(b"# A\n\nMine.\n"));
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    /// Pushes a newer version of the first fetched file the first time one is
    /// fetched, as another device syncing between `changes` and the fetch.
    struct PushOnFetch {
        server: Fake,
        fired: std::cell::Cell<bool>,
    }

    impl Server for PushOnFetch {
        fn changes(&self, vault: &str, since: u64, etag: &str) -> Result<Changes, String> {
            self.server.changes(vault, since, etag)
        }
        fn fetch(&self, vault: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
            self.server.fetch(vault, path)
        }
        fn fetch_many(&self, vault: &str, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>, String> {
            if self.fired.take() {
                self.server.seed(&paths[0], "# Bread\n\nNewer.\n");
            }
            self.server.fetch_many(vault, paths)
        }
        fn put(&self, vault: &str, path: &str, bytes: &[u8], base: Option<&str>) -> Result<WriteOutcome, String> {
            self.server.put(vault, path, bytes, base)
        }
        fn erase(&self, vault: &str, path: &str, base: Option<&str>) -> Result<WriteOutcome, String> {
            self.server.erase(vault, path, base)
        }
    }

    #[test]
    fn a_fetch_raced_by_a_push_pulls_again_instead_of_failing() {
        let folder = temp("fetch-race");
        put(&folder, "Notes/Bread.whorl", "# Bread\n\nOne.\n");
        let inner = Fake::new();
        inner.seed("Notes/Bread.whorl", "# Bread\n\nOne.\n");
        let server = PushOnFetch { server: inner, fired: std::cell::Cell::new(false) };
        let mut state = state_for(&folder);
        sync_once(&folder, &mut state, &server).unwrap();
        server.server.seed("Notes/Bread.whorl", "# Bread\n\nTwo.\n");
        server.fired.set(true);
        let out = sync_once(&folder, &mut state, &server).unwrap();
        assert!(out.complete, "{out:?}");
        assert_eq!(crate::vfs::read_to_string(folder.join("Notes/Bread.whorl")).unwrap(), "# Bread\n\nNewer.\n");
        assert!(out.conflicts.is_empty(), "{out:?}");
        assert_eq!(state.rev, server.server.rev());
        crate::vfs::remove_dir_all(folder).unwrap();
    }

    /// Deletes the first fetched file on the server the first time one is
    /// fetched, as another device deleting between `changes` and the fetch.
    struct DeleteOnFetch {
        server: Fake,
        fired: std::cell::Cell<bool>,
    }

    impl Server for DeleteOnFetch {
        fn changes(&self, vault: &str, since: u64, etag: &str) -> Result<Changes, String> {
            self.server.changes(vault, since, etag)
        }
        fn fetch(&self, vault: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
            self.server.fetch(vault, path)
        }
        fn fetch_many(&self, vault: &str, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>, String> {
            if self.fired.take() {
                self.server.seed_gone(&paths[0]);
            }
            self.server.fetch_many(vault, paths)
        }
        fn put(&self, vault: &str, path: &str, bytes: &[u8], base: Option<&str>) -> Result<WriteOutcome, String> {
            self.server.put(vault, path, bytes, base)
        }
        fn erase(&self, vault: &str, path: &str, base: Option<&str>) -> Result<WriteOutcome, String> {
            self.server.erase(vault, path, base)
        }
    }

    #[test]
    fn a_fetch_raced_by_a_delete_pulls_again_instead_of_failing() {
        let folder = temp("fetch-race-delete");
        put(&folder, "Notes/Bread.whorl", "# Bread\n\nOne.\n");
        let inner = Fake::new();
        inner.seed("Notes/Bread.whorl", "# Bread\n\nOne.\n");
        let server = DeleteOnFetch { server: inner, fired: std::cell::Cell::new(false) };
        let mut state = state_for(&folder);
        sync_once(&folder, &mut state, &server).unwrap();
        server.server.seed("Notes/Bread.whorl", "# Bread\n\nTwo.\n");
        server.fired.set(true);
        let out = sync_once(&folder, &mut state, &server).unwrap();
        assert!(out.complete, "{out:?}");
        // The raced round left the file alone; the next pull applied the delete.
        assert!(!folder.join("Notes/Bread.whorl").exists());
        assert_eq!(state.rev, server.server.rev());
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
    #[test]
    fn write_ops_chunk_by_bytes() {
        let op = |n| WriteOp { path: "Notes/A.whorl".into(), base: None, bytes: Some(vec![0u8; n]) };
        let del = WriteOp { path: "Notes/B.whorl".into(), base: Some("x".into()), bytes: None };
        let ops = vec![op(6), op(6), op(6), del, op(100), op(1)];
        let chunks = chunk_ops(&ops, 12);
        let sizes: Vec<Vec<usize>> = chunks.iter().map(|c| c.iter().map(|o| o.bytes.as_ref().map_or(0, Vec::len)).collect()).collect();
        assert_eq!(sizes, vec![vec![6, 6], vec![6, 0], vec![100], vec![1]]);
        assert!(chunk_ops(&[], 12).is_empty());
    }

    #[test]
    fn server_answers_read_back() {
        let info = parse_server_info(br#"{"version":"0.9.2","updating":false,"latest":null,"error":null}"#).unwrap();
        assert_eq!(info, ServerInfo { version: "0.9.2".into(), updating: false, latest: None, error: None });
        let info = parse_server_info(br#"{"version":"0.9.2","updating":true,"latest":"0.10.0","error":"boom"}"#).unwrap();
        assert_eq!(info.latest.as_deref(), Some("0.10.0"));
        assert_eq!(info.error.as_deref(), Some("boom"));
        assert!(parse_server_info(br#"{"updating":false}"#).is_err());
        assert!(parse_server_info(br#"not json"#).is_err());
        assert_eq!(info_answer(404, b""), Ok(ServerOutcome::TooOld));

        assert_eq!(update_answer(200, br#"{"status":"current","version":"0.9.2"}"#), Ok(ServerOutcome::Current("0.9.2".into())));
        assert_eq!(
            update_answer(202, br#"{"status":"updating","version":"0.9.2","latest":"0.10.0","error":null}"#),
            Ok(ServerOutcome::Info(ServerInfo { version: "0.9.2".into(), updating: true, latest: Some("0.10.0".into()), error: None }))
        );
        assert_eq!(update_answer(404, b""), Ok(ServerOutcome::TooOld));
        assert!(update_answer(401, b"").unwrap_err().contains("token"));
        assert_eq!(update_answer(502, br#"{"status":"failed","error":"couldn't fetch"}"#).unwrap_err(), "couldn't fetch");
        assert!(update_answer(500, b"").unwrap_err().contains("500"));
    }

    #[test]
    fn polling_an_update_settles_on_the_new_version_or_the_servers_word() {
        let look = |version: &str, updating: bool, error: Option<&str>| {
            Ok(ServerOutcome::Info(ServerInfo { version: version.into(), updating, latest: Some("0.10.0".into()), error: error.map(str::to_owned) }))
        };
        assert_eq!(settled("0.9.2", look("0.10.0", false, None)), Some(Ok(ServerOutcome::Updated("0.10.0".into()))));
        assert_eq!(settled("0.9.2", look("0.9.2", true, None)), None);
        // Away while it restarts (a tunnel's 502 too): keep waiting.
        assert_eq!(settled("0.9.2", Err("offline: refused".into())), None);
        assert_eq!(settled("0.9.2", look("0.9.2", false, Some("couldn't unpack"))), Some(Err("couldn't unpack".into())));
        assert!(matches!(settled("0.9.2", look("0.9.2", false, None)), Some(Err(_))));
    }

    #[test]
    fn batch_answers_read_back() {
        use base64::Engine as _;
        let body = base64::engine::general_purpose::STANDARD.encode(b"# Bread\n");
        let text = format!(r#"{{"files":[{{"path":"Notes/Bread.whorl","hash":"ABC","body":"{body}"}},{{"path":"Notes/Gone.whorl","hash":null,"body":null}}]}}"#);
        let files = parse_batch_read(text.as_bytes()).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].hash.as_deref(), Some("abc"));
        assert_eq!(files[0].body.as_deref(), Some(b"# Bread\n".as_slice()));
        assert_eq!(files[1].body, None);
        assert!(parse_batch_read(br#"{"files":[{"path":"x"}]}"#).is_err());
        assert!(parse_batch_read(br#"{"files":[{"path":"x","hash":null,"body":"!!"}]}"#).is_err());

        let outcomes = parse_batch_write(br#"{"rev":9,"results":[{"path":"a","status":"ok","rev":8,"hash":"h"},{"path":"b","status":"conflict","hash":null}]}"#).unwrap();
        assert_eq!(outcomes, vec![WriteOutcome::Done { rev: 8, hash: Some("h".into()), chain: String::new() }, WriteOutcome::Conflict { hash: None }]);
        assert!(parse_batch_write(br#"{"results":[{"path":"a","status":"weird"}]}"#).is_err());
    }

    /// Counts round trips at the trait: batched calls must come in ones.
    struct Counting {
        inner: Fake,
        fetches: std::cell::Cell<usize>,
        fetch_batches: std::cell::Cell<usize>,
        puts: std::cell::Cell<usize>,
        write_batches: std::cell::Cell<usize>,
    }

    impl Server for Counting {
        fn changes(&self, vault: &str, since: u64, etag: &str) -> Result<Changes, String> {
            self.inner.changes(vault, since, etag)
        }
        fn fetch(&self, vault: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
            self.fetches.set(self.fetches.get() + 1);
            self.inner.fetch(vault, path)
        }
        fn put(&self, vault: &str, path: &str, bytes: &[u8], base: Option<&str>) -> Result<WriteOutcome, String> {
            self.puts.set(self.puts.get() + 1);
            self.inner.put(vault, path, bytes, base)
        }
        fn erase(&self, vault: &str, path: &str, base: Option<&str>) -> Result<WriteOutcome, String> {
            self.inner.erase(vault, path, base)
        }
        fn fetch_many(&self, vault: &str, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>, String> {
            self.fetch_batches.set(self.fetch_batches.get() + 1);
            paths.iter().map(|p| self.inner.fetch(vault, p)).collect()
        }
        fn write_many(&self, vault: &str, ops: &[WriteOp]) -> Result<Vec<WriteOutcome>, String> {
            self.write_batches.set(self.write_batches.get() + 1);
            <Fake as Server>::write_many(&self.inner, vault, ops)
        }
    }

    #[test]
    fn a_sync_fetches_and_writes_in_batches_then_polls_quietly() {
        let folder = temp("batch");
        put(&folder, "Notes/Mine1.whorl", "# One\n\nMine.\n");
        put(&folder, "Notes/Mine2.whorl", "# Two\n\nMine.\n");
        let inner = Fake::new();
        inner.seed("Notes/Theirs1.whorl", "# T1\n\nTheirs.\n");
        inner.seed("Notes/Theirs2.whorl", "# T2\n\nTheirs.\n");
        inner.seed("Notes/Theirs3.whorl", "# T3\n\nTheirs.\n");
        let server = Counting { inner, fetches: 0.into(), fetch_batches: 0.into(), puts: 0.into(), write_batches: 0.into() };
        let mut state = state_for(&folder);
        let out = sync_once(&folder, &mut state, &server).unwrap();
        assert!(out.complete, "{out:?}");
        assert_eq!((out.pulled, out.pushed), (3, 2));
        // Three files down in one batch, two up in one batch: no singles.
        assert_eq!(server.fetch_batches.get(), 1);
        assert_eq!(server.fetches.get(), 0);
        assert_eq!(server.write_batches.get(), 1);
        assert_eq!(server.puts.get(), 0);
        assert_eq!(state.etag, format!("\"rev-{}-{}\"", server.inner.rev(), server.inner.chain_at(server.inner.rev())));
        assert_eq!(SyncState::load(&folder).etag, state.etag);
        // An idle sync polls with that ETag and moves nothing.
        let again = sync_once(&folder, &mut state, &server).unwrap();
        assert_eq!((again.pulled, again.pushed), (0, 0));
        assert_eq!(server.fetch_batches.get(), 1);
        crate::vfs::remove_dir_all(folder).unwrap();
    }
}
