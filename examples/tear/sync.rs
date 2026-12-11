//! Tear model test for sync: several devices, each a real vault folder synced by the real
//! `sync_once`, against one server that keeps SYNC.md's rules in memory. Tear picks what
//! happens: saves and deletes on any device, syncs, an edit or another device's whole sync
//! landing *during* a sync (between two of its server calls), the network dropping mid-sync,
//! a device losing its sync state, and the server being restored from an older backup.
//!
//! What must hold (facts the real code shows, no second implementation of sync):
//! - `no-loss`: every version someone saved and didn't themselves replace or delete is still
//!   somewhere: on a device (its own file or a conflict copy) or on the server.
//! - after a finished sync nothing else touched: the disk, the saved base and the server agree
//!   (`base-is-disk`, `base-is-server`), and `.whorl-sync` reads back as the state (`state-saved`).
//! - `settles`: with nobody editing, syncing every device in turn comes to rest with every
//!   device holding exactly the server's files.
//!
//! Running it: see main.rs. `--plant-bug` turns on `blind-put`, which `no-loss` must catch.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Sent, Test, TestInfo, World, g};

use whorl::sync::{Changes, STATE_FILE, Server, SyncState, WriteOp, WriteOutcome, delete_local, hash, is_syncable, read_local, scan, sync_once, write_local};

/// The planted bug: the server takes a write whatever base it was sent, so a stale device
/// overwrites a newer version instead of being told to pull first.
const BUG: &str = "blind-put";

const DEVICES: usize = 3;
/// Names as people give them, one with characters a file name can't have.
const DEVICE_NAMES: [&str; DEVICES] = ["Phone", "Desk/Top: 2", "Laptop"];
/// A few paths, so devices collide on them often: a day, a note, a note in a folder, a picture.
const PATHS: [&str; 4] = ["2026-12-07.whorl", "Notes/Bread.whorl", "Notes/Baking/Rye.whorl", "Attachments/loaf.png"];
const VAULT: &str = "Journal";

// ---- the server: SYNC.md's rules, in memory ----

#[derive(Clone, Debug)]
struct ServerState {
    files: BTreeMap<String, Vec<u8>>,
    log: Vec<(u64, String, Option<String>)>,
    rev: u64,
    /// Hash chain over the log (SYNC.md): chains[r] is the chain at rev r.
    chains: Vec<String>,
}

impl ServerState {
    fn new() -> ServerState {
        ServerState { files: BTreeMap::new(), log: vec![], rev: 0, chains: vec![hash(b"")] }
    }

    fn current(&self, path: &str) -> Option<String> {
        self.files.get(path).map(|b| hash(b))
    }

    fn chain_at(&self, rev: u64) -> String {
        self.chains.get(rev as usize).cloned().unwrap_or_else(|| self.chains.last().cloned().unwrap_or_else(|| hash(b"")))
    }

    fn changes(&self, since: u64, etag: &str) -> Changes {
        let mine = format!("\"rev-{}-{}\"", self.rev, self.chain_at(self.rev));
        if since == self.rev && etag == mine {
            return Changes { rev: since, files: vec![], etag: mine, not_modified: true, chain: self.chain_at(since), since_chain: self.chain_at(since) };
        }
        let mut latest: BTreeMap<&str, (u64, &Option<String>)> = BTreeMap::new();
        for (rev, path, hash) in &self.log {
            if *rev > since {
                latest.insert(path, (*rev, hash));
            }
        }
        let files = latest
            .into_iter()
            .map(|(path, (rev, hash))| whorl::sync::RemoteFile { path: path.to_owned(), hash: hash.clone(), rev })
            .collect();
        Changes { rev: self.rev, files, etag: mine, not_modified: false, chain: self.chain_at(self.rev), since_chain: self.chain_at(since) }
    }

