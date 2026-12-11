//! The journal on disk: a folder with one plain Markdown file for each day, and one inside it for
//! notes, which are about a subject rather than a day.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use jiff::civil::Date;
use jiff::{ToSpan, ZonedDateTime};

use crate::format::{self, wiki_titles};
use crate::search::{self, Query};
use crate::seal::{self, Key, Lock, LOCK_FILE};
use crate::tree::Tree;

/// A day runs until four in the morning, so a late night still belongs to the day it was.
const TURNS_AT: i64 = 4;

pub fn today() -> Date {
    day_of(&ZonedDateTime::now())
}

/// The day a moment in time falls on, by the same four-in-the-morning turn as `today`.
pub fn day_at(at: SystemTime) -> Date {
    match jiff::Timestamp::try_from(at) {
        Ok(ts) => day_of(&ts.to_zoned_datetime(jiff::tz::TimeZone::system())),
        Err(_) => today(),
    }
}

fn day_of(now: &ZonedDateTime) -> Date {
    // Wall-clock hours, so a clock change can't move anything to the wrong day.
    if i64::from(now.hour()) < TURNS_AT { now.date().yesterday().unwrap_or(now.date()) } else { now.date() }
}

/// What the list and search know about a day, without keeping it open.
pub struct Day {
    pub title: String,
    /// Each block's text, in reading order.
    pub blocks: Vec<String>,
    /// How many words are written in it.
    pub words: usize,
    /// The same without case or accents, to search.
    folded: Vec<String>,
}

impl Day {
    /// The day's text in blocks, as search and links read it.
    pub fn came_from(&self) -> Option<&str> {
        came_from(&self.blocks)
    }

    pub fn of(t: &Tree) -> Day {
        let blocks: Vec<String> = t.order().into_iter().map(|id| format::words(&t[id].body.text).to_owned()).collect();
        Day { title: t.title().to_owned(), words: blocks.iter().map(|b| words(b)).sum(), folded: blocks.iter().map(|b| search::fold(b)).collect(), blocks }
    }
}

/// How many words are on a page, however it's written.
pub fn words_in(t: &Tree) -> usize {
    t.order().into_iter().map(|id| words(&t[id].body.text)).sum()
}

/// How many words are in some text. A token counts when it has a letter or a number in it, so
/// a dash on its own doesn't.
pub fn words(text: &str) -> usize {
    text.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count()
}

/// What's open: a day of the journal, a note, or a file from somewhere else.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Day(Date),
    Note(PathBuf),
    File(PathBuf),
}

pub struct Note {
    /// Empty until it's given one.
    pub title: String,
    /// What it says, for the list when it has no title, and for search.
    pub text: Day,
    pub changed: SystemTime,
}

/// The paragraph a thought turned into a note starts with, which links back to where it came from.
pub const CAME_FROM: &str = "Came from ";

/// The page a `[[link]]` in `blocks` says a note came from, as written.
fn came_from(blocks: &[String]) -> Option<&str> {
    let line = blocks.iter().find(|b| b.starts_with(CAME_FROM))?;
    wiki_titles(line).first().copied()
}

impl Note {
    /// What to call it in a list.
    pub fn name(&self) -> &str {
        [self.title.as_str(), &self.text.title].into_iter().find(|s| !s.is_empty()).unwrap_or(UNTITLED)
    }

    /// The page this note was made from, as the link at its start says.
    pub fn came_from(&self) -> Option<&str> {
        came_from(&self.text.blocks)
    }

    fn of(path: &Path, source: &str) -> Option<Note> {
        if source.trim().is_empty() {
            return None;
        }
        let (title, body) = titled(source, path);
        let changed = crate::vfs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        Some(Note { title, text: Day::of(&Tree::parse(body)), changed })
    }
}

/// What's kept of a page in the Deleted folder: only what the statistics need, so the words
/// written on a day still count after the page they were written in is deleted.
pub struct Gone {
    /// The day its words were written on: a deleted day page's own date, or the day a note was
    /// last changed (moving it to Deleted doesn't change that). None when that can't be read.
    pub on: Option<Date>,
    pub words: usize,
}

impl Gone {
    fn of(path: &Path, source: &str) -> Option<Gone> {
        if source.trim().is_empty() {
            return None;
        }
        let (on, body) = match deleted_day(path) {
            Some(date) => (Some(date), source),
            None => {
                let changed = crate::vfs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
                (Some(changed).filter(|c| *c != SystemTime::UNIX_EPOCH).map(day_at), titled(source, path).1)
            }
        };
        Some(Gone { on, words: Day::of(&Tree::parse(body)).words })
    }
}

