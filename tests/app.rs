//! The app driven as a person drives it: real presses and keys, through layout, with no window.

use std::path::{Path, PathBuf};

use rune::{Env, Key, KeyEvent, Mods, Runtime, prefs::Prefs};
use whorl::app::{App, Page, block_key, field_key};
use whorl::journal::today;
use whorl::tree::Id;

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
    /// A journal with `source` as today, or no journal at all.
    fn new(name: &str, source: &str) -> Window {
        Window::sized(name, source, (1400.0, 860.0))
    }

    fn sized(name: &str, source: &str, size: (f32, f32)) -> Window {
        let folder = std::env::temp_dir().join(format!("whorl-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        if !source.is_empty() {
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(format!("{}.whorl", today())), source).unwrap();
        }
        let app = whorl::program(|| App::new(Prefs::memory(), PathBuf::from("/nowhere")));
        let mut rt = app.headless_runtime(size, Env::new(true, 1.0));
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

    fn file(&self) -> PathBuf {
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

    fn alt(&mut self, key: Key) {
        self.key(key, Mods { alt: true, ..Mods::default() });
    }

    fn shift(&mut self, key: Key) {
        self.key(key, Mods { shift: true, ..Mods::default() });
    }

    fn ctrl(&mut self, c: char) {
        self.key(Key::Command(c), Mods { cmd: true, ctrl: true, ..Mods::default() });
    }

    /// Types, with `\n` for Enter and `\t` for Tab.
    fn write(&mut self, words: &str) {
        for c in words.chars() {
            self.press(match c {
                '\n' => Key::Enter,
                '\t' => Key::Tab,
                c => Key::Text(c.into()),
            });
        }
    }

    fn click(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("nothing on the page is called {key}"));
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.settle();
    }

    fn id(&self, starts: &str) -> Id {
        let t = &self.rt.state.tree;
        t.order().into_iter().find(|&id| t[id].body.text.starts_with(starts)).unwrap_or_else(|| panic!("no block starts with {starts}"))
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

#[test]
fn one_point_sets_off_three_thoughts() {
    let mut w = Window::new("three", "");
    // Straight in, with no clicks, then back out to carry on with the entry.
    w.write("Walked to work.\tI think better moving\nIt was quiet\nThe bakery has gone\n\nThen it rained.");
    w.reads("Walked to work.\n\n- I think better moving\n- It was quiet\n- The bakery has gone\n\nThen it rained.\n");
}

#[test]
fn deeper_and_back_out() {
    let mut w = Window::new("deeper", "");
    w.write("a\tb\tc\tc2\n\n\nd\n\ne");
    w.reads("a\n\n- b\n  - c\n    - c2\n- d\n\ne\n");
}

#[test]
fn it_saves_itself_and_leaves_nothing_behind_when_empty() {
    let mut w = Window::new("saves", "");
    w.settle();
    assert!(!w.folder.exists());
    w.write("hello");
    w.settle();
    assert_eq!(read(&w.file()), "hello\n");
    for _ in 0..5 {
        w.press(Key::Backspace);
    }
    w.settle();
    assert!(!w.file().exists());
}

#[test]
fn opening_today_leaves_you_ready_to_carry_on_without_changing_it() {
    let mut w = Window::new("ready", "One.\n\n- a\n");
    assert_eq!(w.here(), "");
    assert_eq!(w.rt.state.tree.paragraphs().len(), 2);
    w.press(Key::Escape);
    assert_eq!(w.rt.state.tree.paragraphs().len(), 1);
    w.settle();
    assert_eq!(read(&w.file()), "One.\n\n- a\n");
    // With the caret nowhere, typing still goes somewhere sensible.
    w.write("Two");
    w.reads("One.\n\n- a\n\nTwo\n");
}

#[test]
fn undo_takes_back_anything() {
    let mut w = Window::new("undo", "One.\n\n- a\n  - b\n- c\n");
    let start = w.rt.state.tree.source();
    w.click(&block_key(w.id("a")));
    w.key(Key::Backspace, Mods { cmd: true, ctrl: true, shift: true, ..Mods::default() });
    w.reads("One.\n\n- c\n");
    w.click("toast-undo");
    w.reads(&start);
    assert_eq!(w.here(), "a");
    w.alt(Key::Down);
    w.reads("One.\n\n- c\n- a\n  - b\n");
    w.write("\"x");
    w.reads("One.\n\n- c\n- a”x\n  - b\n");
    for _ in 0..4 {
        w.ctrl('z');
    }
    w.reads(&start);
    for _ in 0..4 {
        w.key(Key::Command('z'), Mods { cmd: true, ctrl: true, shift: true, ..Mods::default() });
    }
    w.reads("One.\n\n- c\n- a”x\n  - b\n");
}

#[test]
fn arrows_follow_the_page() {
    let mut w = Window::new("arrows", "One.\n\n- a\n  - b\n- c\n\nTwo.\n\n- d\n");
    w.click(&field_key(w.id("One.")));
    w.press(Key::End);
    w.press(Key::Right);
    assert_eq!(w.here(), "a");
    w.press(Key::Down);
    assert_eq!(w.here(), "c");
    w.press(Key::Down);
    assert_eq!(w.here(), "d");
    w.press(Key::Up);
    w.press(Key::Up);
    w.press(Key::End);
    w.press(Key::Right);
    assert_eq!(w.here(), "b");
    w.shift(Key::Tab);
    assert_eq!(w.here(), "a");
    w.press(Key::Home);
    w.press(Key::Left);
    assert_eq!(w.here(), "One.");
}

#[test]
fn enter_splits_and_backspace_joins() {
    let mut w = Window::new("splits", "One two.\n\n- a b\n");
    w.click(&field_key(w.id("One")));
    w.press(Key::Home);
    for _ in 0..4 {
        w.press(Key::Right);
    }
    w.press(Key::Enter);
    w.reads("One \n\n- a b\n\ntwo.\n");
    w.press(Key::Backspace);
    w.reads("One two.\n\n- a b\n");
    w.press(Key::Home);
    w.press(Key::Enter);
    w.write("Zero.");
    w.reads("Zero.\n\nOne two.\n\n- a b\n");
}

#[test]
fn clicking_a_thought_opens_it_under_the_pointer() {
    let long = "word ".repeat(60);
    let mut w = Window::new("opens", &format!("One.\n\n- a {long}\n- b {long}\n\nTwo.\n\n- c {long}\n"));
    w.press(Key::Escape);
    w.settle();
    w.click(&block_key(w.id("a")));
    let c = block_key(w.id("b"));
    let before = w.rt.presented(&c).unwrap().0;
    assert!(before[3] < 90.0);
    w.click(&c);
    let after = w.rt.presented(&c).unwrap().0;
    assert!(after[3] > 200.0);
    // It moves only if the page can't scroll far enough to hold it.
    assert!((before[1] - after[1]).abs() < 1.0 || w.rt.state.scroll.get() < 1.0, "{before:?} {after:?}");
}

#[test]
fn a_dash_starts_a_list() {
    let mut w = Window::new("dash", "");
    // Tab nests an item before it has words, and branches after.
    w.write("One\n- a\n\tb\tthought\n\n");
    w.reads("One\n\n* a\n  * b\n\n- thought\n");
    w.write("- c\n\td\n\ne\n\nTwo");
    w.reads("One\n\n* a\n  * b\n\n- thought\n\n* c\n  * d\n* e\n\nTwo\n");
    // An empty item in the middle breaks the list around a paragraph.
    let mut w = Window::new("dash-middle", "* a\n* b\n");
    w.click(&field_key(w.id("a")));
    w.key(Key::Home, Mods { cmd: true, ctrl: true, ..Mods::default() });
    w.press(Key::End);
    w.write("\n\nx");
    w.reads("* a\n\nx\n\n* b\n");
    // And Backspace turns an item back into writing, with the caret still in it.
    w.press(Key::Down);
    w.press(Key::Home);
    w.press(Key::Backspace);
    w.write("y");
    w.reads("* a\n\nx\n\nyb\n");
}

#[test]
fn backspace_on_a_first_item_keeps_the_caret() {
    let mut w = Window::new("unlist", "* a\n* b\n");
    w.click(&field_key(w.id("a")));
    w.key(Key::Home, Mods { cmd: true, ctrl: true, ..Mods::default() });
    w.press(Key::Up);
    w.press(Key::Home);
    w.press(Key::Backspace);
    w.write("y");
    w.reads("ya\n\n* b\n");
}

#[test]
fn a_heading_ends_with_its_line() {
    let mut w = Window::new("heading", "");
    w.write("## One\ntwo\n> three\nfour");
    w.reads("## One\n\ntwo\n\n> three\n\nfour\n");
}

#[test]
fn search_goes_to_the_thought() {
    let mut w = Window::new("search", "One.\n\n- a\n  - the bakery has gone\n");
    w.ctrl('k');
    w.write("gone bak");
    w.press(Key::Enter);
    w.settle();
    assert_eq!(w.here(), "the bakery has gone");
    w.ctrl('k');
    w.press(Key::Escape);
    w.settle();
    w.write("!");
    w.reads("One.\n\n- a\n  - the bakery has gone!\n");
}

#[test]
fn days_turn_and_come_back() {
    let mut w = Window::new("days", "Now.\n");
    let old = today().yesterday().unwrap().yesterday().unwrap();
    std::fs::write(w.folder.join(format!("{old}.whorl")), "Then.\n").unwrap();
    let f = w.folder.clone();
    w.rt.update(move |s, _| s.journal = whorl::journal::Journal::open(f));
    w.write("More.");
    w.ctrl('[');
    w.settle();
    assert_eq!(w.rt.state.page, Page::Day(old));
    w.reads("Then.\n");
    assert_eq!(w.here(), "nowhere");
    assert_eq!(read(&w.file()), "Now.\n\nMore.\n");
    w.ctrl('t');
    w.settle();
    w.reads("Now.\n\nMore.\n");
}

#[test]
fn someone_elses_changes_are_never_written_over() {
    let mut w = Window::new("theirs", "mine\n");
    std::fs::write(w.file(), "theirs\n").unwrap();
    w.write("x");
    w.settle();
    assert_eq!(read(&w.file()), "theirs\n");
    // Nothing gets past it until there's an answer.
    w.ctrl('[');
    w.click("toast-mine");
    assert_eq!(read(&w.file()), "mine\n\nx\n");
    std::fs::write(w.file(), "again\n").unwrap();
    w.write("y");
    w.settle();
    w.click("toast-theirs");
    w.reads("again\n");
}

#[test]
fn an_entry_stays_beside_its_thoughts_while_they_scroll_past() {
    let thoughts = "- a thought\n".repeat(60);
    let mut w = Window::new("stays", &format!("One.\n\n{thoughts}\nTwo.\n"));
    w.press(Key::Escape);
    let one = block_key(w.id("One."));
    for (scroll, held) in [(0.0, false), (600.0, true), (1500.0, true)] {
        w.rt.update(move |_, tx| tx.scroll_to_instant("page", 0.0, scroll));
        w.settle();
        let y = w.rt.presented(&one).unwrap().0[1];
        assert_eq!(y, if held { 48.0 + 16.0 } else { 48.0 + 152.0 });
    }
}

#[test]
fn the_round_buttons_keep_out_of_the_way_of_typing() {
    let mut w = Window::new("buttons", "One.\n\n- a\n");
    let a = w.id("a");
    let button = format!("delete-{a}");
    w.click(&block_key(a));
    assert!(w.rt.find(&button).is_some());
    w.write("bc");
    w.settle();
    assert!(w.rt.find(&button).is_none());
    // Any move of the pointer brings them back, wherever it is.
    for key in [field_key(a), field_key(w.id("One.")), "days".into(), "search".into()] {
        w.write("d");
        w.settle();
        let (x, y) = w.rt.find(&key).unwrap();
        w.rt.pointer_move(x, y);
        w.settle();
        assert!(w.rt.find(&button).is_some(), "{key}");
    }
}

#[test]
fn every_size_works() {
    let deep = "One.\n\n- a\n  - b\n    - c\n      - d\n        - e\n          - f\n";
    for size in [(380.0, 420.0), (700.0, 500.0), (1000.0, 700.0), (2200.0, 1200.0)] {
        let mut w = Window::sized("size", deep, size);
        for _ in 0..6 {
            let id = w.id("f");
            w.rt.update(move |s, tx| s.focus(id, Some(usize::MAX), tx));
            w.settle();
        }
        assert_eq!(w.here(), "f");
        let [x, y, bw, h] = w.rt.presented(&block_key(w.id("f"))).unwrap().0;
        assert!(x >= 0.0 && y >= 0.0 && x + bw <= size.0 && y + h <= size.1, "{size:?}: {x} {y} {bw} {h}");
    }
}

#[test]
fn an_essay_is_one_centred_column_until_it_branches() {
    let mut w = Window::new("essay", "");
    w.write("One.\nTwo.");
    w.settle();
    let at = |w: &Window, starts: &str| w.rt.presented(&block_key(w.id(starts))).unwrap().0;
    let [x, _, width, _] = at(&w, "One.");
    // The page starts after the sidebar, and leaves room for a scroll bar.
    assert_eq!((x - 248.0, width), (1400.0 - 12.0 - x - width, 720.0));
    w.write("\ta");
    w.settle();
    let (one, a) = (at(&w, "One."), at(&w, "a"));
    assert!(one[0] < x && (one[2] / a[2] - 2.0).abs() < 0.02, "{one:?} {a:?}");
    w.write("\tb");
    w.settle();
    let (one, a, b) = (at(&w, "One."), at(&w, "a"), at(&w, "b"));
    assert!((one[2] / a[2] - 2.0).abs() < 0.06 && a[2] == b[2] && b[0] + b[2] <= 1400.0, "{one:?} {a:?} {b:?}");
    // Taking the thoughts away again gives the page back.
    for _ in 0..4 {
        w.press(Key::Backspace);
    }
    w.settle();
    w.reads("One.\n\nTwo.\n");
    assert_eq!(at(&w, "One.")[..1], [x]);
}

#[test]
fn the_caret_runs_through_an_essay() {
    let mut w = Window::new("runs", "Hello there.\n\nHello again.\n");
    w.click(&field_key(w.id("Hello there")));
    w.press(Key::Home);
    for _ in 0..5 {
        w.press(Key::Right);
    }
    // Down keeps its place along the line.
    w.press(Key::Down);
    w.write("!");
    w.press(Key::Up);
    w.press(Key::Home);
    w.write("*");
    w.press(Key::End);
    w.press(Key::Right);
    w.write("*");
    w.press(Key::Left);
    w.press(Key::Left);
    w.write("?");
    w.reads("\\*Hello there.?\n\n\\*Hello! again.\n");
}

#[test]
fn a_note_has_a_title_and_a_file_named_after_it() {
    let mut w = Window::new("note", "Now.\n");
    let notes = w.folder.join("Notes");
    w.ctrl('n');
    w.settle();
    assert!(!notes.exists());
    w.write("What is it: really?\nOne.\ta");
    w.settle();
    let file = notes.join("What is it really.whorl");
    assert_eq!(read(&file), "# What is it: really?\n\nOne.\n\n- a\n");
    // A new title moves the file, even when you leave before it's saved.
    w.click("title-field");
    w.press(Key::End);
    w.write(" Yes");
    let row = format!("note-{}", file.display());
    w.click(&row);
    assert!(!file.exists());
    let file = notes.join("What is it really Yes.whorl");
    assert_eq!(read(&file), "# What is it: really? Yes\n\nOne.\n\n- a\n");
    w.reads("One.\n\n- a\n");
    // Another doesn't write over it, and today is as it was.
    w.ctrl('n');
    w.write("What is it really Yes");
    w.settle();
    assert!(notes.join("What is it really Yes 2.whorl").exists());
    w.ctrl('t');
    w.settle();
    assert_eq!(read(&w.file()), "Now.\n");
    assert_eq!(whorl::journal::Journal::open(w.folder.clone()).notes.len(), 2);
    // Search finds it by title or by what's in it.
    w.ctrl('k');
    w.write("really: it");
    w.press(Key::Escape);
    w.ctrl('k');
    w.write("one.");
    w.press(Key::Enter);
    w.settle();
    assert_eq!((w.here(), w.rt.state.name().as_str()), ("One.", "What is it: really? Yes"));
}

#[test]
fn undo_reaches_a_notes_title() {
    let mut w = Window::new("title-undo", "");
    w.ctrl('n');
    w.settle();
    w.write("Bread\nFlour");
    w.ctrl('z');
    w.ctrl('z');
    assert_eq!(w.rt.state.source(), "");
    for _ in 0..2 {
        w.key(Key::Command('z'), Mods { cmd: true, ctrl: true, shift: true, ..Mods::default() });
    }
    assert_eq!(w.rt.state.source(), "# Bread\n\nFlour\n");
}

#[test]
fn a_deleted_note_can_be_brought_back() {
    let mut w = Window::new("deleted", "");
    w.ctrl('n');
    w.settle();
    w.write("Bread\nFlour");
    w.click("delete-note");
    let (there, gone) = (w.folder.join("Notes/Bread.whorl"), w.folder.join("Deleted/Bread.whorl"));
    assert_eq!((read(&gone).as_str(), there.exists()), ("# Bread\n\nFlour\n", false));
    assert_eq!(w.rt.state.page, Page::Day(today()));
    w.click("toast-undo");
    assert_eq!((read(&there).as_str(), gone.exists()), ("# Bread\n\nFlour\n", false));
    w.reads("Flour\n");
}