    fn write(&mut self, path: &str, bytes: Option<&[u8]>, base: Option<&str>, blind: bool) -> WriteOutcome {
        let current = self.current(path);
        if current.as_deref() != base && !blind {
            return WriteOutcome::Conflict { hash: current };
        }
        let new = bytes.map(hash);
        if new == current {
            return WriteOutcome::Done { rev: self.rev, hash: current, chain: self.chain_at(self.rev) };
        }
        self.rev += 1;
        let prev = self.chain_at(self.rev - 1);
        let chain = hash(format!("{prev}\n{}\n{path}\n{}", self.rev, new.as_deref().unwrap_or("")).as_bytes());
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
        self.log.push((self.rev, path.to_owned(), new.clone()));
        match bytes {
            Some(b) => drop(self.files.insert(path.to_owned(), b.to_vec())),
            None => drop(self.files.remove(path)),
        }
        WriteOutcome::Done { rev: self.rev, hash: new, chain: self.chain_at(self.rev) }
    }
}

// ---- the app: devices and the server ----

struct Device {
    folder: PathBuf,
    state: SyncState,
}

pub struct Vaults {
    root: PathBuf,
    devices: Vec<Mutex<Device>>,
    server: Mutex<ServerState>,
    /// The server as it was at each rev, for restoring an older backup.
    history: Mutex<Vec<ServerState>>,
    next_token: AtomicU64,
    blind_put: bool,
}

static TRIAL: AtomicU64 = AtomicU64::new(0);