/// The day a page in the Deleted folder was, if it was a day: named for its date, or for its
/// date and a number when that day was deleted more than once.
fn deleted_day(path: &Path) -> Option<Date> {
    if path.extension()? != "whorl" {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let (date, rest) = (stem.get(..10)?, stem.get(10..)?);
    let numbered = rest.is_empty() || rest.strip_prefix(' ').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    numbered.then(|| date.parse().ok()).flatten()
}

pub const UNTITLED: &str = "Untitled";

/// A note's title and the rest of it. The title is the heading it starts with, or else the name
/// of its file.
pub fn titled<'a>(source: &'a str, path: &Path) -> (String, &'a str) {
    let start = source.trim_start_matches(['\u{feff}', '\n', '\r']);
    if let Some(rest) = start.strip_prefix("# ").filter(|_| !crate::tree::is_strands(source)) {
        let (title, body) = rest.split_once('\n').unwrap_or((rest, ""));
        return (title.trim().to_owned(), body);
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let unnamed = stem.strip_prefix(UNTITLED).is_some_and(|n| n.chars().all(|c| c == ' ' || c.is_ascii_digit()));
    (if unnamed { String::new() } else { stem.into_owned() }, source)
}

/// A file in `folder` for something called `title`, which is either `now` or not there yet.
pub fn free(folder: &Path, title: &str, now: Option<&Path>) -> PathBuf {
    let stem = safe(title);
    let same = |p: &Path| now.is_some_and(|n| n == p || (crate::vfs::exists(n) && crate::vfs::canonicalize(n).ok() == crate::vfs::canonicalize(p).ok()));
    numbered(&stem).map(|n| folder.join(format!("{n}.whorl"))).find(|p| same(p) || !crate::vfs::exists(p)).expect("a name nobody has used")
}

/// A folder in `folder` called `name`, or as near as there's room for.
pub fn free_folder(folder: &Path, name: &str) -> PathBuf {
    numbered(name).map(|n| folder.join(n)).find(|p| !crate::vfs::exists(p)).expect("a name nobody has used")
}

fn numbered(name: &str) -> impl Iterator<Item = String> {
    std::iter::once(name.to_owned()).chain((2..).map(move |n| format!("{name} {n}")))
}

/// `title` as the name of a file or folder: only what every system allows in one.
pub fn safe(title: &str) -> String {
    let plain: String = title.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).collect();
    let short: String = plain.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
    let mut stem = short.trim_matches(['.', ' ']);
    // Windows keeps these names for its devices, in any case and whatever follows a dot.
    let head = stem.split('.').next().unwrap_or_default().to_lowercase();
    let device = matches!(head.as_str(), "con" | "prn" | "aux" | "nul") || (1..=9).any(|n| head == format!("com{n}") || head == format!("lpt{n}"));
    if stem.is_empty() || device {
        stem = UNTITLED;
    }
    stem.to_owned()
}

/// When a file was last changed, and how big it was, as the journal last read it.
type Stamp = (SystemTime, u64);

pub struct Journal {
    pub folder: PathBuf,
    pub days: BTreeMap<Date, Day>,
    pub notes: BTreeMap<PathBuf, Note>,
    /// The folders notes are kept in, which are folders inside the notes folder.
    pub folders: BTreeSet<PathBuf>,
    /// The pages in the Deleted folder, for the words they still count for.
    pub deleted: BTreeMap<PathBuf, Gone>,
    /// The day and note files the lists were read from, so a refresh reads only what's changed.
    stamps: BTreeMap<PathBuf, Stamp>,
    seal: Seal,
}

/// Whether a vault's pages are sealed, and if so whether they can be read.
enum Seal {
    /// Plain Markdown, as ever.
    Plain,
    /// Sealed, and not open yet. Nothing in it is read.
    Locked(Lock),
    /// Sealed, and open. The lock is kept so it can be locked again.
    Open(Lock, Key),
    /// Its lock file can't be read, so nothing is read or written.
    Damaged,
}

/// The end of the name of a page's new copy, while the vault is being sealed or unsealed.
const CONVERTING: &str = ".converting";

impl Journal {
    pub fn open(folder: PathBuf) -> Journal {
        let seal = match crate::vfs::read(folder.join(LOCK_FILE)) {
            Ok(bytes) => Lock::from_bytes(&bytes).map_or(Seal::Damaged, Seal::Locked),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Seal::Plain,
            Err(_) => Seal::Damaged,
        };
        let mut journal = Journal { folder, days: BTreeMap::new(), notes: BTreeMap::new(), folders: BTreeSet::new(), deleted: BTreeMap::new(), stamps: BTreeMap::new(), seal };
        journal.refresh();
        journal
    }

    /// Takes notice of a lock file that arrived after the vault was opened (sync brings one
    /// in): the vault is locked from now on, and what was read from its pages is let go.
    pub fn notice_lock(&mut self) {
        if !matches!(self.seal, Seal::Plain) {
            return;
        }
        let Ok(bytes) = crate::vfs::read(self.folder.join(LOCK_FILE)) else { return };
        let Some(lock) = Lock::from_bytes(&bytes) else { return };
        self.seal = Seal::Locked(lock);
        self.days.clear();
        self.notes.clear();
        self.folders.clear();
        self.deleted.clear();
        self.stamps.clear();
    }

    /// Whether the pages are sealed, locked or not.
    pub fn is_encrypted(&self) -> bool {
        !matches!(self.seal, Seal::Plain)
    }

    /// Whether the pages are sealed and can't be read until the passphrase is given.
    pub fn is_locked(&self) -> bool {
        matches!(self.seal, Seal::Locked(_) | Seal::Damaged)
    }

    /// Brings the days, notes and folders into step with the folder, reading again only what's new
    /// or has changed since. True when anything in the lists changed.
    pub fn refresh(&mut self) -> bool {
        // A locked vault holds nothing, and reads nothing.
        if self.is_locked() {
            return false;
        }
        let (found, folders) = self.scan();
        let mut changed = folders != self.folders;
        self.folders = folders;
        // A deleted page may have been read in as it was deleted, before it had a stamp.
        let unstamped = self.deleted.keys().filter(|p| !self.stamps.contains_key(*p));
        let gone: Vec<PathBuf> = self.stamps.keys().chain(unstamped).filter(|p| !found.contains_key(*p)).cloned().collect();
        for path in &gone {
            self.stamps.remove(path);
        }
        // A file the lists don't hold is read again even when it's unchanged: it may have been
        // taken out here, and brought back by an undo.
        let reload: Vec<(PathBuf, Stamp)> = found
            .into_iter()
            .filter(|(path, stamp)| self.stamps.get(path) != Some(stamp) || !self.is_listed(path))
            .collect();
        let todo = gone.len() + reload.len();
        if todo < 64 {
            for path in &gone {
                changed |= self.read_path(path);
            }
            for (path, stamp) in &reload {
                changed |= self.read_path(path);
                self.stamps.insert(path.clone(), *stamp);
            }
            return changed;
        }
        // Opening a vault reads everything: reading and parsing files in parallel is several
        // times faster, and putting them into the lists afterwards is the same either way.
        let loaded = self.load_many(&gone, &reload);
        for (path, stamp) in &reload {
            self.stamps.insert(path.clone(), *stamp);
        }
        for one in loaded {
            changed |= match one {
                Loaded::Day(date, day) => {
                    let was = self.days.remove(&date).is_some();
                    let is = day.is_some();
                    if let Some(day) = day {
                        self.days.insert(date, day);
                    }
                    was || is
                }
                Loaded::Note(path, note) => {
                    let was = self.notes.remove(&path).is_some();
                    let is = note.is_some();
                    if let Some(note) = note {
                        self.notes.insert(path, note);
                    }
                    was || is
                }
                Loaded::Gone(path, gone) => {
                    let was = self.deleted.remove(&path).is_some();
                    let is = gone.is_some();
                    if let Some(gone) = gone {
                        self.deleted.insert(path, gone);
                    }
                    was || is
                }
            };
        }
        changed
    }

