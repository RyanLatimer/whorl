//! Whorl keeps itself up to date. It reads `latest.txt` from ryanlatimer.dev, and when that names
//! a newer version it downloads it and puts it in place of the one that's running, which the next
//! launch then is.
//!
//! Nothing is installed unless `latest.txt` is signed with a key that isn't on the site, and the
//! download is exactly the file it names. `tools/publish.sh` makes and signs it.
//!
//! The downloading and unpacking are done by tools that come with each system.

#[cfg(not(target_arch = "wasm32"))]
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Command, Stdio};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::Ordering;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::SystemTime;

#[cfg(not(target_arch = "wasm32"))]
use sha2::{Digest, Sha256};

#[cfg(not(target_arch = "wasm32"))]
const KEY: &str = "RWRIjN2vBZobboLX9oPyPMSfY6hYfK7I4Pqsdx9l62xZdKzW6rK/H2y6";
#[cfg(not(target_arch = "wasm32"))]
const SITE: &str = "https://ryanlatimer.dev/whorl";
pub const PAGE: &str = "https://ryanlatimer.dev/whorl#download";
#[cfg(not(target_arch = "wasm32"))]
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// An update that's been at it this long was cut off.
#[cfg(not(target_arch = "wasm32"))]
const STALE: Duration = Duration::from_secs(60 * 60);

/// The name of this system in `latest.txt`, where there's a download for it.
#[cfg(not(target_arch = "wasm32"))]
const SYSTEM: Option<&str> = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("macos")
} else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    Some("windows")
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("linux")
} else {
    None
};

/// Whether to look for updates by itself.
pub static ON: AtomicBool = AtomicBool::new(true);
/// A new version has been found, so there's nothing more to look for.
#[cfg(not(target_arch = "wasm32"))]
static FOUND: AtomicBool = AtomicBool::new(false);

pub enum News {
    /// It's in place, at this path, for the next launch.
    Ready(String, PathBuf),
    /// There's a new version, but this one can't be replaced where it is.
    Out(String),
    /// Asked for, and this is the newest.
    Current,
    /// Asked for, and it couldn't be found out.
    Failed,
}

/// This copy, once it's known to be one that can update itself.
#[cfg(not(target_arch = "wasm32"))]
struct Here {
    system: &'static str,
    target: PathBuf,
    tell: Box<dyn Fn(News) + Send + Sync>,
}

#[cfg(not(target_arch = "wasm32"))]
static HERE: OnceLock<Here> = OnceLock::new();

/// Looks now and every few hours, and tells `tell` once there's a new version. `tell` also hears
/// what `look_now` finds. In a browser there is no program to replace, so it never looks.
#[cfg(target_arch = "wasm32")]
pub fn start(_tell: impl Fn(News)) {}

#[cfg(not(target_arch = "wasm32"))]
pub fn start(tell: impl Fn(News) + Send + Sync + 'static) {
    // Read now: once it's been replaced, Linux no longer says where it was.
    let (Some(system), Ok(exe)) = (SYSTEM.filter(|_| !cfg!(debug_assertions)), std::env::current_exe()) else { return };
    // Something built here is replaced by building it again.
    if exe.ancestors().any(|p| p.file_name() == Some(OsStr::new("target"))) {
        return;
    }
    if HERE.set(Here { system, target: replaces(&exe), tell: Box::new(tell) }).is_err() {
        return;
    }
    let _ = std::thread::Builder::new().name("update".into()).spawn(|| {
        let Some(here) = HERE.get() else { return };
        clear(&staging(&here.target));
        while !FOUND.load(Ordering::Relaxed) {
            if ON.load(Ordering::Relaxed)
                && let Ok(Some(news)) = look(here.system, &here.target)
            {
                return (here.tell)(news);
            }
            std::thread::sleep(EVERY);
        }
    });
}

