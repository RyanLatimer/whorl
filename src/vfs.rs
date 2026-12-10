//! Files, as the journal and sync read and write them. On desktop it's the folder on disk. In a
//! browser there's no folder, so on wasm32 it's memory, backed by IndexedDB (see web.rs):
//! an empty vault that sync fills from the server and writes back to. Every path is a
//! path in that one in-memory tree.

#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

/// When it is now. std's clock doesn't run on wasm32-unknown-unknown, so there jiff's own clock
/// (the browser's, with its `js` feature) is asked instead.
pub fn now() -> std::time::SystemTime {
    #[cfg(target_arch = "wasm32")]
    {
        std::time::SystemTime::try_from(jiff::Timestamp::now()).unwrap_or(std::time::SystemTime::UNIX_EPOCH)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub type Metadata = std::fs::Metadata;
#[cfg(not(target_arch = "wasm32"))]
pub type DirEntry = std::fs::DirEntry;
#[cfg(not(target_arch = "wasm32"))]
pub type FileType = std::fs::FileType;
#[cfg(not(target_arch = "wasm32"))]
pub type Permissions = std::fs::Permissions;
#[cfg(not(target_arch = "wasm32"))]
pub type ReadDir = std::fs::ReadDir;
#[cfg(not(target_arch = "wasm32"))]
pub type File = std::fs::File;

#[cfg(not(target_arch = "wasm32"))]
pub fn read(path: impl AsRef<Path>) -> std::io::Result<Vec<u8>> {
    std::fs::read(path)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn read_to_string(path: impl AsRef<Path>) -> std::io::Result<String> {
    std::fs::read_to_string(path)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn create_dir(path: impl AsRef<Path>) -> std::io::Result<()> {
    std::fs::create_dir(path)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn create_dir_all(path: impl AsRef<Path>) -> std::io::Result<()> {
    std::fs::create_dir_all(path)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn remove_file(path: impl AsRef<Path>) -> std::io::Result<()> {
    std::fs::remove_file(path)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn remove_dir(path: impl AsRef<Path>) -> std::io::Result<()> {
    std::fs::remove_dir(path)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn remove_dir_all(path: impl AsRef<Path>) -> std::io::Result<()> {
    std::fs::remove_dir_all(path)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> std::io::Result<()> {
    std::fs::rename(from, to)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> std::io::Result<u64> {
    std::fs::copy(from, to)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn metadata(path: impl AsRef<Path>) -> std::io::Result<Metadata> {
    std::fs::metadata(path)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn read_dir(path: impl AsRef<Path>) -> std::io::Result<ReadDir> {
    std::fs::read_dir(path)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn set_permissions(path: impl AsRef<Path>, permissions: Permissions) -> std::io::Result<()> {
    std::fs::set_permissions(path, permissions)
}
#[cfg(not(target_arch = "wasm32"))]
pub fn exists(path: &Path) -> bool {
    path.exists()
}
#[cfg(not(target_arch = "wasm32"))]
pub fn is_dir(path: &Path) -> bool {
    path.is_dir()
}
#[cfg(not(target_arch = "wasm32"))]
pub fn is_file(path: &Path) -> bool {
    path.is_file()
}
#[cfg(not(target_arch = "wasm32"))]
pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
    std::fs::canonicalize(path)
}

// ---- in memory, on wasm32 ----

#[cfg(target_arch = "wasm32")]
mod mem {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};
    use std::io::{Error, ErrorKind, Read, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    pub struct Tree {
        pub files: BTreeMap<String, (Vec<u8>, SystemTime)>,
        pub dirs: BTreeSet<String>,
        last_stamp: SystemTime,
    }

    thread_local! {
        static TREE: RefCell<Tree> = RefCell::new(Tree { files: BTreeMap::new(), dirs: BTreeSet::new(), last_stamp: SystemTime::UNIX_EPOCH });
    }

    fn not_found() -> Error {
        Error::new(ErrorKind::NotFound, "no such file in the vault")
    }

    /// `path` as a key: `/` between parts, `.` and `..` settled, no leading slash. Settling `..`
    /// by popping is what a real folder does with it too.
    fn key(path: impl AsRef<Path>) -> String {
        let lossy = path.as_ref().to_string_lossy();
        let mut parts: Vec<&str> = vec![];
        for part in lossy.split('/') {
            match part {
                "" | "." => {}
                ".." => drop(parts.pop()),
                part => parts.push(part),
            }
        }
        parts.join("/")
    }

    fn with<R>(f: impl FnOnce(&mut Tree) -> R) -> R {
        TREE.with(|tree| f(&mut tree.borrow_mut()))
    }

    fn ensure_parents(tree: &mut Tree, key: &str) {
        let mut at = String::new();
        let parts: Vec<&str> = key.split('/').collect();
        for part in &parts[..parts.len().saturating_sub(1)] {
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(part);
            tree.dirs.insert(at.clone());
        }
    }

    fn stamp(tree: &mut Tree) -> SystemTime {
        // A later write gets a later stamp, even within the same tick, so a changed file never
        // looks unchanged to the journal's watch.
        let at = crate::vfs::now().max(tree.last_stamp + Duration::from_micros(1));
        tree.last_stamp = at;
        at
    }

    fn put(tree: &mut Tree, key: &str, bytes: &[u8]) {
        ensure_parents(tree, key);
        let at = stamp(tree);
        tree.files.insert(key.to_owned(), (bytes.to_vec(), at));
        crate::web::persist_file(key, bytes, at);
    }

    /// One file or folder of the tree, as stored for the browser (see web.rs).
    pub struct Stored {
        pub path: String,
        /// Nothing for a folder.
        pub bytes: Option<Vec<u8>>,
        pub modified: SystemTime,
    }

    /// Replaces the tree with a stored one (at startup, before anything is written).
    pub fn restore(stored: &[Stored]) {
        with(|tree| {
            tree.files.clear();
            tree.dirs.clear();
            for entry in stored {
                match &entry.bytes {
                    Some(bytes) => {
                        ensure_parents(tree, &entry.path);
                        tree.files.insert(entry.path.clone(), (bytes.clone(), entry.modified));
                        tree.last_stamp = tree.last_stamp.max(entry.modified);
                    }
                    None => {
                        tree.dirs.insert(entry.path.clone());
                    }
                }
            }
        });
    }

    pub struct Permissions;
    #[derive(Clone, Copy)]
    pub struct FileType {
        dir: bool,
    }
    impl FileType {
        pub fn is_dir(&self) -> bool {
            self.dir
        }
        pub fn is_file(&self) -> bool {
            !self.dir
        }
        pub fn is_symlink(&self) -> bool {
            false
        }
    }

    pub struct Metadata {
        modified: SystemTime,
        len: u64,
        dir: bool,
    }
    impl Metadata {
        pub fn modified(&self) -> std::io::Result<SystemTime> {
            Ok(self.modified)
        }
        pub fn len(&self) -> u64 {
            self.len
        }
        pub fn is_dir(&self) -> bool {
            self.dir
        }
        pub fn permissions(&self) -> Permissions {
            Permissions
        }
    }

    pub struct DirEntry {
        path: PathBuf,
        dir: bool,
    }
    impl DirEntry {
        pub fn path(&self) -> PathBuf {
            self.path.clone()
        }
        pub fn file_name(&self) -> std::ffi::OsString {
            self.path.file_name().unwrap_or_default().to_owned()
        }
        pub fn file_type(&self) -> std::io::Result<FileType> {
            Ok(FileType { dir: self.dir })
        }
    }

    pub struct ReadDir {
        entries: std::vec::IntoIter<std::io::Result<DirEntry>>,
    }
    impl Iterator for ReadDir {
        type Item = std::io::Result<DirEntry>;
        fn next(&mut self) -> Option<Self::Item> {
            self.entries.next()
        }
    }

    pub struct File {
        key: String,
        bytes: Vec<u8>,
        pos: u64,
        writable: bool,
    }
    impl File {
        pub fn create(path: &Path) -> std::io::Result<File> {
            let key = key(path);
            with(|tree| put(tree, &key, b""));
            Ok(File { key, bytes: vec![], pos: 0, writable: true })
        }
        pub fn open(path: &Path) -> std::io::Result<File> {
            let key = key(path);
            let bytes = with(|tree| tree.files.get(&key).map(|(b, _)| b.clone())).ok_or_else(not_found)?;
            Ok(File { key, bytes, pos: 0, writable: false })
        }
        pub fn sync_all(&self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Read for File {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let at = self.pos as usize;
            if at >= self.bytes.len() {
                return Ok(0);
            }
            let n = out.len().min(self.bytes.len() - at);
            out[..n].copy_from_slice(&self.bytes[at..at + n]);
            self.pos += n as u64;
            Ok(n)
        }
    }
    impl Write for File {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if !self.writable {
                return Err(Error::new(ErrorKind::InvalidInput, "opened for reading"));
            }
            let at = self.pos as usize;
            if at + data.len() > self.bytes.len() {
                self.bytes.resize(at + data.len(), 0);
            }
            self.bytes[at..at + data.len()].copy_from_slice(data);
            self.pos += data.len() as u64;
            let (key, bytes) = (self.key.clone(), self.bytes.clone());
            with(|tree| put(tree, &key, &bytes));
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Seek for File {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            let len = self.bytes.len() as i64;
            let at = match to {
                SeekFrom::Start(n) => n as i64,
                SeekFrom::Current(n) => self.pos as i64 + n,
                SeekFrom::End(n) => len + n,
            };
            if at < 0 {
                return Err(Error::new(ErrorKind::InvalidInput, "before the start"));
            }
            self.pos = at as u64;
            Ok(self.pos)
        }
    }

    pub fn read(path: impl AsRef<Path>) -> std::io::Result<Vec<u8>> {
        let key = key(path);
        with(|tree| tree.files.get(&key).map(|(b, _)| b.clone())).ok_or_else(not_found)
    }
    pub fn read_to_string(path: impl AsRef<Path>) -> std::io::Result<String> {
        String::from_utf8(read(path)?).map_err(|e| Error::new(ErrorKind::InvalidData, e))
    }
    pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
        let key = key(path);
        with(|tree| put(tree, &key, bytes.as_ref()));
        Ok(())
    }
    pub fn create_dir(path: impl AsRef<Path>) -> std::io::Result<()> {
        create_dir_all(path)
    }
    pub fn create_dir_all(path: impl AsRef<Path>) -> std::io::Result<()> {
        let key = key(path);
        with(|tree| {
            let mut at = String::new();
            for part in key.split('/').filter(|p| !p.is_empty()) {
                if !at.is_empty() {
                    at.push('/');
                }
                at.push_str(part);
                if tree.dirs.insert(at.clone()) {
                    crate::web::persist_dir(&at);
                }
            }
            if key.is_empty() {
                tree.dirs.insert(key);
            }
        });
        Ok(())
    }
    pub fn remove_file(path: impl AsRef<Path>) -> std::io::Result<()> {
        let key = key(path);
        with(|tree| tree.files.remove(&key)).map(|_| crate::web::persist_delete(&key)).ok_or_else(not_found)
    }
    pub fn remove_dir(path: impl AsRef<Path>) -> std::io::Result<()> {
        let key = key(path);
        let prefix = format!("{key}/");
        // Keys under a prefix sit together in sorted order: look there, not everywhere.
        let busy = with(|tree| {
            tree.files.range(prefix.clone()..).next().is_some_and(|(k, _)| k.starts_with(&prefix))
                || tree.dirs.range(prefix.clone()..).next().is_some_and(|d| d.starts_with(&prefix))
        });
        if busy {
            return Err(Error::new(ErrorKind::DirectoryNotEmpty, "the folder isn't empty"));
        }
        if with(|tree| tree.dirs.remove(&key)) {
            crate::web::persist_delete(&key);
        }
        Ok(())
    }
    pub fn remove_dir_all(path: impl AsRef<Path>) -> std::io::Result<()> {
        let key = key(path);
        let prefix = format!("{key}/");
        let gone: Vec<String> = with(|tree| {
            let mut gone: Vec<String> = vec![];
            if tree.files.contains_key(&key) {
                gone.push(key.clone());
            }
            gone.extend(tree.files.range(prefix.clone()..).take_while(|(k, _)| k.starts_with(&prefix)).map(|(k, _)| k.clone()));
            if tree.dirs.contains(&key) {
                gone.push(key.clone());
            }
            gone.extend(tree.dirs.range(prefix.clone()..).take_while(|d| d.starts_with(&prefix)).cloned());
            tree.files.retain(|k, _| k != &key && !k.starts_with(&prefix));
            tree.dirs.retain(|d| d != &key && !d.starts_with(&prefix));
            gone
        });
        for path in &gone {
            crate::web::persist_delete(path);
        }
        Ok(())
    }
    pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> std::io::Result<()> {
        let (a, b) = (key(from), key(to));
        if a == b {
            return Ok(());
        }
        with(|tree| {
            ensure_parents(tree, &b);
            if let Some((bytes, _)) = tree.files.remove(&a) {
                let at = stamp(tree);
                crate::web::persist_delete(&a);
                crate::web::persist_file(&b, &bytes, at);
                tree.files.insert(b.clone(), (bytes, at));
                return true;
            }
            // A folder moves with everything in it.
            let prefix = format!("{a}/");
            let moved: Vec<String> = tree.files.range(prefix.clone()..).take_while(|(k, _)| k.starts_with(&prefix)).map(|(k, _)| k.clone()).collect();
            if moved.is_empty() && !tree.dirs.contains(&a) {
                return false;
            }
            for k in moved {
                let (bytes, at) = tree.files.remove(&k).unwrap();
                let there = format!("{b}{}", &k[a.len()..]);
                crate::web::persist_delete(&k);
                crate::web::persist_file(&there, &bytes, at);
                tree.files.insert(there, (bytes, at));
            }
            let mut dirs: Vec<String> = vec![];
            if tree.dirs.contains(&a) {
                dirs.push(a.clone());
            }
            dirs.extend(tree.dirs.range(prefix.clone()..).take_while(|d| d.starts_with(&prefix)).cloned());
            for d in dirs {
                tree.dirs.remove(&d);
                let there = format!("{b}{}", &d[a.len()..]);
                crate::web::persist_delete(&d);
                crate::web::persist_dir(&there);
                tree.dirs.insert(there);
            }
            true
        })
        .then_some(())
        .ok_or_else(not_found)
    }
    pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> std::io::Result<u64> {
        let bytes = read(from)?;
        write(to, &bytes)?;
        Ok(bytes.len() as u64)
    }
    pub fn metadata(path: impl AsRef<Path>) -> std::io::Result<Metadata> {
        let key = key(path);
        with(|tree| {
            if let Some((bytes, at)) = tree.files.get(&key) {
                return Some(Metadata { modified: *at, len: bytes.len() as u64, dir: false });
            }
            if key.is_empty() || tree.dirs.contains(&key) || tree.files.range(format!("{key}/")..).next().is_some_and(|(k, _)| k.starts_with(&format!("{key}/"))) {
                return Some(Metadata { modified: SystemTime::UNIX_EPOCH, len: 0, dir: true });
            }
            None
        })
        .ok_or_else(not_found)
    }
    pub fn read_dir(path: impl AsRef<Path>) -> std::io::Result<ReadDir> {
        let path = path.as_ref();
        let key = key(path);
        let prefix = if key.is_empty() { String::new() } else { format!("{key}/") };
        let mut names: BTreeMap<String, bool> = BTreeMap::new();
        with(|tree| {
            // Only keys under this prefix, which sit together in sorted order.
            let add = |k: &str, is_dir_key: bool, names: &mut BTreeMap<String, bool>| {
                let Some(rest) = k.strip_prefix(&prefix) else { return };
                if rest.is_empty() {
                    return;
                }
                let (name, dir) = match rest.split_once('/') {
                    Some((name, _)) => (name, true),
                    None => (rest, is_dir_key),
                };
                let slot = names.entry(name.to_owned()).or_default();
                *slot |= dir;
            };
            for k in tree.files.range(prefix.clone()..).take_while(|(k, _)| k.starts_with(&prefix)).map(|(k, _)| k.as_str()) {
                let dir = tree.dirs.contains(k);
                add(k, dir, &mut names);
            }
            for k in tree.dirs.range(prefix.clone()..).take_while(|d| d.starts_with(&prefix)).map(String::as_str) {
                add(k, true, &mut names);
            }
        });
        if names.is_empty() && !key.is_empty() && metadata(path).is_err() {
            return Err(not_found());
        }
        let entries = names
            .into_iter()
            .map(|(name, dir)| Ok(DirEntry { path: path.join(name), dir }))
            .collect::<Vec<_>>();
        Ok(ReadDir { entries: entries.into_iter() })
    }
    pub fn set_permissions(_path: impl AsRef<Path>, _permissions: Permissions) -> std::io::Result<()> {
        Ok(())
    }
    pub fn exists(path: &Path) -> bool {
        metadata(path).is_ok()
    }
    pub fn is_dir(path: &Path) -> bool {
        metadata(path).is_ok_and(|m| m.dir)
    }
    pub fn is_file(path: &Path) -> bool {
        metadata(path).is_ok_and(|m| !m.dir)
    }
    pub fn canonicalize(path: &Path) -> std::io::Result<PathBuf> {
        if metadata(path).is_err() {
            return Err(not_found());
        }
        let rooted = path.is_absolute();
        let key = key(path);
        Ok(if rooted { PathBuf::from(format!("/{key}")) } else { PathBuf::from(key) })
    }

}

#[cfg(target_arch = "wasm32")]
pub use mem::{DirEntry, File, FileType, Metadata, Permissions, ReadDir, Stored};
#[cfg(target_arch = "wasm32")]
pub use mem::{
    canonicalize, copy, create_dir, create_dir_all, exists, is_dir, is_file, metadata, read, read_dir, read_to_string,
    remove_dir, remove_dir_all, remove_file, rename, restore, set_permissions, write,
};