    /// Reads and parses the given files on several threads at once, in the order given. In a
    /// browser there are no threads to spread over, so it's one file after another there.
    fn load_many(&self, gone: &[PathBuf], reload: &[(PathBuf, Stamp)]) -> Vec<Loaded> {
        let paths: Vec<&PathBuf> = gone.iter().chain(reload.iter().map(|(p, _)| p)).collect();
        #[cfg(target_arch = "wasm32")]
        {
            return paths.iter().map(|p| self.load_one(p)).collect();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get()).max(1);
            let each = paths.len().div_ceil(cores * 4).max(1);
            let parts: Vec<Vec<Loaded>> = std::thread::scope(|s| {
                let parts: Vec<_> = paths.chunks(each).map(|part| s.spawn(|| part.iter().map(|p| self.load_one(p)).collect::<Vec<_>>())).collect();
                parts.into_iter().map(|p| p.join().expect("a load that ends")).collect()
            });
            parts.into_iter().flatten().collect()
        }
    }

    /// One file read and parsed, without touching the lists: the reading half of `read_path`.
    fn load_one(&self, path: &Path) -> Loaded {
        match self.kind(path) {
            Kind::Day(date) => Loaded::Day(date, self.read_page(path).ok().filter(|s| !s.trim().is_empty()).map(|s| Day::of(&Tree::parse(&s)))),
            Kind::Note => Loaded::Note(path.to_path_buf(), self.read_page(path).ok().and_then(|s| Note::of(path, &s))),
            Kind::Gone => Loaded::Gone(path.to_path_buf(), self.read_page(path).ok().and_then(|s| Gone::of(path, &s))),
        }
    }

    /// Whether `path` is a day, a note, or a page in the Deleted folder.
    fn kind(&self, path: &Path) -> Kind {
        match date_of(path).filter(|_| path.parent() == Some(&self.folder)) {
            Some(date) => Kind::Day(date),
            None if path.starts_with(self.deleted_folder()) => Kind::Gone,
            None => Kind::Note,
        }
    }

    /// Every day, note and deleted file in the folder, with its stamp, and every folder of notes.
    fn scan(&self) -> (BTreeMap<PathBuf, Stamp>, BTreeSet<PathBuf>) {
        let (mut paths, mut folders) = (Vec::new(), BTreeSet::new());
        for entry in crate::vfs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if date_of(&path).is_some() {
                paths.push(path);
            }
        }
        let deleted = self.deleted_folder();
        let mut left = vec![self.notes_folder(), deleted.clone()];
        while let Some(folder) = left.pop() {
            for entry in crate::vfs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                // Not through links, which could go round in circles.
                if entry.file_type().is_ok_and(|t| t.is_dir()) && !entry.file_name().to_string_lossy().starts_with('.') {
                    // Folders in Deleted aren't folders of notes any more.
                    if !path.starts_with(&deleted) {
                        folders.insert(path.clone());
                    }
                    left.push(path);
                } else if path.extension().is_some_and(|e| e == "whorl") {
                    paths.push(path);
                }
            }
        }
        // Stamping a file is a stat each; on a large vault that dominates a refresh, so the
        // stats are spread over threads once there are enough of them to be worth it.
        let stamped: Vec<(PathBuf, Stamp)> = if paths.len() > 512 && !cfg!(target_arch = "wasm32") {
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get()).max(1);
            let each = paths.len().div_ceil(cores).max(1);
            let parts: Vec<Vec<(PathBuf, Stamp)>> = std::thread::scope(|s| {
                let parts: Vec<_> = paths.chunks(each).map(|part| s.spawn(|| part.iter().map(|p| (p.clone(), stamp_of(p))).collect::<Vec<_>>())).collect();
                parts.into_iter().map(|p| p.join().expect("a scan that ends")).collect()
            });
            parts.into_iter().flatten().collect()
        } else {
            paths.iter().map(|p| (p.clone(), stamp_of(p))).collect()
        };
        (stamped.into_iter().collect(), folders)
    }

    /// The day `path` is the page for, if it's one of this journal's days.
    pub fn day_of(&self, path: &Path) -> Option<Date> {
        date_of(path).filter(|_| path.parent() == Some(&self.folder))
    }

    fn is_listed(&self, path: &Path) -> bool {
        match self.kind(path) {
            Kind::Day(date) => self.days.contains_key(&date),
            Kind::Note => self.notes.contains_key(path),
            Kind::Gone => self.deleted.contains_key(path),
        }
    }

    /// Reads one day or note file again, or drops it from the lists when it's gone or empty. True
    /// when the lists changed.
    pub fn read_path(&mut self, path: &Path) -> bool {
        match self.kind(path) {
            Kind::Gone => {
                let was = self.deleted.remove(path).is_some();
                let gone = self.read_page(path).ok().and_then(|source| Gone::of(path, &source));
                let is = gone.is_some();
                if let Some(gone) = gone {
                    self.deleted.insert(path.to_owned(), gone);
                }
                was || is
            }
            Kind::Day(date) => {
                let was = self.days.remove(&date).is_some();
                let now = self.read_page(path).ok().filter(|s| !s.trim().is_empty());
                let is = now.is_some();
                if let Some(source) = now {
                    self.days.insert(date, Day::of(&Tree::parse(&source)));
                }
                was || is
            }
            Kind::Note => {
                let was = self.notes.remove(path).is_some();
                let note = self.read_page(path).ok().and_then(|source| Note::of(path, &source));
                let is = note.is_some();
                if let Some(note) = note {
                    self.notes.insert(path.to_owned(), note);
                }
                was || is
            }
        }
    }

    /// What a page says. A sealed page is opened with the vault's key, and a plain one is read as
    /// it is, so a copy that came in unsealed still opens.
    pub fn read_page(&self, path: &Path) -> std::io::Result<String> {
        use std::io::{Error, ErrorKind};
        let bytes = crate::vfs::read(path)?;
        if !seal::is_sealed(&bytes) {
            return String::from_utf8(bytes).map_err(|e| Error::new(ErrorKind::InvalidData, e));
        }
        match &self.seal {
            Seal::Open(_, key) => key.open(&bytes).ok_or_else(|| Error::new(ErrorKind::InvalidData, "it doesn’t open with this passphrase")),
            _ => Err(Error::other("it’s sealed, and the vault is locked")),
        }
    }

    /// Saves a page's text, sealed if the vault is. Nothing is written while it's locked.
    pub fn write_page(&self, path: &Path, text: &str) -> std::io::Result<()> {
        if self.is_locked() {
            return Err(std::io::Error::other("the vault is locked"));
        }
        write_whole(path, &form(self.key(), text))
    }

    fn key(&self) -> Option<&Key> {
        match &self.seal {
            Seal::Plain => None,
            Seal::Open(_, key) => Some(key),
            Seal::Locked(_) | Seal::Damaged => None,
        }
    }

    /// Takes the vault's pages out of memory, until its passphrase is given again.
    pub fn lock(&mut self) {
        self.seal = match std::mem::replace(&mut self.seal, Seal::Damaged) {
            Seal::Open(lock, _) => Seal::Locked(lock),
            other => other,
        };
        self.days.clear();
        self.notes.clear();
        self.folders.clear();
        self.deleted.clear();
        self.stamps.clear();
    }

    /// Opens a locked vault with its passphrase, and reads it. False if the passphrase is wrong.
    pub fn unlock(&mut self, passphrase: &str) -> bool {
        let Seal::Locked(lock) = &self.seal else { return false };
        let Some(key) = lock.unlock(passphrase) else { return false };
        let Seal::Locked(lock) = std::mem::replace(&mut self.seal, Seal::Damaged) else { unreachable!("checked above") };
        self.seal = Seal::Open(lock, key);
        // A page that came in plain while it was locked is sealed now.
        self.seal_plain();
        self.stamps.clear();
        self.refresh();
        true
    }

    fn seal_plain(&self) {
        let Some(key) = self.key() else { return };
        for path in pages_in(&self.folder) {
            if let Ok(bytes) = crate::vfs::read(&path)
                && !seal::is_sealed(&bytes)
                && let Ok(text) = String::from_utf8(bytes)
            {
                let _ = write_whole(&path, &key.seal(&text));
            }
        }
    }

    /// Seals every page in the vault with `passphrase`, and says so in its lock file. Nothing is
    /// changed if it can't be done.
    pub fn encrypt(&mut self, passphrase: &str) -> Result<(), String> {
        if self.is_encrypted() {
            return Err("Already encrypted.".into());
        }
        let (lock, key) = Lock::new(passphrase);
        self.convert(Some((lock, key)))
    }

    /// Writes every page back as plain Markdown, and takes the lock file away.
    pub fn decrypt(&mut self) -> Result<(), String> {
        if !matches!(self.seal, Seal::Open(..)) {
            return Err("Vault isn’t open — can’t decrypt it.".into());
        }
        self.convert(None)
    }

    /// Writes every page in the form `to` asks for, and the lock file with it. Each new page is
    /// written beside the one it replaces, and only once they all are is each swapped in, so an
    /// error leaves the vault as it was. A swap that fails part way is put back.
    fn convert(&mut self, to: Option<(Lock, Key)>) -> Result<(), String> {
        if self.is_locked() {
            return Err("This vault is locked.".into());
        }
        // Read first, so a page that won't read stops it before anything is touched.
        let mut pages = vec![];
        for path in pages_in(&self.folder) {
            let text = self.read_page(&path).map_err(|e| format!("Couldn’t read {}: {e}.", path.display()))?;
            pages.push((path, text));
        }
        let lock_path = self.folder.join(LOCK_FILE);
        let was = self.key();
        let now = to.as_ref().map(|(_, key)| key);
        // Each new page goes beside the old one, and the lock beside where it will be.
        let mut temps = vec![];
        let staged = pages
            .iter()
            .map(|(path, text)| (path, form(now, text)))
            .chain(to.as_ref().map(|(lock, _)| (&lock_path, lock.to_bytes())))
            .try_for_each(|(path, bytes)| {
                let temp = stage(path, CONVERTING, &bytes).map_err(|e| format!("Couldn’t write {}: {e}.", path.display()))?;
                temps.push(temp);
                Ok::<(), String>(())
            });
        if let Err(e) = staged {
            discard(&temps);
            return Err(e);
        }
        // Turning on, the lock goes in first, so a sealed page always has one beside it. Turning
        // off, it comes out last, so it's there for as long as any page is still sealed.
        let turning_on = to.is_some();
        let mut swapped = 0;
        let swap = (|| -> std::io::Result<()> {
            if turning_on {
                crate::vfs::rename(&temps[pages.len()], &lock_path)?;
            }
            for (i, (path, _)) in pages.iter().enumerate() {
                crate::vfs::rename(&temps[i], path)?;
                swapped = i + 1;
            }
            if !turning_on {
                crate::vfs::remove_file(&lock_path)?;
            }
            Ok(())
        })();
        let Err(e) = swap else {
            self.seal = match to {
                Some((lock, key)) => Seal::Open(lock, key),
                None => Seal::Plain,
            };
            return Ok(());
        };
        // Put back what was swapped, and take the new lock away again.
        discard(&temps);
        let lock_gone = !turning_on || crate::vfs::remove_file(&lock_path).is_ok() || !crate::vfs::exists(&lock_path);
        let pages_back = pages[..swapped].iter().all(|(path, text)| write_whole(path, &form(was, text)).is_ok());
        let undone = if lock_gone && pages_back { "Nothing was changed." } else { "Partly restored — check the vault." };
        Err(format!("Couldn’t change the vault: {e}. {undone}"))
    }

    /// What to call a folder of notes: its name, after any folders it's in.
    pub fn folder_name(&self, folder: &Path) -> String {
        let inside = folder.strip_prefix(self.notes_folder()).unwrap_or(folder);
        inside.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join(" / ")
    }

    pub fn notes_folder(&self) -> PathBuf {
        self.folder.join("Notes")
    }

    /// Where notes go when they're deleted.
    pub fn deleted_folder(&self) -> PathBuf {
        self.folder.join("Deleted")
    }

    /// Every note, the last one written in first.
    pub fn recent_notes(&self) -> Vec<(&PathBuf, &Note)> {
        let mut all: Vec<_> = self.notes.iter().collect();
        all.sort_by_key(|n| std::cmp::Reverse(n.1.changed));
        all
    }

    pub fn path(&self, date: Date) -> PathBuf {
        self.folder.join(format!("{date}.whorl"))
    }

    /// The nearest day with something in it on either side of `date`. Today always counts.
    pub fn beside(&self, date: Date, later: bool) -> Option<Date> {
        let now = today();
        if later {
            let next = self.days.range(date..).map(|d| *d.0).find(|&d| d > date);
            next.or((date < now).then_some(now)).map(|d| if date < now { d.min(now) } else { d })
        } else {
            let last = self.days.range(..date).next_back().map(|d| *d.0);
            if date > now { Some(last.map_or(now, |d| d.max(now))) } else { last }
        }
    }

    /// The page a `[[link]]` titled `name` goes to: a note by its name, or else a day by its date.
    pub fn linked(&self, name: &str) -> Option<Page> {
        let key = search::fold(name.trim());
        if let Some((path, _)) = self.notes.iter().find(|(_, n)| search::fold(n.name()) == key) {
            return Some(Page::Note(path.clone()));
        }
        name.trim().parse::<Date>().ok().map(Page::Day)
    }

    /// The note this one was made from, if that page is in the journal. Only a note that's
    /// nested under its page is shown there, so a chain of them that loops is shown flat.
    pub fn parent_of(&self, path: &Path) -> Option<Page> {
        let note = self.notes.get(path)?;
        let page = self.linked(note.came_from()?)?;
        let there = match &page {
            Page::Day(d) => self.days.contains_key(d),
            Page::Note(p) => self.notes.contains_key(p),
            Page::File(_) => false,
        };
        if !there {
            return None;
        }
        let mut at = page.clone();
        for _ in 0..64 {
            match &at {
                Page::Note(p) if p == path => return None,
                Page::Note(p) => match self.notes.get(p).and_then(|n| n.came_from()).and_then(|t| self.linked(t)) {
                    Some(next) => at = next,
                    None => return Some(page),
                },
                _ => return Some(page),
            }
        }
        None
    }

    /// Which notes are nested under which page, for the sidebar.
    pub fn branches(&self) -> HashMap<Page, Vec<PathBuf>> {
        let mut out: HashMap<Page, Vec<PathBuf>> = HashMap::new();
        for path in self.notes.keys() {
            if let Some(page) = self.parent_of(path) {
                out.entry(page).or_default().push(path.clone());
            }
        }
        out
    }

    /// Every day and note with a `[[link]]` to `page`, other than `page` itself, most recent first.
    pub fn linking_to(&self, page: &Page) -> Vec<Backlink> {
        let title = match page {
            Page::Day(d) => d.to_string(),
            Page::Note(p) => match self.notes.get(p) {
                Some(n) => n.name().to_owned(),
                None => return vec![],
            },
            Page::File(_) => return vec![],
        };
        let key = search::fold(&title);
        let find = |blocks: &[String], from: Page, name: String| -> Option<Backlink> {
            let line = blocks.iter().find(|b| b.contains("[[") && format::wiki_titles(b).iter().any(|t| search::fold(t) == key))?;
            Some(Backlink { page: from, name, line: line.trim().to_owned() })
        };
        let days = self.days.iter().rev().filter(|(d, _)| Page::Day(**d) != *page).filter_map(|(d, day)| find(&day.blocks, Page::Day(*d), name(*d)));
        let notes = self.recent_notes().into_iter().filter(|(p, _)| Page::Note((*p).clone()) != *page).filter_map(|(p, n)| find(&n.text.blocks, Page::Note(p.clone()), n.name().to_owned()));
        days.chain(notes).collect()
    }

    /// Makes every `[[link]]` to the note called `from` a link to `to`, in the files that aren't
    /// `except`, the page that's open. Days and notes are kept up to date as they are.
    pub fn retitle(&mut self, from: &str, to: &str, except: &Page) -> std::io::Result<()> {
        let key = search::fold(from);
        let days: Vec<(Date, PathBuf)> = self.days.keys().map(|d| (*d, self.path(*d))).collect();
        for (d, path) in days {
            if *except == Page::Day(d) {
                continue;
            }
            let Ok(text) = self.read_page(&path) else { continue };
            if let Some(source) = rewrite_links(&text, &key, to) {
                self.write_page(&path, &source)?;
                self.days.insert(d, Day::of(&Tree::parse(&source)));
            }
        }
        let paths: Vec<PathBuf> = self.notes.keys().cloned().collect();
        for path in paths {
            if *except == Page::Note(path.clone()) {
                continue;
            }
            let Ok(text) = self.read_page(&path) else { continue };
            if let Some(source) = rewrite_links(&text, &key, to) {
                self.write_page(&path, &source)?;
                self.read_path(&path);
            }
        }
        Ok(())
    }

    /// How this page is remembered: the same wherever the folder is.
    pub fn id(&self, page: &Page) -> String {
        match page {
            Page::Day(d) => d.to_string(),
            Page::Note(p) | Page::File(p) => p.strip_prefix(&self.folder).unwrap_or(p).to_string_lossy().into_owned(),
        }
    }

    /// Notes called something like `q`, then writing that says it, then days it names, each best
    /// first. `picked` says when a page was last chosen for this.
    pub fn search(&self, q: &Query, typos: bool, picked: &dyn Fn(&Page) -> i64) -> [Vec<Hit>; 3] {
        let now = today();
        let (mut titles, mut writing, mut days) = (vec![], vec![], vec![]);
        // A long journal is shared out, so every letter typed still answers at once.
        let notes = self.recent_notes().into_iter().map(|(path, n)| {
            let age = crate::vfs::now().duration_since(n.changed).map_or(0.0, |t| t.as_secs_f32() / 86400.0);
            (Page::Note(path.clone()), n.title.clone(), &n.text, age)
        });
        let dates = self.days.iter().rev().map(|(d, text)| {
            let age = d.until(now).map_or(0.0, |s| s.get_days() as f32);
            (Page::Day(*d), d.strftime("%A, %B %-d, %Y").to_string(), text, age)
        });
        let pages: Vec<_> = notes.chain(dates).map(|(page, title, text, age)| (picked(&page), page, title, text, age)).collect();
        let parts: Vec<_> = if cfg!(target_arch = "wasm32") {
            vec![search_pages(&pages, q, typos)]
        } else {
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
            let each = pages.len().div_ceil(cores).max(64);
            std::thread::scope(|s| {
                let parts: Vec<_> = pages.chunks(each).map(|part| s.spawn(|| search_pages(part, q, typos))).collect();
                parts.into_iter().map(|p| p.join().expect("a search that ends")).collect()
            })
        };
        for [t, w, d] in parts {
            titles.extend(t);
            writing.extend(w);
            days.extend(d);
        }
        // Being recent or chosen before settles it between matches that are about as good.
        let order = |h: &Hit| (search::class(h.quality).min(2), h.picked, search::class(h.quality), h.whole);
        titles.sort_by(|a, b| order(b).cmp(&order(a)).then(b.score.total_cmp(&a.score)));
        let tier = |h: &Hit| if h.quality >= 1.0 + search::PHRASE_BONUS { 2 } else { i32::from(h.quality >= search::PREFIX) };
        writing.sort_by(|a, b| (tier(b), b.picked).cmp(&(tier(a), a.picked)).then(b.quality.total_cmp(&a.quality)).then(b.score.total_cmp(&a.score)));
        writing.truncate(MOST);
        for h in &mut writing {
            if let Some((i, span)) = &h.block {
                let text = match &h.page {
                    Page::Day(d) => &self.days[d],
                    Page::Note(p) | Page::File(p) => &self.notes[p].text,
                };
                (h.label, h.marks) = search::snippet(q, &text.blocks[*i], span, typos);
            }
        }
        [titles, writing, days]
    }
}