impl Vaults {
    fn open(blind_put: bool) -> std::io::Result<Vaults> {
        let root = std::env::temp_dir()
            .join("whorl-tear-sync")
            .join(format!("{}-{}", std::process::id(), TRIAL.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&root);
        let mut devices = vec![];
        for (i, name) in DEVICE_NAMES.iter().enumerate() {
            let folder = root.join(format!("device{i}")).join(VAULT);
            std::fs::create_dir_all(folder.join("Notes"))?;
            devices.push(Mutex::new(Device { state: fresh_state(name), folder }));
        }
        Ok(Vaults {
            root,
            devices,
            server: Mutex::new(ServerState::new()),
            history: Mutex::new(vec![ServerState::new()]),
            next_token: AtomicU64::new(1),
            blind_put,
        })
    }

    fn token(&self) -> u64 {
        self.next_token.fetch_add(1, Ordering::Relaxed)
    }

    fn remember(&self) {
        let now = self.server.lock().unwrap().clone();
        let mut history = self.history.lock().unwrap();
        while history.len() as u64 <= now.rev {
            history.push(now.clone());
        }
    }

    /// Every token on any device's synced files or on the server.
    fn tokens_anywhere(&self) -> BTreeSet<u64> {
        let mut found = BTreeSet::new();
        for device in &self.devices {
            let device = device.lock().unwrap();
            for path in scan(&device.folder).keys() {
                found.extend(tokens_in(&read_local(&device.folder, path).unwrap_or_default()));
            }
        }
        for bytes in self.server.lock().unwrap().files.values() {
            found.extend(tokens_in(bytes));
        }
        found
    }
}

fn sync_device(folder: &Path, state: &mut SyncState, conn: &Conn<'_>) -> Result<whorl::sync::Outcome, String> {
    sync_once(folder, state, conn)
}

fn fresh_state(device: &str) -> SyncState {
    SyncState {
        server: "http://tear.invalid".into(),
        vault: VAULT.into(),
        device: device.into(),
        rev: 0,
        etag: String::new(),
        chain: String::new(),
        pushed_rev: 0,
        pushed_chain: String::new(),
        base: BTreeMap::new(),
        last: None,
    }
}

/// What a person saving version `tok` at `path` leaves in the file: a note keeps its heading.
fn content(path: &str, tok: u64) -> Vec<u8> {
    if path.ends_with(".whorl") && path.contains('/') {
        let stem = Path::new(path).file_stem().unwrap_or_default().to_string_lossy();
        format!("# {stem}\n\ntok{tok}\n").into_bytes()
    } else if path.ends_with(".whorl") {
        format!("tok{tok}\n").into_bytes()
    } else {
        format!("tok{tok}").into_bytes()
    }
}

/// The versions (`tokN`) a file holds: its own, or what a conflict copy kept.
fn tokens_in(bytes: &[u8]) -> Vec<u64> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = vec![];
    let mut rest = text.as_ref();
    while let Some(at) = rest.find("tok") {
        rest = &rest[at + 3..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(n) = digits.parse() {
            out.push(n);
        }
    }
    out
}

/// A conflict copy's name carries the minute it was made: left out of snapshots so
/// recordings and replays compare equal.
fn without_stamp(path: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = path.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let shape = "dddd-dd-dd dd.dd";
        if i + shape.len() <= chars.len() && shape.chars().zip(&chars[i..]).all(|(s, c)| if s == 'd' { c.is_ascii_digit() } else { s == *c }) {
            out.push_str("<when>");
            i += shape.len();
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// Saves a new version at `path` on a device; says which version it made and which it replaced.
fn save(vaults: &Vaults, folder: &Path, path: &str, gone: &mut Vec<u64>, made: &mut Vec<u64>) -> Result<(), Failure> {
    gone.extend(tokens_in(&read_local(folder, path).unwrap_or_default()));
    let tok = vaults.token();
    write_local(folder, path, &content(path, tok)).map_err(|e| Failure::assert("io", format!("couldn't write {path}: {e}")))?;
    made.push(tok);
    Ok(())
}

fn remove(folder: &Path, path: &str, gone: &mut Vec<u64>) -> Result<(), Failure> {
    gone.extend(tokens_in(&read_local(folder, path).unwrap_or_default()));
    delete_local(folder, path).map_err(|e| Failure::assert("io", format!("couldn't delete {path}: {e}")))
}

// ---- a connection that lets things happen between a sync's server calls ----

/// What happens during a sync, just before its `at`-th server call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum During {
    /// The person saves a new version on the syncing device.
    Edit { path: String },
    /// The person deletes a file on the syncing device.
    Delete { path: String },
    /// The network drops: this call and every one after it fail as offline.
    Offline,
    /// Another device runs a whole sync in between.
    Other { device: usize },
}

struct Conn<'a> {
    vaults: &'a Vaults,
    /// The syncing device's folder (its lock is held by the caller).
    folder: PathBuf,
    me: usize,
    during: Option<(u32, During)>,
    calls: Cell<u32>,
    offline: Cell<bool>,
    fired: Cell<bool>,
    gone: RefCell<Vec<u64>>,
    made: RefCell<Vec<u64>>,
    trouble: RefCell<Option<Failure>>,
}

impl<'a> Conn<'a> {
    fn new(vaults: &'a Vaults, folder: PathBuf, me: usize, during: Option<(u32, During)>) -> Conn<'a> {
        Conn {
            vaults,
            folder,
            me,
            during,
            calls: Cell::new(0),
            offline: Cell::new(false),
            fired: Cell::new(false),
            gone: RefCell::new(vec![]),
            made: RefCell::new(vec![]),
            trouble: RefCell::new(None),
        }
    }

    fn before(&self) -> Result<(), String> {
        let call = self.calls.get();
        self.calls.set(call + 1);
        if self.offline.get() {
            return Err("offline: the network dropped".into());
        }
        let Some((at, what)) = &self.during else { return Ok(()) };
        if *at != call || self.fired.get() {
            return Ok(());
        }
        self.fired.set(true);
        let result = match what {
            During::Edit { path } => save(self.vaults, &self.folder, path, &mut self.gone.borrow_mut(), &mut self.made.borrow_mut()),
            During::Delete { path } => remove(&self.folder, path, &mut self.gone.borrow_mut()),
            During::Offline => {
                self.offline.set(true);
                return Err("offline: the network dropped".into());
            }
            During::Other { device } if *device != self.me => {
                let mut other = self.vaults.devices[*device].lock().unwrap();
                let Device { folder, state } = &mut *other;
                let conn = Conn::new(self.vaults, folder.clone(), *device, None);
                match sync_device(folder, state, &conn) {
                    Ok(_) => Ok(()),
                    Err(e) => Err(Failure::assert("sync-error", format!("device {device}'s sync in between failed: {e}"))),
                }
            }
            During::Other { .. } => Ok(()),
        };
        if let Err(f) = result {
            self.trouble.borrow_mut().get_or_insert(f);
        }
        Ok(())
    }
}

impl Server for Conn<'_> {
    fn changes(&self, _vault: &str, since: u64, etag: &str) -> Result<Changes, String> {
        self.before()?;
        Ok(self.vaults.server.lock().unwrap().changes(since, etag))
    }

