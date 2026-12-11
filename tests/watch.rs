//! Changes made outside Whorl, from sync or another editor: a page with nothing unsaved is read
//! again, writing that's been changed under you is never written over, and the lists follow the
//! folder.

mod shot;

use shot::Shot as Window;
use shot::read;

use std::path::Path;

use whorl::app::Page;
use whorl::journal::today;

impl Window {
    /// Types, and a moment for the save and the watcher to notice.
    fn types(&mut self, words: &str) {
        self.write(words);
        self.wait(0.1);
    }

    fn tap(&mut self, key: &str) {
        self.click_wait(key, 0.5);
    }

    fn toast(&self) -> Option<&str> {
        self.rt.state.toast.as_ref().map(|t| t.text.as_str())
    }

}

/// The text of every note in the notes folder, with its file name.
fn notes_in(folder: &Path) -> Vec<(String, String)> {
    let mut all: Vec<_> = std::fs::read_dir(folder.join("Notes")).into_iter().flatten().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), read(&e.path()))).collect();
    all.sort();
    all
}

#[test]
fn a_page_changed_outside_is_read_again() {
    let mut w = Window::day_written("reread", "Mine.\n");
    std::fs::write(w.file(), "Mine.\n\nFrom the phone.\n").unwrap();
    w.wait(3.0);
    w.reads("Mine.\n\nFrom the phone.\n");
    assert!(w.toast().is_some_and(|t| t.contains("changed outside Whorl")), "{:?}", w.toast());
}

#[test]
fn our_own_saves_are_never_taken_for_outside_changes() {
    let mut w = Window::day_written("ours", "");
    w.types("Hello there.\n\nAnd more.");
    w.wait(6.0);
    assert_eq!(read(&w.file()), "Hello there.\n\nAnd more.\n");
    assert!(w.toast().is_none(), "{:?}", w.toast());
    w.reads("Hello there.\n\nAnd more.\n");
    assert_eq!(w.here(), "And more.");
}

#[test]
fn the_caret_stays_in_its_thought_when_the_page_is_read_again() {
    let mut w = Window::day_written("caret", "");
    w.types("Walked.\nNow");
    w.wait(0.5);
    std::fs::write(w.file(), "Walked.\n\nNow\n\nLater, from the laptop.\n").unwrap();
    w.wait(3.0);
    w.reads("Walked.\n\nNow\n\nLater, from the laptop.\n");
    assert_eq!(w.here(), "Now");
    let me = w.rt.state.me.unwrap();
    assert_eq!(w.rt.state.tree[me].body.focus, 3);
}

#[test]
fn syncing_leaves_the_thought_being_written_selected() {
    // Nothing listens there, so each sync fails; what matters is that starting one doesn't take
    // the caret's thought away, whether typing or left alone.
    let mut w = Window::day_files("sync-keeps", "", &[(".whorl-sync", "server\thttp://127.0.0.1:9\nvault\tJournal\ndevice\tDesktop\n")]);
    w.rt.update(|s, _| s.sync_token = rune::TextEdit::new("token"));
    w.types("Walked.\nNow");
    for _ in 0..4 {
        w.wait(10.0);
        assert_eq!(w.here(), "Now");
    }
    w.types(" again");
    w.wait(5.0);
    assert_eq!(w.here(), "Now again");
}

#[test]
fn the_caret_does_not_jump_to_what_arrives_in_its_place() {
    // Today opens on an empty thought at the end, ready to carry on. Something arriving there
    // isn't the thought the caret was in.
    let mut w = Window::day_written("caret-arrives", "One.\n");
    std::fs::write(w.file(), "One.\n\nFrom the phone.\n").unwrap();
    w.wait(3.0);
    w.reads("One.\n\nFrom the phone.\n");
    assert_eq!(w.here(), "nowhere");
}

#[test]
fn writing_changed_under_you_is_never_written_over() {
    let mut w = Window::day_written("conflict", "mine\n");
    w.types("x");
    std::fs::write(w.file(), "theirs\n").unwrap();
    w.wait(2.0);
    assert!(w.toast().is_some_and(|t| t.contains("changed by another program")), "{:?}", w.toast());
    assert_eq!(read(&w.file()), "theirs\n");
    w.tap("toast-mine");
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
    let mut w = Window::day_written("theirs", "mine\n");
    w.types("x");
    std::fs::write(w.file(), "theirs\n").unwrap();
    w.wait(2.0);
    w.tap("toast-theirs");
    w.reads("theirs\n");
    assert_eq!(read(&w.file()), "theirs\n");
    let kept = notes_in(&w.folder);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].0.contains("(your version)"), "{kept:?}");
    assert!(kept[0].1.ends_with("mine\n\nx\n"), "{kept:?}");
}

#[test]
fn a_page_deleted_outside_stays_on_screen_until_written_again() {
    let mut w = Window::day_written("deleted", "Kept.\n");
    std::fs::remove_file(w.file()).unwrap();
    w.wait(3.0);
    assert!(w.toast().is_some_and(|t| t.contains("deleted outside Whorl")), "{:?}", w.toast());
    w.reads("Kept.\n");
    assert!(!w.file().exists());
    w.types("More.");
    w.wait(1.0);
    assert_eq!(read(&w.file()), "Kept.\n\nMore.\n");
}

#[test]
fn the_lists_follow_the_folder() {
    let mut w = Window::day_written("lists", "Today.\n");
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
    let mut w = Window::day_written("note", "");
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