/// When it was picked, the page, what it's called, what it says, and how many days old it is.
type Searched<'a> = (i64, Page, String, &'a Day, f32);

fn search_pages(pages: &[Searched], q: &Query, typos: bool) -> [Vec<Hit>; 3] {
    let (mut titles, mut writing, mut days) = (vec![], vec![], vec![]);
    for (picked, page, title, text, age) in pages {
        let (picked, use_) = (*picked, search::recency(*age));
        let hit = |block, label, marks, quality, strong, whole| Hit { page: page.clone(), block, label, marks, quality, strong, whole, picked, score: quality * use_ };
        let field = search::Field::new(title);
        let is_note = matches!(page, Page::Note(_));
        let found = search::name(q, &field, &[], is_note, typos && is_note).filter(|m| is_note || (m.strong && q.has_letters()));
        let named = found.is_some();
        if let Some(m) = found {
            let to = if is_note { &mut titles } else { &mut days };
            to.push(hit(None, title.clone(), m.marks, m.quality, m.strong, m.whole));
        }
        let before = writing.len();
        for (i, block) in text.blocks.iter().enumerate() {
            // Most writing is ruled out here, without a closer look. With typos forgiven the
            // screen widens to `might_match`, which still only rules out the impossible.
            let ruled_out = if typos { !q.might_match(&text.folded[i]) } else { !q.needed().all(|n| q.is_in(n, &text.folded[i])) };
            if ruled_out {
                continue;
            }
            if let Some(p) = search::passage(q, &search::Field::new(block), typos) {
                writing.push(hit(Some((i, p.span)), String::new(), vec![], p.quality, p.quality >= search::PREFIX, false));
            }
        }
        // Words spread over a page still find it, at the thought with the most of them.
        if writing.len() == before && !named && !q.is_exact() && q.needed().count() > 1 {
            let has = |n: usize, i: usize| q.is_in(n, &text.folded[i]) && search::has_word(q, n, &search::Field::new(&text.blocks[i]));
            let mut held = vec![0; text.blocks.len()];
            let all = q.needed().all(|n| {
                let mut any = search::has_word(q, n, &field);
                for (_, held) in held.iter_mut().enumerate().filter(|h| has(n, h.0)) {
                    *held += 1;
                    any = true;
                }
                any
            });
            let most = held.iter().copied().max().filter(|&m| all && m > 0);
            if let Some(i) = most.and_then(|m| held.iter().position(|&h| h == m)) {
                let block = &text.blocks[i];
                let lit = search::marks(q, &search::Field::new(block), false);
                let span = lit.first().cloned().unwrap_or(0..0);
                writing.push(hit(Some((i, span)), String::new(), vec![], SPREAD, true, false));
            }
        }
    }
    [titles, writing, days]
}