    fn fetch(&self, _vault: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
        self.before()?;
        Ok(self.vaults.server.lock().unwrap().files.get(path).cloned())
    }

    fn fetch_many(&self, _vault: &str, paths: &[String]) -> Result<Vec<Option<Vec<u8>>>, String> {
        self.before()?;
        let server = self.vaults.server.lock().unwrap();
        Ok(paths.iter().map(|p| server.files.get(p).cloned()).collect())
    }

    fn put(&self, vault: &str, path: &str, bytes: &[u8], base: Option<&str>) -> Result<WriteOutcome, String> {
        let op = WriteOp { path: path.into(), base: base.map(str::to_owned), bytes: Some(bytes.to_vec()) };
        Ok(self.write_many(vault, &[op])?.remove(0))
    }

    fn erase(&self, vault: &str, path: &str, base: Option<&str>) -> Result<WriteOutcome, String> {
        let op = WriteOp { path: path.into(), base: base.map(str::to_owned), bytes: None };
        Ok(self.write_many(vault, &[op])?.remove(0))
    }

    /// One request, applied in order under the vault's lock, as the real server does.
    fn write_many(&self, _vault: &str, ops: &[WriteOp]) -> Result<Vec<WriteOutcome>, String> {
        self.before()?;
        if let Some(bad) = ops.iter().find(|op| !is_syncable(&op.path)) {
            return Err(format!("server: 400, {} doesn't sync", bad.path));
        }
        let outcomes = {
            let mut server = self.vaults.server.lock().unwrap();
            ops.iter().map(|op| server.write(&op.path, op.bytes.as_deref(), op.base.as_deref(), self.vaults.blind_put)).collect()
        };
        self.vaults.remember();
        Ok(outcomes)
    }
}

// ---- the host ----

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Action {
    /// Someone saves a new version of `path` on `device`.
    Save { device: usize, path: String },
    /// Someone deletes `path` on `device`.
    Delete { device: usize, path: String },
    /// `device` syncs, and `during` may happen before its `at`-th server call.
    Sync { device: usize, at: u32, during: Option<During> },
    /// `device` forgets its sync state (`.whorl-sync` lost, the app reinstalled): its next sync
    /// is a first sync.
    Forget { device: usize },
    /// The server is restored from the backup it had at half its current rev.
    Restore,
    /// Nobody edits; every device syncs in turn until nothing moves.
    Settle,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Reply {
    /// Versions this action saved.
    made: Vec<u64>,
    /// Versions a person replaced or deleted on purpose (what was in the file they changed).
    gone: Vec<u64>,
    /// What happened, for the failure report.
    said: String,
}

#[derive(Serialize)]
pub struct Snap {
    rev: u64,
    server: BTreeMap<String, Vec<u64>>,
    devices: Vec<BTreeMap<String, Vec<u64>>>,
}

pub struct SyncHost;

impl SyncHost {
    fn sync(vaults: &Vaults, device: usize, during: Option<(u32, During)>, reply: &mut Reply) -> Result<(), Failure> {
        let mut dev = vaults.devices[device].lock().unwrap();
        let Device { folder, state } = &mut *dev;
        let conn = Conn::new(vaults, folder.clone(), device, during.clone());
        // The app keeps its pre-sync state when a sync errors (it only adopts
        // the outcome's state on Ok; see app.rs `sync_done`), however far the
        // failed sync got through its pull: model that here, or a half-applied
        // pull's base would be trusted by the next sync in a way the app's
        // never is.
        let before = state.clone();
        let result = sync_device(folder, state, &conn);
        reply.gone.extend(conn.gone.borrow().iter());
        reply.made.extend(conn.made.borrow().iter());
        if let Some(f) = conn.trouble.borrow_mut().take() {
            return Err(f);
        }
        let out = match result {
            Ok(out) => out,
            Err(e) if conn.offline.get() && whorl::sync::Outcome::offline(&e) => {
                *state = before;
                reply.said = format!("device {device} went offline: {e}");
                return Ok(());
            }
            Err(e) => return Err(Failure::assert("sync-error", format!("device {device}: {e}"))),
        };
        reply.said = format!("device {device}: pulled {}, pushed {}, conflicts {:?}, complete {}", out.pulled, out.pushed, out.conflicts, out.complete);
        let saved = SyncState::load(folder);
        if saved != *state {
            return Err(Failure::mismatch("state-saved", format!("{state:?}"), format!("{saved:?}")));
        }
        if !out.complete {
            return Ok(());
        }
        // A finished sync leaves nothing unsent: unless the person saved or deleted here
        // while it ran, the disk is exactly what the base says the server has.
        let edited = conn.fired.get() && matches!(during, Some((_, During::Edit { .. } | During::Delete { .. })));
        let disk = scan(folder);
        if !edited && disk != state.base {
            return Err(Failure::mismatch("base-is-disk", &state.base, &disk));
        }
        // And with nothing at all happening during it, the server agrees too.
        if conn.fired.get() {
            return Ok(());
        }
        let server = vaults.server.lock().unwrap();
        let on_server: BTreeMap<String, String> = server.files.iter().map(|(p, b)| (p.clone(), hash(b))).collect();
        if on_server != state.base {
            return Err(Failure::mismatch("base-is-server", &on_server, &state.base));
        }
        if state.rev != server.rev {
            return Err(Failure::mismatch("rev-is-server", server.rev, state.rev));
        }
        Ok(())
    }

    fn settle(vaults: &Vaults, reply: &mut Reply) -> Result<(), Failure> {
        for pass in 0..4 {
            let mut moved = false;
            for device in 0..DEVICES {
                let mut dev = vaults.devices[device].lock().unwrap();
                let Device { folder, state } = &mut *dev;
                let conn = Conn::new(vaults, folder.clone(), device, None);
                let out = sync_device(folder, state, &conn).map_err(|e| Failure::assert("sync-error", format!("settling, device {device}: {e}")))?;
                moved |= out.pulled > 0 || out.pushed > 0 || !out.complete;
            }
            if !moved {
                reply.said = format!("settled after {pass} passes");
                let server: BTreeMap<String, String> = vaults.server.lock().unwrap().files.iter().map(|(p, b)| (p.clone(), hash(b))).collect();
                for (device, dev) in vaults.devices.iter().enumerate() {
                    let disk = scan(&dev.lock().unwrap().folder);
                    if disk != server {
                        return Err(Failure::mismatch(format!("settles@device{device}"), &server, &disk));
                    }
                }
                return Ok(());
            }
        }
        Err(Failure::assert("settles", "four passes of syncing every device never came to rest"))
    }
}

impl Host for SyncHost {
    type App = Vaults;
    type Action = Action;
    type Reply = Reply;
    type Snap = Snap;

    fn open(&self, ctx: &HostCtx) -> Result<Vaults, Failure> {
        Vaults::open(ctx.bug.as_deref() == Some(BUG)).map_err(|e| Failure::assert("io", format!("couldn't make the vaults: {e}")))
    }

    fn act(&self, vaults: &mut Vaults, action: Action, _ctx: &HostCtx) -> Result<Reply, Failure> {
        let mut reply = Reply::default();
        match action {
            Action::Save { device, path } => {
                let folder = vaults.devices[device].lock().unwrap().folder.clone();
                save(vaults, &folder, &path, &mut reply.gone, &mut reply.made)?;
            }
            Action::Delete { device, path } => {
                let folder = vaults.devices[device].lock().unwrap().folder.clone();
                remove(&folder, &path, &mut reply.gone)?;
            }
            Action::Sync { device, at, during } => Self::sync(vaults, device, during.map(|d| (at, d)), &mut reply)?,
            Action::Forget { device } => {
                let mut dev = vaults.devices[device].lock().unwrap();
                let _ = std::fs::remove_file(dev.folder.join(STATE_FILE));
                dev.state = fresh_state(DEVICE_NAMES[device]);
            }
            Action::Restore => {
                let before = vaults.tokens_anywhere();
                let rev = vaults.server.lock().unwrap().rev;
                let backup = vaults.history.lock().unwrap()[(rev / 2) as usize].clone();
                reply.said = format!("server restored from rev {rev} to rev {}", backup.rev);
                vaults.history.lock().unwrap().truncate(backup.rev as usize + 1);
                *vaults.server.lock().unwrap() = backup;
                // What only the server had, and the backup hasn't, went with it: not the
                // clients' doing.
                let after = vaults.tokens_anywhere();
                reply.gone.extend(before.difference(&after));
            }
            Action::Settle => Self::settle(vaults, &mut reply)?,
        }
        Ok(reply)
    }

    fn observe(&self, vaults: &Vaults, _ctx: &HostCtx) -> Option<Snap> {
        let server = vaults.server.lock().unwrap();
        let devices = vaults
            .devices
            .iter()
            .map(|dev| {
                let dev = dev.lock().unwrap();
                scan(&dev.folder)
                    .keys()
                    .map(|p| (without_stamp(p), tokens_in(&read_local(&dev.folder, p).unwrap_or_default())))
                    .collect()
            })
            .collect();
        Some(Snap { rev: server.rev, server: server.files.iter().map(|(p, b)| (without_stamp(p), tokens_in(b))).collect(), devices })
    }

    fn close(&self, vaults: Vaults, _ctx: &HostCtx) {
        let _ = std::fs::remove_dir_all(&vaults.root);
    }
}

// ---- the test ----

/// The versions that must survive: saved, and not since replaced or deleted by a person
/// (or lost with a server restored from a backup).
#[derive(Default, Serialize)]
pub struct Owed {
    live: BTreeSet<u64>,
}

pub struct SyncTest;

impl Test for SyncTest {
    type State = Owed;
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "sync".into(),
            description: Some("Devices saving, deleting and syncing against one server; nothing saved is lost and everything settles".into()),
            max_steps: Some(24),
            bug: Some(BUG.into()),
            services: None,
            hosts: vec!["vaults".into()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("vaults", SyncHost)
    }

    fn state(&self) -> Owed {
        Owed::default()
    }

    fn choices(&self, _w: &World<'_, Owed>) -> Vec<Choice<Action>> {
        let device = || g::int(0, DEVICES as i64 - 1);
        let path = || g::element(PATHS);
        let during = g::one_of([
            g::object([("kind", g::constant("edit")), ("path", path())]),
            g::object([("kind", g::constant("delete")), ("path", path())]),
            g::object([("kind", g::constant("offline"))]),
            g::object([("kind", g::constant("other")), ("device", device())]),
        ]);
        vec![
            Choice::generated("save", g::object([("op", g::constant("save")), ("device", device()), ("path", path())])).weight(6),
            Choice::generated("delete", g::object([("op", g::constant("delete")), ("device", device()), ("path", path())])).weight(2),
            Choice::generated("sync", g::object([("op", g::constant("sync")), ("device", device()), ("at", g::constant(0)), ("during", g::constant(Value::Null))])).weight(6),
            Choice::generated("sync-during", g::object([("op", g::constant("sync")), ("device", device()), ("at", g::int(0, 4)), ("during", during)])).weight(4),
            Choice::generated("forget", g::object([("op", g::constant("forget")), ("device", device())])),
            Choice::exact(Action::Restore),
            Choice::exact(Action::Settle).weight(2),
        ]
    }

    fn act(&self, w: &mut World<'_, Owed>, action: Action) -> Result<(), Failure> {
        w.send("vaults", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, Owed>, _sent: &Sent, reply: Value) -> Result<(), Failure> {
        let reply: Reply = serde_json::from_value(reply).map_err(|e| Failure::assert("reply", format!("not a reply: {e}")))?;
        for tok in reply.gone {
            w.state.live.remove(&tok);
        }
        w.state.live.extend(reply.made);
        Ok(())
    }

    fn check(&self, w: &World<'_, Owed>) -> Result<(), Failure> {
        let vaults = w.app::<Vaults>("vaults");
        let anywhere = vaults.tokens_anywhere();
        let lost: Vec<u64> = w.state.live.difference(&anywhere).copied().collect();
        if !lost.is_empty() {
            return Err(Failure::assert("no-loss", format!("saved versions {lost:?} are on no device and not on the server")));
        }
        Ok(())
    }
}