/// Whether this copy can look for updates: not one built here, or for a system with no download.
#[cfg(not(target_arch = "wasm32"))]
pub fn can() -> bool {
    HERE.get().is_some()
}

#[cfg(target_arch = "wasm32")]
pub fn can() -> bool {
    false
}

/// Looks once, now, whether or not it looks by itself, and tells what it found either way.
#[cfg(target_arch = "wasm32")]
pub fn look_now() {}

#[cfg(not(target_arch = "wasm32"))]
pub fn look_now() {
    let Some(here) = HERE.get() else { return };
    let _ = std::thread::Builder::new().name("update-check".into()).spawn(|| {
        let news = match look(here.system, &here.target) {
            Ok(Some(news)) => news,
            Ok(None) => News::Current,
            // The other look is putting it in place, and will say so.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return,
            Err(_) => News::Failed,
        };
        (here.tell)(news);
    });
}

/// What an update replaces: the program, or on a Mac the whole app it's in.
#[cfg(not(target_arch = "wasm32"))]
fn replaces(exe: &Path) -> PathBuf {
    exe.ancestors().find(|p| p.extension() == Some(OsStr::new("app"))).unwrap_or(exe).to_owned()
}

/// Where an update is got ready: next to what it replaces, so that putting it in place is a move.
#[cfg(not(target_arch = "wasm32"))]
fn staging(target: &Path) -> PathBuf {
    target.with_file_name(".whorl-update")
}

#[cfg(not(target_arch = "wasm32"))]
fn clear(staging: &Path) {
    let age = std::fs::metadata(staging).and_then(|m| m.modified()).map(|m| SystemTime::now().duration_since(m).unwrap_or_default());
    if age.is_ok_and(|a| a > STALE) {
        let _ = std::fs::remove_dir_all(staging);
    }
}

/// Anything that goes wrong on the way is worth another go later, so it's only an error.
#[cfg(not(target_arch = "wasm32"))]
fn look(system: &str, target: &Path) -> io::Result<Option<News>> {
    let list = String::from_utf8(get("latest.txt", None)?).map_err(io::Error::other)?;
    let signature = String::from_utf8(get("latest.txt.minisig", None)?).map_err(io::Error::other)?;
    let Some(new) = newer(&list, &signature, KEY, system, env!("CARGO_PKG_VERSION"))? else { return Ok(None) };
    let staging = staging(target);
    clear(&staging);
    let found = |news| {
        FOUND.store(true, Ordering::Relaxed);
        Ok(Some(news))
    };
    match std::fs::create_dir(&staging) {
        Ok(()) => {}
        // Another window is already doing it.
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
        Err(_) => return found(News::Out(new.version)),
    }
    let archive = staging.join(&new.file);
    let got = get(&new.file, Some(&archive)).and_then(|_| check(&archive, &new.sha256));
    let done = got.map(|()| install(&archive, &staging, target));
    // On Windows the old program is in there, still running. It goes at a later launch.
    let _ = std::fs::remove_dir_all(&staging);
    found(match done? {
        Ok(()) => News::Ready(new.version, target.to_owned()),
        Err(_) => News::Out(new.version),
    })
}

#[derive(Debug, PartialEq)]
#[cfg(not(target_arch = "wasm32"))]
struct New {
    version: String,
    file: String,
    sha256: String,
}

/// What `list` has for `system`, if it's signed and newer than `now`. It's a line for the version
/// and then one for each system: `linux <sha256> <file>`.
#[cfg(not(target_arch = "wasm32"))]
fn newer(list: &str, signature: &str, key: &str, system: &str, now: &str) -> io::Result<Option<New>> {
    let key = minisign_verify::PublicKey::from_base64(key).map_err(io::Error::other)?;
    let signature = minisign_verify::Signature::decode(signature).map_err(io::Error::other)?;
    key.verify(list.as_bytes(), &signature, false).map_err(io::Error::other)?;
    let line = |name: &str| list.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(' '));
    let bad = || io::Error::other("latest.txt doesn't read right");
    let version = line("version").ok_or_else(bad)?;
    let number = |v: &str| v.split('.').map(|n| n.parse::<u32>().ok()).collect::<Option<Vec<_>>>().filter(|v| v.len() == 3);
    if number(version).ok_or_else(bad)? <= number(now).ok_or_else(bad)? {
        return Ok(None);
    }
    let (sha256, file) = line(system).and_then(|l| l.split_once(' ')).ok_or_else(bad)?;
    let plain = file.starts_with("whorl-") && file.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !plain {
        return Err(bad());
    }
    Ok(Some(New { version: version.into(), file: file.into(), sha256: sha256.into() }))
}