/// As many passages as anyone would look through.
const MOST: usize = 40;
/// Words that are all on a page, but not in one thought.
const SPREAD: f32 = 0.5;

/// Something search found.
pub struct Hit {
    pub page: Page,
    /// Which block of the page, and where in it the match is.
    pub block: Option<(usize, std::ops::Range<usize>)>,
    pub label: String,
    /// What to light up in the label.
    pub marks: Vec<std::ops::Range<usize>>,
    pub quality: f32,
    pub strong: bool,
    whole: bool,
    picked: i64,
    score: f32,
}

fn stamp_of(path: &Path) -> Stamp {
    let meta = crate::vfs::metadata(path).ok();
    (meta.as_ref().and_then(|m| m.modified().ok()).unwrap_or(SystemTime::UNIX_EPOCH), meta.map_or(0, |m| m.len()))
}

/// A file read and parsed by `load_one`, ready to put in the lists.
enum Loaded {
    Day(jiff::civil::Date, Option<Day>),
    Note(PathBuf, Option<Note>),
    Gone(PathBuf, Option<Gone>),
}

/// What a page file in the vault is.
enum Kind {
    Day(Date),
    Note,
    Gone,
}

fn date_of(path: &Path) -> Option<Date> {
    (path.extension()? == "whorl").then(|| path.file_stem()?.to_str()?.parse().ok()).flatten()
}

