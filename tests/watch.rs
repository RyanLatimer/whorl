//! Changes made outside Whorl, from sync or another editor: a page with nothing unsaved is read
//! again, writing that's been changed under you is never written over, and the lists follow the
//! folder.

use std::path::{Path, PathBuf};

use rune::{Env, Key, KeyEvent, Mods, Runtime, prefs::Prefs};
use whorl::app::{App, Page};
use whorl::journal::today;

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
    /// A journal with `source` as today, opened on today.
    fn new(name: &str, source: &str) -> Window {
        let folder = std::env::temp_dir().join(format!("whorl-watch-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{}.whorl", today())), source).unwrap();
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
        w.wait(1.0);
        w
    }

    fn file(&self) -> PathBuf {
        self.folder.join(format!("{}.whorl", today()))
    }

    /// Lets time pass, as it does between a person's actions.
    fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds * 60.0) as usize {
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

    /// Types, with `\n` for Enter.
    fn write(&mut self, words: &str) {
        for c in words.chars() {
            self.press(match c {
                '\n' => Key::Enter,
                c => Key::Text(c.into()),
            });
        }
        self.wait(0.1);
    }

    fn click(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("nothing on the page is called {key}"));
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.wait(0.5);
    }

    fn toast(&self) -> Option<&str> {
        self.rt.state.toast.as_ref().map(|t| t.text.as_str())
    }

    fn here(&self) -> &str {
        self.rt.state.me.map_or("nowhere", |id| &self.rt.state.tree[id].body.text)
    }

    #[track_caller]
    fn reads(&self, source: &str) {
        assert_eq!(self.rt.state.tree.source(), source);
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// The text of every note in the notes folder, with its file name.
fn notes_in(folder: &Path) -> Vec<(String, String)> {
    let mut all: Vec<_> = std::fs::read_dir(folder.join("Notes")).into_iter().flatten().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), read(&e.path()))).collect();
    all.sort();
    all
}

#[test]
fn a_page_changed_outside_is_read_again() {
    let mut w = Window::new("reread", "Mine.\n");
    std::fs::write(w.file(), "Mine.\n\nFrom the phone.\n").unwrap();
    w.wait(3.0);
    w.reads("Mine.\n\nFrom the phone.\n");
    assert!(w.toast().is_some_and(|t| t.contains("changed outside Whorl")), "{:?}", w.toast());
}

#[test]
fn our_own_saves_are_never_taken_for_outside_changes() {
    let mut w = Window::new("ours", "");
    w.write("Hello there.\n\nAnd more.");
    w.wait(6.0);
    assert_eq!(read(&w.file()), "Hello there.\n\nAnd more.\n");
    assert!(w.toast().is_none(), "{:?}", w.toast());
    w.reads("Hello there.\n\nAnd more.\n");
    assert_eq!(w.here(), "And more.");
}

#[test]
fn the_caret_stays_in_its_thought_when_the_page_is_read_again() {
    let mut w = Window::new("caret", "");
    w.write("Walked.\nNow");
    w.wait(0.5);
    std::fs::write(w.file(), "Walked.\n\nNow\n\nLater, from the laptop.\n").unwrap();
    w.wait(3.0);
    w.reads("Walked.\n\nNow\n\nLater, from the laptop.\n");
    assert_eq!(w.here(), "Now");
    let me = w.rt.state.me.unwrap();
    assert_eq!(w.rt.state.tree[me].body.focus, 3);
}

#[test]
fn the_caret_does_not_jump_to_what_arrives_in_its_place() {
    // Today opens on an empty thought at the end, ready to carry on. Something arriving there
    // isn't the thought the caret was in.
    let mut w = Window::new("caret-arrives", "One.\n");
    std::fs::write(w.file(), "One.\n\nFrom the phone.\n").unwrap();
    w.wait(3.0);
    w.reads("One.\n\nFrom the phone.\n");
    assert_eq!(w.here(), "nowhere");
}

#[test]
fn writing_changed_under_you_is_never_written_over() {
    let mut w = Window::new("conflict", "mine\n");
    w.write("x");
    std::fs::write(w.file(), "theirs\n").unwrap();
    w.wait(2.0);
    assert!(w.toast().is_some_and(|t| t.contains("changed by another program")), "{:?}", w.toast());
    assert_eq!(read(&w.file()), "theirs\n");
    w.click("toast-mine");
    assert_eq!(read(&w.file()), "mine\n\nx\n");
    // The version that was kept back is a note of its own, so it's still there to read.
    let kept = notes_in(&w.folder);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].0.contains("(outside version)"), "{kept:?}");
    let stem = &kept[0].0[..kept[0].0.len() - ".whorl".len()];
    assert_eq!(kept[0].1, format!("# {stem}\n\ntheirs\n"));
}

#[test]
fn taking_the_outside_version_keeps_yours_as_a_note() {
    let mut w = Window::new("theirs", "mine\n");
    w.write("x");
    std::fs::write(w.file(), "theirs\n").unwrap();
    w.wait(2.0);
    w.click("toast-theirs");
    w.reads("theirs\n");
    assert_eq!(read(&w.file()), "theirs\n");
    let kept = notes_in(&w.folder);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].0.contains("(your version)"), "{kept:?}");
    assert!(kept[0].1.ends_with("mine\n\nx\n"), "{kept:?}");
}

#[test]
fn a_page_deleted_outside_stays_on_screen_until_written_again() {
    let mut w = Window::new("deleted", "Kept.\n");
    std::fs::remove_file(w.file()).unwrap();
    w.wait(3.0);
    assert!(w.toast().is_some_and(|t| t.contains("deleted outside Whorl")), "{:?}", w.toast());
    w.reads("Kept.\n");
    assert!(!w.file().exists());
    w.write("More.");
    w.wait(1.0);
    assert_eq!(read(&w.file()), "Kept.\n\nMore.\n");
}

#[test]
fn the_lists_follow_the_folder() {
    let mut w = Window::new("lists", "Today.\n");
    let yesterday = today().yesterday().unwrap();
    let notes = w.folder.join("Notes");
    std::fs::create_dir_all(&notes).unwrap();
    std::fs::write(w.folder.join(format!("{yesterday}.whorl")), "Then.\n").unwrap();
    std::fs::write(notes.join("Bread.whorl"), "# Bread\n\nFlour, water.\n").unwrap();
    w.wait(3.0);
    assert!(w.rt.state.journal.days.contains_key(&yesterday));
    assert!(w.rt.state.journal.notes.contains_key(&notes.join("Bread.whorl")));
    std::fs::remove_file(notes.join("Bread.whorl")).unwrap();
    w.wait(3.0);
    assert!(w.rt.state.journal.notes.is_empty());
}

#[test]
fn a_note_changed_outside_is_read_again_with_its_title() {
    let mut w = Window::new("note", "");
    let notes = w.folder.join("Notes");
    std::fs::create_dir_all(&notes).unwrap();
    let path = notes.join("Bread.whorl");
    std::fs::write(&path, "# Bread\n\nFlour.\n").unwrap();
    let p = path.clone();
    w.rt.update(move |s, tx| s.go(Page::Note(p), tx));
    w.wait(0.5);
    w.reads("Flour.\n");
    std::fs::write(&path, "# Bread\n\nFlour and water.\n").unwrap();
    w.wait(3.0);
    w.reads("Flour and water.\n");
    assert_eq!(w.rt.state.head.text, "Bread");
}