#[cfg(not(target_arch = "wasm32"))]
fn check(file: &Path, sha256: &str) -> io::Result<()> {
    let hash: String = Sha256::digest(std::fs::read(file)?).iter().map(|b| format!("{b:02x}")).collect();
    if hash == sha256 { Ok(()) } else { Err(io::Error::other("the download isn't the one that was signed")) }
}

/// One of the tools that come with Windows, or what it's called elsewhere.
#[cfg(not(target_arch = "wasm32"))]
fn tool(name: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let root = std::env::var_os("SystemRoot").map_or(PathBuf::from(r"C:\Windows"), PathBuf::from);
        let mut c = Command::new(root.join("System32").join(format!("{name}.exe")));
        c.creation_flags(CREATE_NO_WINDOW);
        c
    }
    #[cfg(not(windows))]
    Command::new(name)
}

#[cfg(not(target_arch = "wasm32"))]
fn run(c: &mut Command) -> io::Result<Vec<u8>> {
    let out = c.stdin(Stdio::null()).stderr(Stdio::null()).output()?;
    if out.status.success() { Ok(out.stdout) } else { Err(io::Error::other(format!("{:?} ended with {}", c.get_program(), out.status))) }
}

/// A file from the site, to `to` or as it is.
#[cfg(not(target_arch = "wasm32"))]
fn get(file: &str, to: Option<&Path>) -> io::Result<Vec<u8>> {
    let mut c = tool("curl");
    c.args(["--disable", "--fail", "--silent", "--location", "--proto", "=https", "--max-time", "900", "--max-filesize", "200000000"]);
    if let Some(to) = to {
        c.arg("--output").arg(to);
    }
    run(c.arg(format!("{SITE}/{file}")))
}

/// Unpacks `archive` in `staging` and swaps what's in it with `target`.
#[cfg(not(target_arch = "wasm32"))]
fn install(archive: &Path, staging: &Path, target: &Path) -> io::Result<()> {
    let (out, old) = (staging.join("new"), staging.join("old"));
    std::fs::create_dir(&out)?;
    if cfg!(target_os = "macos") {
        run(tool("/usr/bin/ditto").args(["-x", "-k"]).arg(archive).arg(&out))?;
    } else {
        run(tool("tar").arg("-xf").arg(archive).arg("-C").arg(&out))?;
    }
    let new = out.join(if cfg!(target_os = "macos") { "Whorl.app" } else if cfg!(windows) { "Whorl.exe" } else { "whorl-linux/whorl" });
    if !new.exists() {
        return Err(io::Error::other("the download has no program in it"));
    }
    // A program that's running can be moved aside on every system, but not always written over.
    std::fs::rename(target, &old)?;
    std::fs::rename(&new, target).inspect_err(|_| {
        let _ = std::fs::rename(&old, target);
    })
}