/// `~/Documents/Journal`, or `~/Journal` for someone who doesn't keep a Documents folder.
pub fn default_folder() -> PathBuf {
    let home = rune::dirs::home().unwrap_or_default();
    let documents = home.join("Documents");
    if crate::vfs::is_dir(&documents) { documents.join("Journal") } else { home.join("Journal") }
}

/// "Today", "Yesterday", or the date.
pub fn name(date: Date) -> String {
    let now = today();
    if date == now {
        "Today".into()
    } else if now.yesterday().is_ok_and(|y| y == date) {
        "Yesterday".into()
    } else {
        long(date)
    }
}

/// "Monday, December 7", with the year when it isn't this one.
pub fn long(date: Date) -> String {
    let form = if date.year() == today().year() { "%A, %B %-d" } else { "%A, %B %-d, %Y" };
    date.strftime(form).to_string()
}

/// The day `query` names: "today", "yesterday", a weekday, "dec 3" or "2026-12-03".
pub fn named(query: &str) -> Option<Date> {
    let q = query.trim().to_lowercase();
    let now = today();
    match q.as_str() {
        "" => return None,
        "today" => return Some(now),
        "yesterday" => return now.yesterday().ok(),
        "tomorrow" => return now.tomorrow().ok(),
        _ => {}
    }
    if let Ok(date) = q.parse() {
        return Some(date);
    }
    if q.len() >= 3 {
        for back in 1..=7 {
            let day = now.checked_sub(back.days()).ok()?;
            if day.strftime("%A").to_string().to_lowercase().starts_with(&q) {
                return Some(day);
            }
        }
    }
    let (month, rest) = q.split_once(' ')?;
    let mut rest = rest.split([' ', ',']).filter(|r| !r.is_empty());
    let day: i8 = rest.next()?.parse().ok()?;
    let year: Option<i16> = rest.next().and_then(|y| y.parse().ok());
    if month.len() < 3 {
        return None;
    }
    let number = (1..=12).find(|&m| Date::new(2000, m, 1).is_ok_and(|d| d.strftime("%B").to_string().to_lowercase().starts_with(month)))?;
    if let Some(year) = year {
        return Date::new(year, number, day).ok();
    }
    // A bare date means the last one there was, which for the 29th of February can be years back.
    (0..=8).find_map(|back: i16| now.year().checked_sub(back).and_then(|y| Date::new(y, number, day).ok()).filter(|d| *d <= now))
}

