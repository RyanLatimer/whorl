//! Encryption and the lock, driven as a person drives them: the palette, the keys and the dialogs,
//! with no window.

use std::path::PathBuf;

use rune::{Env, Key, KeyEvent, Mods, Runtime, prefs::Prefs};
use whorl::app::{App, Go, Page};
use whorl::journal::{Journal, today};
use whorl::seal::is_sealed;

const WORDS: &str = "Walked to work the long way today.\n";
const PASS: &str = "correct horse";

struct Window {
    rt: Runtime<App>,
    folder: PathBuf,
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Window {
    /// A vault with `files` in it (paths relative to it, `TODAY` standing for today's date), opened
    /// on today.
    fn new(name: &str, files: &[(&str, &str)]) -> Window {
        let folder = std::env::temp_dir().join(format!("whorl-lock-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        for (path, text) in files {
            let path = folder.join(path.replace("TODAY", &today().to_string()));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let app = whorl::program(|| App::new(Prefs::memory(), PathBuf::from("/nowhere")));
        let mut rt = app.headless_runtime((1400.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let f = folder.clone();
        rt.update(move |s, tx| {
            *s = App::new(Prefs::memory(), f);
            s.page = Page::File("/nowhere/else".into());
            s.go(Page::Day(today()), tx);
        });
        let mut w = Window { rt, folder };
        w.settle();
        w
    }

    /// The vault again, as it is when the app starts up.
    fn reopen(&mut self) {
        let f = self.folder.clone();
        self.rt.update(move |s, tx| {
            *s = App::new(Prefs::memory(), f);
            s.arrive(tx);
        });
        self.settle();
    }

    fn today_file(&self) -> PathBuf {
        self.folder.join(format!("{}.whorl", today()))
    }

    fn settle(&mut self) {
        for _ in 0..60 {
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn key(&mut self, key: Key, mods: Mods) {
        self.rt.key(KeyEvent { key, mods });
        self.rt.frame(1.0 / 60.0);
        self.rt.frame(1.0 / 60.0);
    }

    fn press(&mut self, key: Key) {
        self.key(key, Mods::default());
    }

    fn ctrl(&mut self, c: char) {
        self.key(Key::Command(c), Mods { cmd: true, ctrl: true, ..Mods::default() });
    }

    /// Types, with `\n` for Enter.
    fn write(&mut self, words: &str) {
        for c in words.chars() {
            self.press(match c {
                '\n' => Key::Enter,
                c => Key::Text(c.into()),
            });
        }
    }

    /// Runs what the palette finds for `words`, which is its first offer.
    fn command(&mut self, words: &str) {
        self.ctrl('k');
        self.write(words);
        self.press(Key::Enter);
    }

    fn locked(&self) -> bool {
        self.rt.state.journal.is_locked()
    }

    fn encrypted(&self) -> bool {
        self.rt.state.journal.is_encrypted()
    }

    /// The lock screen's passphrase, typed and submitted.
    fn unlock_with(&mut self, passphrase: &str) {
        self.write(passphrase);
        self.press(Key::Enter);
        self.settle();
    }
}

/// A vault with today's writing and a note, encrypted with `PASS` through the palette.
fn encrypted_window(name: &str) -> Window {
    let mut w = Window::new(name, &[("TODAY.whorl", WORDS), ("Notes/Bread.whorl", "# Bread\n\nFlour and water, slowly.\n")]);
    w.command("encrypt");
    w.write(PASS);
    w.press(Key::Enter);
    w.write(PASS);
    w.press(Key::Enter);
    w.settle();
    assert!(w.encrypted() && !w.locked(), "the vault is open once it's encrypted");
    w
}

#[test]
fn encrypting_seals_every_page_and_says_so_in_the_lock_file() {
    let w = encrypted_window("seal");
    let day = std::fs::read(w.today_file()).unwrap();
    assert!(is_sealed(&day));
    assert!(!String::from_utf8_lossy(&day).contains("Walked"), "no plain words on disk");
    let note = std::fs::read(w.folder.join("Notes/Bread.whorl")).unwrap();
    assert!(is_sealed(&note));
    assert!(w.folder.join(".whorl-lock").is_file());
    // Nothing is left over from the change.
    let stray = std::fs::read_dir(&w.folder).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains("converting"));
    assert!(!stray);
}

#[test]
fn an_encrypted_vault_opens_locked_and_shows_nothing() {
    let mut w = encrypted_window("locked-start");
    w.reopen();
    assert!(w.locked());
    assert!(w.rt.state.journal.days.is_empty() && w.rt.state.journal.notes.is_empty());
    assert!(w.rt.find("unlock-field").is_some(), "the lock screen asks for the passphrase");
}

#[test]
fn the_passphrase_opens_the_vault_and_a_wrong_one_does_not() {
    let mut w = encrypted_window("unlock");
    w.reopen();
    w.unlock_with("correct horses");
    assert!(w.locked(), "a wrong passphrase doesn't open it");
    assert!(w.rt.state.unlock_wrong);
    assert!(w.rt.state.tree.source().is_empty(), "and nothing of the page is shown");
    w.unlock_with(PASS);
    assert!(!w.locked());
    assert_eq!(w.rt.state.tree.source(), WORDS);
}

#[test]
fn a_locked_app_keeps_nothing_in_memory() {
    let mut w = encrypted_window("forget");
    w.write("Something new");
    w.ctrl('l');
    assert!(w.locked());
    assert!(w.rt.state.tree.source().is_empty());
    assert!(w.rt.state.journal.notes.is_empty());
    assert!(w.rt.state.me.is_none());
}

#[test]
fn ctrl_l_locks_and_search_and_the_sidebar_work_once_open() {
    let mut w = encrypted_window("search");
    w.ctrl('l');
    assert!(w.locked());
    w.unlock_with(PASS);
    assert!(w.rt.state.journal.days.contains_key(&today()), "the day is listed again");
    assert!(w.rt.state.journal.notes.values().any(|n| n.name() == "Bread"), "so is the note");
    w.ctrl('k');
    w.write("flour");
    let found = w.rt.state.palette.as_ref().is_some_and(|p| p.offers.iter().any(|o| matches!(&o.go, Go::Block(Page::Note(n), ..) if n.ends_with("Bread.whorl"))));
    assert!(found, "search finds the note's writing once it's open");
}

#[test]
fn going_quiet_locks_the_vault() {
    let mut w = encrypted_window("idle");
    w.reopen();
    w.unlock_with(PASS);
    assert!(!w.locked());
    // Less than ten minutes is nothing.
    w.rt.frame(500.0);
    assert!(!w.locked());
    w.rt.frame(120.0);
    assert!(w.locked(), "ten minutes without a key or the pointer locks it");
    assert_eq!(w.rt.state.locked_why, Some("Locked after ten minutes away."));
}

#[test]
fn typing_keeps_the_vault_open() {
    let mut w = encrypted_window("busy");
    w.reopen();
    w.unlock_with(PASS);
    for _ in 0..12 {
        w.rt.frame(50.0);
        w.press(Key::Text("x".into()));
    }
    assert!(!w.locked());
}

#[test]
fn turning_encryption_off_writes_plain_pages_again() {
    let mut w = encrypted_window("plain-again");
    w.command("turn off encryption");
    w.press(Key::Enter);
    w.settle();
    assert!(!w.encrypted());
    let day = std::fs::read_to_string(w.today_file()).unwrap();
    assert_eq!(day, WORDS);
    assert_eq!(std::fs::read_to_string(w.folder.join("Notes/Bread.whorl")).unwrap(), "# Bread\n\nFlour and water, slowly.\n");
    assert!(!w.folder.join(".whorl-lock").exists());
}

#[test]
fn a_passphrase_that_is_too_short_is_refused() {
    let mut w = Window::new("short", &[("TODAY.whorl", WORDS)]);
    w.command("encrypt");
    w.write("short");
    w.press(Key::Enter);
    w.write("short");
    w.press(Key::Enter);
    w.settle();
    assert!(!w.encrypted(), "nothing is encrypted");
    assert!(w.rt.state.vault.is_some(), "the dialog stays open to try again");
    assert_eq!(std::fs::read_to_string(w.today_file()).unwrap(), WORDS);
}

#[test]
fn a_passphrase_typed_differently_the_second_time_is_refused() {
    let mut w = Window::new("mismatch", &[("TODAY.whorl", WORDS)]);
    w.command("encrypt");
    w.write(PASS);
    w.press(Key::Enter);
    w.write("correct horsf");
    w.press(Key::Enter);
    w.settle();
    assert!(!w.encrypted());
    assert_eq!(std::fs::read_to_string(w.today_file()).unwrap(), WORDS);
}

#[test]
fn a_change_that_cannot_start_leaves_every_page_as_it_was() {
    let mut w = Window::new("blocked", &[("TODAY.whorl", WORDS), ("Notes/Bread.whorl", "# Bread\n")]);
    // A folder where the lock file would be written stops the change before any page is touched.
    std::fs::create_dir_all(w.folder.join(".whorl-lock.converting")).unwrap();
    w.command("encrypt");
    w.write(PASS);
    w.press(Key::Enter);
    w.write(PASS);
    w.press(Key::Enter);
    w.settle();
    assert!(!w.encrypted());
    assert_eq!(std::fs::read_to_string(w.today_file()).unwrap(), WORDS);
    assert_eq!(std::fs::read_to_string(w.folder.join("Notes/Bread.whorl")).unwrap(), "# Bread\n");
    assert!(!w.folder.join(".whorl-lock").exists());
}

#[test]
fn a_page_that_cannot_be_read_stops_the_change_before_anything_moves() {
    let w = Window::new("unreadable", &[("TODAY.whorl", WORDS), ("2026-01-02.whorl", "")]);
    std::fs::write(w.folder.join("2026-01-03.whorl"), [0xff, 0xfe, 0x00]).unwrap();
    let mut journal = Journal::open(w.folder.clone());
    let err = journal.encrypt(PASS).unwrap_err();
    assert!(err.contains("2026-01-03.whorl"), "it says which page: {err}");
    assert_eq!(std::fs::read_to_string(w.today_file()).unwrap(), WORDS);
    assert!(!w.folder.join(".whorl-lock").exists());
}

#[test]
fn a_plain_page_that_arrives_in_a_locked_vault_is_sealed_on_unlock() {
    let w = encrypted_window("arrived");
    // Copied in from somewhere plain, as sync or a file manager might.
    std::fs::write(w.folder.join("2026-01-05.whorl"), "Copied in, plain.\n").unwrap();
    let mut journal = Journal::open(w.folder.clone());
    assert!(journal.is_locked());
    assert!(journal.unlock(PASS));
    assert!(is_sealed(&std::fs::read(w.folder.join("2026-01-05.whorl")).unwrap()));
    assert!(journal.days.keys().any(|d| d.to_string() == "2026-01-05"));
}

/// Every file under `folder`, however deep.
fn files_in(folder: &std::path::Path) -> Vec<PathBuf> {
    let mut found = vec![];
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            found.extend(files_in(&entry.path()));
        } else {
            found.push(entry.path());
        }
    }
    found
}

#[test]
fn earlier_versions_are_sealed_too() {
    let mut w = encrypted_window("versions");
    // Versions kept before encrypting were sealed with the pages, and new ones are sealed as kept.
    w.reopen();
    w.unlock_with(PASS);
    w.write("A secret line.");
    w.settle();
    let versions = files_in(&w.folder.join(".history"));
    assert!(!versions.is_empty(), "opening the page kept a version");
    for v in versions {
        let bytes = std::fs::read(&v).unwrap();
        assert!(is_sealed(&bytes), "{} is sealed", v.display());
        assert!(!String::from_utf8_lossy(&bytes).contains("Walked"));
    }
}