/// Starts the new version once this one has gone. `Tx::relaunch` would look for this one's file,
/// which on Linux isn't there any more.
#[cfg(target_os = "linux")]
pub fn relaunch(program: &Path, tx: &mut rune::Tx) -> io::Result<()> {
    let mut c = Command::new(program);
    c.args(std::env::args_os().skip(1)).env("RUNE_RELAUNCH_AFTER", std::process::id().to_string());
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    tx.quit();
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn relaunch(_: &Path, tx: &mut rune::Tx) -> io::Result<()> {
    tx.relaunch();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Signed with a key made for this test and thrown away.
    const TEST_KEY: &str = "RWTjbkMPS0/k+mLkEvmW9f3cLjHDcyZPI+W0vfbymCgbeK3uyYqPcZnO";
    const LIST: &str = "version 0.10.0\nlinux abc whorl-linux.tar.xz\nwindows abc ../whorl-x.zip\n";
    const SIGNATURE: &str = "untrusted comment: signature from rsign secret key\nRUTjbkMPS0/k+gy6bXQsXJyEhpwZem2v/3y6tKxXGLU2u+Bi0w1PEJO+PWE9GHiXlppoDmHI+XrP3GdGDHoczW/uOytFv5Ve8QU=\ntrusted comment: timestamp:1796785565	file:/tmp/tmp.EjcHJwJf7R/l	prehashed\ny9xXVLHxriXSJ4QyyOypa907Oa9kBBNdAg/eeCP1rx9N71rcvaBX6zPrf5oWrXxl+fzleSk8O1ToHRp/s8ifDA==\n";

    #[test]
    fn only_a_newer_signed_version_will_do() {
        let of = |list: &str, system, now| newer(list, SIGNATURE, TEST_KEY, system, now);
        let new = New { version: "0.10.0".into(), file: "whorl-linux.tar.xz".into(), sha256: "abc".into() };
        assert_eq!(of(LIST, "linux", "0.9.9").unwrap(), Some(new));
        assert_eq!(of(LIST, "linux", "0.10.0").unwrap(), None);
        assert_eq!(of(LIST, "linux", "1.0.0").unwrap(), None);
        assert!(of(LIST, "windows", "0.9.9").is_err() && of(LIST, "plan9", "0.9.9").is_err());
        assert!(of(&LIST.replace("abc", "abd"), "linux", "0.9.9").is_err());
        assert!(newer(LIST, SIGNATURE, KEY, "linux", "0.9.9").is_err());
    }

    /// With the same kind of archive, and the same tools, as a real one.
    #[test]
    fn an_update_takes_the_place_of_what_was_there() {
        let dir = std::env::temp_dir().join(format!("whorl-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let staging = dir.join(".whorl-update");
        std::fs::create_dir_all(&staging).unwrap();
        let (inside, archive, target, pack) = if cfg!(target_os = "macos") {
            ("Whorl.app/Contents/MacOS/whorl", "a.zip", "Whorl.app", ["/usr/bin/ditto", "-c", "-k", "--keepParent", "Whorl.app", "a.zip"].as_slice())
        } else if cfg!(windows) {
            ("Whorl.exe", "a.zip", "Mine.exe", ["tar", "-acf", "a.zip", "Whorl.exe"].as_slice())
        } else {
            ("whorl-linux/whorl", "a.tar.xz", "whorl", ["tar", "-cJf", "a.tar.xz", "whorl-linux"].as_slice())
        };
        let put = |path: &Path, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let from = dir.join("from");
        put(&from.join(inside), "new");
        run(tool(pack[0]).args(&pack[1..]).current_dir(&from)).unwrap();
        let target = dir.join(target);
        let program = if cfg!(target_os = "macos") { target.join("Contents/MacOS/whorl") } else { target.clone() };
        put(&program, "old");
        assert_eq!(replaces(&program), target);
        // One that can't be unpacked changes nothing.
        put(&staging.join("bad"), "not an archive");
        assert!(install(&staging.join("bad"), &staging, &target).is_err());
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "old");
        std::fs::remove_dir_all(staging.join("new")).unwrap();
        install(&from.join(archive), &staging, &target).unwrap();
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "new");
        assert!(check(&program, "11507a0e2f5e69d5dfa40a62a1bd7b6ee57e6bcd85c67c9b8431b36fff21c437").is_ok() && check(&program, "0").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