/// Something that links to a page: the page, its name, and the line with the link in it.
pub struct Backlink {
    pub page: Page,
    pub name: String,
    pub line: String,
}

/// `source` with each `[[link]]` whose folded title is `key` pointing at `to` instead, or `None`
/// when there's no such link. A title that couldn't be a link is left for the writer to decide.
fn rewrite_links(source: &str, key: &str, to: &str) -> Option<String> {
    if format::wiki_len(&format!("[[{to}]]")).is_none() || !source.contains("[[") {
        return None;
    }
    let mut out = String::new();
    let mut at = 0;
    let mut changed = false;
    while let Some(i) = source[at..].find("[[") {
        let start = at + i;
        out.push_str(&source[at..start]);
        match format::wiki_len(&source[start..]) {
            Some(len) => {
                let inner = &source[start + 2..start + len - 2];
                // An alias or a heading after the title stays, pointing at the new name.
                let (target, rest) = match inner.find(['|', '#']) {
                    Some(i) => (&inner[..i], &inner[i..]),
                    None => (inner, ""),
                };
                if search::fold(target.trim()) == key {
                    out.push_str(&format!("[[{to}{rest}]]"));
                    changed = true;
                } else {
                    out.push_str(&source[start..start + len]);
                }
                at = start + len;
            }
            None => {
                out.push('[');
                at = start + 1;
            }
        }
    }
    out.push_str(&source[at..]);
    changed.then_some(out)
}

/// Writes beside the file and then swaps it in, so a crash never leaves half a day.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // Through a symlink to the file itself, so the swap doesn't replace the link.
    let path = crate::vfs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if let Some(folder) = path.parent() {
        crate::vfs::create_dir_all(folder)?;
    }
    let part = stage(&path, ".saving", bytes)?;
    crate::vfs::rename(&part, &path)
}

/// Writes `bytes` to a file beside `path`, with `ext` after its name, and the same permissions.
fn stage(path: &Path, ext: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(ext);
    let part = path.with_file_name(name);
    let written = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut file = crate::vfs::File::create(&part)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Ok(meta) = crate::vfs::metadata(path) {
            crate::vfs::set_permissions(&part, meta.permissions())?;
        }
        Ok(())
    })();
    if let Err(e) = written {
        let _ = crate::vfs::remove_file(&part);
        return Err(e);
    }
    Ok(part)
}

/// Throws away files that were written for a change that didn't happen.
fn discard(temps: &[PathBuf]) {
    for temp in temps {
        let _ = crate::vfs::remove_file(temp);
    }
}

