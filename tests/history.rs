//! Version history, driven as a person drives it: the palette, the sidebar's menu, and the keys in
//! the dialog that lists the versions.

mod shot;

use shot::Shot as Window;
use shot::read;

use std::path::{Path, PathBuf};

use rune::Key;
use whorl::app::Page;
use whorl::history;
use whorl::journal::today;

impl Window {

    /// The versions kept for `page`, as their text, the newest first.
    fn kept(&self, page: &Path) -> Vec<String> {
        history::list(&self.folder, page).iter().map(|v| read(&v.path)).collect()
    }

    /// Writes an older version of today's page, as if it had been kept yesterday.
    fn keep_earlier(&self, text: &str) {
        let dir = self.folder.join(history::DIR).join(format!("{}.whorl", today()));
        std::fs::create_dir_all(&dir).unwrap();
        let yesterday = today().yesterday().unwrap();
        std::fs::write(dir.join(format!("{yesterday} 09.30.00.whorl")), text).unwrap();
    }

    /// A new note with `title`, and `body` under it.
    fn note(&mut self, title: &str, body: &str) -> PathBuf {
        self.ctrl('n');
        self.settle();
        self.write(&format!("{title}\n{body}"));
        self.settle();
        self.folder.join(format!("Notes/{title}.whorl"))
    }
}

fn note_key(path: &Path) -> String {
    // Normalised, so `Notes/Bread.whorl` is `Notes\Bread.whorl` on Windows as the sidebar has it.
    format!("note-{}", path.components().collect::<PathBuf>().display())
}

#[test]
fn opening_a_page_keeps_what_is_there_and_not_the_same_again() {
    let mut w = Window::day("opening", "Walked to work.\n");
    let file = w.file();
    assert_eq!(w.kept(&file), ["Walked to work.\n"]);
    // Going away and back changes nothing, so nothing new is kept.
    w.ctrl('[');
    w.settle();
    w.ctrl(']');
    w.settle();
    assert_eq!(w.kept(&file), ["Walked to work.\n"]);
}

#[test]
fn saving_often_keeps_a_version_only_every_few_minutes() {
    let mut w = Window::day("throttle", "");
    let file = w.file();
    w.write("One.");
    w.settle();
    w.write(" Two.");
    w.settle();
    w.write(" Three.");
    w.settle();
    assert_eq!(read(&file), "One. Two. Three.\n");
    // Only the first save was old enough to keep anything. The rest wait for the next.
    assert_eq!(w.kept(&file), ["One.\n"]);
}

#[test]
fn an_older_version_is_brought_back_from_the_palette_and_can_be_undone() {
    let mut w = Window::day("restore", "Morning.\n");
    let file = w.file();
    w.keep_earlier("Earlier, in the rain.\n");
    w.write("\rAfternoon.");
    w.settle();
    assert_eq!(read(&file), "Morning.\n\nAfternoon.\n");

    // Ctrl+K finds the history, and the newest version is the one picked first.
    w.ctrl('k');
    w.write("history");
    w.press(Key::Enter);
    w.settle();
    let dialog = w.rt.state.versions.as_ref().expect("the history is open");
    assert_eq!((dialog.at, dialog.list.len()), (0, 2));
    assert_eq!(w.rt.state.page, Page::Day(today()));

    // Down to the older one, and bringing it back.
    w.press(Key::Down);
    assert_eq!(w.rt.state.versions.as_ref().map(|v| v.at), Some(1));
    w.press(Key::Enter);
    w.settle();
    assert!(w.rt.state.versions.is_none());
    assert_eq!(w.rt.state.source(), "Earlier, in the rain.\n");
    assert_eq!(read(&file), "Earlier, in the rain.\n");
    // What was there is kept first, so it's still in the history.
    assert_eq!(w.kept(&file).len(), 3);
    assert_eq!(w.kept(&file)[0], "Morning.\n\nAfternoon.\n");
    assert!(w.rt.state.toast.as_ref().is_some_and(|t| t.text.starts_with("Brought back the version from")));

    // Undo puts back what was there before, as with any other change.
    w.ctrl('z');
    w.settle();
    assert_eq!(w.rt.state.source(), "Morning.\n\nAfternoon.\n");
}