/// `text` as it's kept: sealed under `key`, or as it is.
fn form(key: Option<&Key>, text: &str) -> Vec<u8> {
    match key {
        Some(key) => key.seal(text),
        None => text.as_bytes().to_vec(),
    }
}

/// Every page in the vault, in any folder of it, with links followed to their files.
fn pages_in(folder: &Path) -> Vec<PathBuf> {
    let mut found = vec![];
    let mut left = vec![folder.to_owned()];
    while let Some(dir) = left.pop() {
        for entry in crate::vfs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            // A folder reached through a link is not searched, as it could go round in circles.
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                left.push(path);
            } else if path.extension().is_some_and(|e| e == "whorl") && crate::vfs::is_file(&path) {
                found.push(crate::vfs::canonicalize(&path).unwrap_or(path));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_nights_belong_to_the_day_before() {
        let at = |s: &str| day_of(&s.parse::<ZonedDateTime>().unwrap()).to_string();
        assert_eq!(at("2026-12-08T03:59[America/New_York]"), "2026-12-07");
        assert_eq!(at("2026-12-08T04:00[America/New_York]"), "2026-12-08");
        // The night the clocks go back.
        assert_eq!(at("2026-11-01T03:30[America/New_York]"), "2026-10-31");
    }

    #[test]
    fn a_note_is_called_by_its_heading_or_its_file() {
        let of = |source: &'static str, file: &str| titled(source, Path::new(file));
        assert_eq!(of("# What is it: really?\n\nOne.\n", "x.whorl"), ("What is it: really?".into(), "\nOne.\n"));
        assert_eq!(of("One.\n", "Bread.whorl"), ("Bread".into(), "One.\n"));
        assert_eq!(of("One.\n", "Untitled 2.whorl"), (String::new(), "One.\n"));
        let file = |title| free(Path::new("/nowhere"), title, None).file_name().unwrap().to_str().unwrap().to_owned();
        assert_eq!(file("What is it: really?"), "What is it really.whorl");
        assert_eq!(file("../.."), "Untitled.whorl");
        assert_eq!(file(""), "Untitled.whorl");
    }

    #[test]
    fn days_can_be_named() {
        let now = today();
        assert_eq!(named("yesterday"), now.yesterday().ok());
        assert_eq!(named("2025-03-04").unwrap().to_string(), "2025-03-04");
        assert_eq!(named("mar 4, 2025").unwrap().to_string(), "2025-03-04");
        assert!(named("march 4").unwrap() <= now);
        assert!(named("monday").unwrap() < now);
        assert_eq!(named("walked"), None);
        assert_eq!(named("feb 31"), None);
    }

    #[test]
    fn stepping_between_days_skips_empty_ones_and_stops_at_today() {
        let now = today();
        let day = |n: i64| now.checked_sub(n.days()).unwrap();
        let mut j = Journal { folder: PathBuf::new(), days: BTreeMap::new(), notes: BTreeMap::new(), folders: BTreeSet::new(), deleted: BTreeMap::new(), stamps: BTreeMap::new(), seal: Seal::Plain };
        for n in [3, 9] {
            j.days.insert(day(n), Day::of(&Tree::parse("x")));
        }
        assert_eq!(j.beside(now, false), Some(day(3)));
        assert_eq!(j.beside(day(3), false), Some(day(9)));
        assert_eq!(j.beside(day(9), false), None);
        assert_eq!(j.beside(day(9), true), Some(day(3)));
        assert_eq!(j.beside(day(3), true), Some(now));
        assert_eq!(j.beside(now, true), None);
    }

    #[test]
    fn windows_device_names_are_not_file_names() {
        for title in ["con", "CON", "Con.txt", "prn", "aux", "nul", "com1", "COM9", "lpt1", "Lpt9", "con "] {
            assert_eq!(safe(title), UNTITLED, "{title}");
            assert_eq!(free(Path::new("/nowhere"), title, None).file_name().unwrap().to_str().unwrap(), "Untitled.whorl", "{title}");
        }
        // Only the whole first part is a device; these are ordinary names.
        assert_eq!(safe("console"), "console");
        assert_eq!(safe("com10"), "com10");
        assert_eq!(safe("auxiliary"), "auxiliary");
        assert_eq!(safe("conman"), "conman");
    }

    #[test]
    fn a_bare_leap_day_means_the_last_one_there_was() {
        let d = named("feb 29").expect("a leap day there was");
        assert_eq!((d.month(), d.day()), (2, 29));
        assert!(d <= today());
        assert!(today().until(d).map_or(false, |s| s.get_days() <= 366 * 8));
        // A year given is that year only, leap or not.
        assert_eq!(named("feb 29, 2023"), None);
        assert_eq!(named("feb 29, 2024").unwrap().to_string(), "2024-02-29");
    }

    #[test]
    fn renaming_a_link_keeps_its_alias_and_heading() {
        let key = search::fold("Old Lamp");
        let of = |source: &str| rewrite_links(source, &key, "New Lamp");
        assert_eq!(of("See [[Old Lamp]].").as_deref(), Some("See [[New Lamp]]."));
        assert_eq!(of("See [[Old Lamp|the lamp]].").as_deref(), Some("See [[New Lamp|the lamp]]."));
        assert_eq!(of("See [[Old Lamp#Top]].").as_deref(), Some("See [[New Lamp#Top]]."));
        assert_eq!(of("See [[ Old Lamp ]].").as_deref(), Some("See [[New Lamp]]."));
        assert_eq!(of("See [[Old Lampy]]."), None);
        assert_eq!(of("See [[Other]]."), None);
        assert_eq!(of("No links here."), None);
        assert_eq!(of("[[broken"), None);
    }

    #[test]
    fn words_are_what_has_a_letter_or_number_in_them() {
        assert_eq!(words("one — two 42 ..."), 3);
        assert_eq!(words("— * –"), 0);
        assert_eq!(words(""), 0);
    }
}