#[test]
fn escape_lets_the_history_go_and_leaves_the_page_as_it_was() {
    let mut w = Window::day("escape", "Morning.\n");
    w.keep_earlier("Earlier.\n");
    w.ctrl('k');
    w.write("history");
    w.press(Key::Enter);
    w.settle();
    assert!(w.rt.state.versions.is_some());
    // Typing goes nowhere while it's open.
    w.write("zz");
    w.press(Key::Escape);
    w.settle();
    assert!(w.rt.state.versions.is_none());
    assert_eq!(w.rt.state.source(), "Morning.\n");
    assert_eq!(w.rt.state.page, Page::Day(today()));
}

#[test]
fn a_note_in_the_sidebar_opens_its_history_from_its_menu() {
    let mut w = Window::day("menu", "Now.\n");
    let bread = w.note("Bread", "Flour");
    w.right_click(&note_key(&bread));
    w.click("menu-history");
    w.settle();
    assert!(w.rt.state.versions.is_some());
    assert_eq!(w.rt.state.page, Page::Note(bread.clone()));
    // The note's own versions, not today's.
    assert_eq!(w.rt.state.versions.as_ref().map(|v| v.list.len()), Some(1));
    w.click("versions-close");
    assert!(w.rt.state.versions.is_none());
}

#[test]
fn a_renamed_note_keeps_its_history() {
    let mut w = Window::day("rename", "Now.\n");
    let bread = w.note("Bread", "Flour");
    assert!(!history::list(&w.folder, &bread).is_empty());
    // A new title moves the file when the page is left, and what's kept with it.
    w.click("title-field");
    w.press(Key::End);
    w.write(" Loaf");
    w.click(&note_key(&bread));
    let loaf = w.folder.join("Notes/Bread Loaf.whorl");
    assert!(loaf.exists() && !bread.exists());
    assert!(history::list(&w.folder, &bread).is_empty());
    assert!(!history::list(&w.folder, &loaf).is_empty());
}

#[test]
fn a_deleted_note_keeps_its_history_until_it_comes_back() {
    let mut w = Window::day("deleted", "Now.\n");
    let bread = w.note("Bread", "Flour");
    w.click("delete-note");
    let gone = w.folder.join("Deleted/Bread.whorl");
    assert!(!history::list(&w.folder, &gone).is_empty());
    assert!(history::list(&w.folder, &bread).is_empty());
    w.click("toast-undo");
    assert!(bread.exists());
    assert!(!history::list(&w.folder, &bread).is_empty());
}

#[test]
fn a_page_that_is_emptied_keeps_what_was_in_it() {
    let mut w = Window::day("emptied", "Gone soon.\n");
    let file = w.file();
    w.write("\rX");
    w.settle();
    // The Backspaces empty the page, and it's removed. What was in it is kept, even though the
    // page was saved just before with the same change.
    for _ in 0..20 {
        w.press(Key::Backspace);
    }
    w.settle();
    assert!(!file.exists());
    assert!(w.kept(&file).iter().any(|text| text.contains("Gone soon.")));
    assert!(w.kept(&file).iter().all(|text| !text.trim().is_empty()));
}

#[test]
fn history_stays_out_of_the_way_of_the_journal() {
    let mut w = Window::day("out-of-way", "Now.\n");
    w.note("Bread", "Flour");
    // The hidden folder isn't a day or a note, and isn't listed as either.
    let journal = whorl::journal::Journal::open(w.folder.clone());
    assert_eq!(journal.days.len(), 1);
    assert_eq!(journal.notes.len(), 1);
    assert!(w.folder.join(history::DIR).is_dir());
}
