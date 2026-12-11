//! The app driven as a person drives it: real presses and keys, through layout, with no window.

mod shot;

use shot::Shot as Window;
use shot::read;

use std::path::{Path, PathBuf};

use rune::{Key, KeyEvent, Mods};
use whorl::app::{Page, block_key, field_key};
use whorl::journal::today;
use whorl::tree::Id;

impl Window {

    fn id(&self, starts: &str) -> Id {
        let t = &self.rt.state.tree;
        t.order().into_iter().find(|&id| t[id].body.text.starts_with(starts)).unwrap_or_else(|| panic!("no block starts with {starts}"))
    }

}

/// What the sidebar calls a note, with the path written as this system writes it.
fn note_key(path: &Path) -> String {
    format!("note-{}", path.components().collect::<PathBuf>().display())
}

#[test]
fn one_point_sets_off_three_thoughts() {
    let mut w = Window::day("three", "");
    // Straight in, with no clicks, then back out to carry on with the entry.
    w.write("Walked to work.\tI think better moving\rIt was quiet\rThe bakery has gone\r\rThen it rained.");
    w.reads("Walked to work.\n\n- I think better moving\n- It was quiet\n- The bakery has gone\n\nThen it rained.\n");
}

#[test]
fn deeper_and_back_out() {
    let mut w = Window::day("deeper", "");
    w.write("a\tb\tc\tc2\r\r\rd\r\re");
    w.reads("a\n\n- b\n  - c\n    - c2\n- d\n\ne\n");
}

#[test]
fn it_saves_itself_and_leaves_nothing_behind_when_empty() {
    let mut w = Window::day("saves", "");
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
    let mut w = Window::day("ready", "One.\n\n- a\n");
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
    let mut w = Window::day("undo", "One.\n\n- a\n  - b\n- c\n");
    let start = w.rt.state.tree.source();
    w.click(&block_key(w.id("a")));
    w.key(Key::Backspace, Mods { cmd: true, ctrl: true, shift: true, ..Mods::default() });
    w.reads("One.\n\n- c\n");
    w.click("toast-undo");
    w.reads(&start);
    assert_eq!(w.here(), "a");
    w.key(Key::Down, Mods { alt: true, shift: true, ..Mods::default() });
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
    let mut w = Window::day("arrows", "One.\n\n- a\n  - b\n- c\n\nTwo.\n\n- d\n");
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
    let mut w = Window::day("splits", "One two.\n\n- a b\n");
    w.click(&field_key(w.id("One")));
    w.press(Key::Home);
    for _ in 0..4 {
        w.press(Key::Right);
    }
    // Inside a box it's a line of the same paragraph.
    w.press(Key::Enter);
    w.reads("One \\\ntwo.\n\n- a b\n");
    w.press(Key::Backspace);
    w.reads("One two.\n\n- a b\n");
    // And in plain writing, the next paragraph.
    let mut w = Window::day("splits-plain", "One two.\n");
    w.click(&field_key(w.id("One")));
    w.press(Key::Home);
    for _ in 0..4 {
        w.press(Key::Right);
    }
    w.press(Key::Enter);
    w.reads("One \n\ntwo.\n");
    w.press(Key::Backspace);
    w.reads("One two.\n");
    w.press(Key::Home);
    w.press(Key::Enter);
    w.write("Zero.");
    w.reads("Zero.\n\nOne two.\n");
}

#[test]
fn clicking_a_thought_opens_it_under_the_pointer() {
    let long = "word ".repeat(60);
    let mut w = Window::day("opens", &format!("One.\n\n- a {long}\n- b {long}\n\nTwo.\n\n- c {long}\n"));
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
    let mut w = Window::day("dash", "");
    // Tab nests an item before it has words, and branches after.
    w.write("One\n- a\n\tb\tthought\r\r");
    w.reads("One\n\n* a\n  * b\n\n- thought\n");
    w.write("- c\n\td\n\ne\n\nTwo");
    w.reads("One\n\n* a\n  * b\n\n- thought\n\n* c\n  * d\n* e\n\nTwo\n");
    // An empty item in the middle breaks the list around a paragraph.
    let mut w = Window::day("dash-middle", "* a\n* b\n");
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
    let mut w = Window::day("unlist", "* a\n* b\n");
    w.click(&field_key(w.id("a")));
    w.key(Key::Home, Mods { cmd: true, ctrl: true, ..Mods::default() });
    w.press(Key::Up);
    w.press(Key::Home);
    w.press(Key::Backspace);
    w.write("y");
    w.reads("ya\n* b\n");
}

#[test]
fn a_heading_ends_with_its_line() {
    let mut w = Window::day("heading", "");
    w.write("## One\ntwo\n> three\nfour");
    w.reads("## One\n\ntwo\n\n> three\n\nfour\n");
}

#[test]
fn search_goes_to_the_thought() {
    let mut w = Window::day("search", "One.\n\n- a\n  - the bakery has gone\n");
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
    let mut w = Window::day("days", "Now.\n");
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
    let mut w = Window::day("theirs", "mine\n");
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
    let mut w = Window::day("stays", &format!("One.\n\n{thoughts}\nTwo.\n"));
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
    let mut w = Window::day("buttons", "One.\n\n- a\n");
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
    let mut w = Window::day("essay", "");
    w.write("One.\nTwo.");
    w.settle();
    let at = |w: &Window, starts: &str| w.rt.presented(&block_key(w.id(starts))).unwrap().0;
    let [x, _, width, _] = at(&w, "One.");
    // The page starts after the sidebar, and leaves room for a scroll bar.
    assert_eq!((x - 264.0, width), (1400.0 - 12.0 - x - width, 748.0));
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
    let mut w = Window::day("runs", "Hello there.\n\nHello again.\n");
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
    let mut w = Window::day("note", "Now.\n");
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
    let mut w = Window::day("title-undo", "");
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
    let mut w = Window::day("deleted", "");
    w.ctrl('n');
    w.settle();
    w.write("Bread\nFlour");
    w.click("delete-note");
    let (there, gone) = (w.folder.join("Notes/Bread.whorl"), w.folder.join("Deleted/Bread.whorl"));
    assert_eq!((read(&gone).as_str(), there.exists()), ("# Bread\n\nFlour\n", false));
    // Deleting the note that's open leaves you at home, with nothing open.
    assert!(w.rt.state.home);
    // Its word still counts on the day it was written, and once only when it's back.
    let today = |w: &Window| whorl::stats::words_by_day(&w.rt.state.journal).get(&whorl::journal::today()).copied();
    assert_eq!(today(&w), Some(1));
    w.click("toast-undo");
    assert_eq!((read(&there).as_str(), gone.exists()), ("# Bread\n\nFlour\n", false));
    w.reads("Flour\n");
    assert_eq!(today(&w), Some(1));
}

#[test]
fn enter_is_a_new_line_in_a_thought() {
    let mut w = Window::day("lines", "");
    w.write("One\ta\nb\n- x\n\ty\n\n\nafter\r1. n\nm\r\rTwo");
    w.settle();
    let source = "One\n\n- a\\\n  b\n\n  * x\n    * y\n\n  after\n- 1. n\n  2. m\n\nTwo\n";
    w.reads(source);
    assert_eq!(read(&w.file()), source);
    assert_eq!(whorl::tree::Tree::parse(source).source(), source);
}

#[test]
fn a_paragraph_that_branched_keeps_its_lines_and_its_list() {
    let mut w = Window::day("boxed", "One\n\n- a\n");
    w.click(&field_key(w.id("One")));
    w.press(Key::End);
    w.write("\n- x\ny");
    let source = "One\n* x\n* y\n\n- a\n";
    w.reads(source);
    assert_eq!(whorl::tree::Tree::parse(source).source(), source);
    for _ in 0..4 {
        w.ctrl('z');
    }
    w.reads("One\n\n- a\n");
}

#[test]
fn alt_and_an_arrow_goes_from_thought_to_thought() {
    let mut w = Window::day("hop", "One two.\n\n- a b\n  - c\n- d\n\nThree.\n");
    w.press(Key::Escape);
    for (key, to) in [(Key::Right, "One two."), (Key::Right, "a b"), (Key::Right, "c"), (Key::Right, "c"), (Key::Left, "a b"), (Key::Down, "d"), (Key::Up, "a b"), (Key::Left, "One two."), (Key::Down, "Three."), (Key::Down, "Three.")] {
        w.alt(key);
        assert_eq!(w.here(), to);
    }
    w.write("!");
    w.reads("One two.\n\n- a b\n  - c\n- d\n\nThree.!\n");
}

/// The page slides along to a new column, and back when it goes, rather than jumping.
#[test]
fn the_page_slides_along() {
    let mut w = Window::day("slides", "One.\n\n- a\n  - b\n");
    w.click(&field_key(w.id("b")));
    let steps = |w: &mut Window| -> Vec<f32> {
        let mut last = w.rt.state.seen.get().1;
        (0..60).map(|_| {
            w.rt.frame(1.0 / 60.0);
            let x = w.rt.state.seen.get().1;
            x - std::mem::replace(&mut last, x)
        }).collect()
    };
    let start = w.rt.state.seen.get().1;
    assert_eq!(start, 0.0);
    w.rt.key(KeyEvent { key: Key::Tab, mods: Mods::default() });
    let on = steps(&mut w);
    assert!(on.iter().all(|s| (0.0..60.0).contains(s)) && on.iter().sum::<f32>() > 200.0, "{on:?}");
    w.rt.key(KeyEvent { key: Key::Backspace, mods: Mods::default() });
    let back = steps(&mut w);
    assert!(back.iter().all(|s| (-60.0..=0.0).contains(s)), "{back:?}");
    w.settle();
    assert!(w.rt.state.seen.get().1 < 1.0, "{}", w.rt.state.seen.get().1);
}

impl Window {
    fn note(&mut self, title: &str) -> String {
        self.ctrl('n');
        self.settle();
        self.write(title);
        self.settle();
        note_key(&self.folder.join(format!("Notes/{title}.whorl")))
    }

}

#[test]
fn a_note_in_the_sidebar_has_a_menu() {
    let mut w = Window::day("menu", "Now.\n");
    let (bread, soup) = (w.note("Bread"), w.note("Soup"));
    // Deleting a note that isn't open leaves you where you are, and so does bringing it back.
    w.right_click(&bread);
    w.click("menu-delete");
    let gone = w.folder.join("Deleted/Bread.whorl");
    assert!(gone.exists() && w.rt.find(&bread).is_none());
    assert_eq!(w.rt.state.name(), "Soup");
    w.click("toast-undo");
    assert!(!gone.exists() && w.rt.find(&bread).is_some());
    assert_eq!(w.rt.state.name(), "Soup");
    // Renaming opens it with the old name ready to type over, from the keyboard as well.
    w.right_click(&bread);
    w.press(Key::Down);
    w.press(Key::Enter);
    w.settle();
    w.write("Toast");
    w.settle();
    assert!(w.folder.join("Notes/Toast.whorl").exists() && !w.folder.join("Notes/Bread.whorl").exists());
    // Right-clicking another moves the menu to it, and Escape puts it away.
    w.right_click(&soup);
    let toast = note_key(&w.folder.join("Notes/Toast.whorl"));
    w.right_click(&toast);
    assert!(w.rt.state.menu.as_ref().is_some_and(|m| m.on == whorl::app::On::Page(w.rt.state.page.clone())));
    w.press(Key::Escape);
    w.settle();
    assert!(w.rt.state.menu.is_none());
    w.write("!");
    assert_eq!(w.rt.state.name(), "Toast!");
    w.right_click(&format!("day-{}", today()));
    assert!(w.rt.find("menu-copy").is_some() && w.rt.find("menu-delete").is_some());
}

#[test]
fn a_day_can_be_deleted_and_brought_back() {
    let day = today().yesterday().unwrap();
    let mut w = Window::vault("delete-day", &[(&format!("{day}.whorl"), "Rained all day.\n"), ("TODAY.whorl", "Now.\n")]);
    let (file, gone) = (w.folder.join(format!("{day}.whorl")), w.folder.join(format!("Deleted/{day}.whorl")));
    // From the sidebar, without opening it: you stay where you were.
    w.right_click(&format!("day-{day}"));
    w.click("menu-delete");
    assert!(!file.exists() && read(&gone) == "Rained all day.\n");
    assert!(!w.rt.state.journal.days.contains_key(&day) && w.rt.state.page == Page::Day(today()));
    w.click("toast-undo");
    assert!(read(&file) == "Rained all day.\n" && !gone.exists());
    assert!(w.rt.state.journal.days.contains_key(&day));
    // The open one, from the bar: that leaves you at home.
    w.go(Page::Day(day));
    w.settle();
    w.click("delete-note");
    assert!(!file.exists() && gone.exists() && w.rt.state.home);
    // Written in again since, Undo leaves the deleted one where it is, rather than make a second.
    std::fs::write(&file, "Sun later.\n").unwrap();
    w.click("toast-undo");
    assert!(read(&file) == "Sun later.\n" && gone.exists());
}

#[test]
fn an_empty_day_can_be_deleted() {
    let day = today().yesterday().unwrap();
    let mut w = Window::vault("delete-empty-day", &[("TODAY.whorl", "Now.\n")]);
    let file = w.folder.join(format!("{day}.whorl"));
    assert!(!file.exists());
    // From the bar, with nothing written in it: it closes, home with nothing open, and no file made.
    w.go(Page::Day(day));
    w.settle();
    assert!(w.rt.find("delete-note").is_some());
    w.click("delete-note");
    assert!(w.rt.state.home && !file.exists());
    // From the sidebar, while it's open: the menu has a Delete for it too.
    w.go(Page::Day(day));
    w.settle();
    w.right_click(&format!("day-{day}"));
    assert!(w.rt.find("menu-delete").is_some());
    w.click("menu-delete");
    assert!(w.rt.state.home && !file.exists());
}

#[test]
fn days_in_the_sidebar_are_just_their_dates() {
    let day = jiff::civil::date(today().year(), today().month(), 1);
    let day = if day == today() { today().yesterday().unwrap() } else { day };
    let w = Window::vault("day-names", &[(&format!("{day}.whorl"), "Secret first words.\n")]);
    let all = w.rt.elements();
    let key = format!("day-{day}");
    let at = all.iter().find(|e| e.key.as_deref() == Some(key.as_str())).expect("the day's row").path.clone();
    let row: String = all.iter().filter(|e| e.path.starts_with(&at)).filter_map(|e| e.text.clone()).collect::<Vec<_>>().join(" ");
    assert!(!row.contains("Secret"), "{row}");
    assert!(row.contains(&day.strftime("%A %-d").to_string()), "{row}");
}

#[test]
fn the_menu_opens_at_the_pointer_at_any_size() {
    let mut w = Window::day("menu-zoom", "Now.\n");
    let bread = w.note("Bread");
    w.rt.update(|s, _| s.set_zoom(1.3));
    w.settle();
    w.right_click(&bread);
    let (x, y) = w.rt.find(&bread).unwrap();
    let at = w.rt.presented("menu").unwrap().0;
    assert!((at[0] - x).abs() < 2.0 && (at[1] - y).abs() < 2.0, "{at:?} {x} {y}");
}

#[test]
fn search_forgives_and_remembers() {
    let mut w = Window::day("forgives", "We don’t go to the café.\n\n- Ice cream by the river\n\nThe bakery has gone.\n\nGoing home.\n");
    let first = |w: &mut Window, query: &str| {
        w.ctrl('k');
        w.write(query);
        let found = w.rt.state.palette.as_ref().unwrap().offers.first().map(|o| o.label.clone()).unwrap_or_default();
        w.press(Key::Escape);
        w.settle();
        found
    };
    for (query, found) in [
        ("don't", "We don’t go to the café."), ("cafe", "We don’t go to the café."), ("bakrey", "The bakery has gone."), ("icecream", "Ice cream by the river"), ("go", "We don’t go to the café."),
        ("\"has gone\"", "The bakery has gone."), ("\"gone has\"", ""), ("river bakery", "Ice cream by the river"), ("theme", "Light mode"), ("new note", "New note"), ("zzz", ""),
    ] {
        assert_eq!(first(&mut w, query), found, "{query}");
    }
    let (soup, _) = (w.note("Soup one"), w.note("Soup two"));
    assert_eq!(first(&mut w, "soup"), "Soup two");
    w.ctrl('k');
    w.write("soup");
    w.press(Key::Down);
    w.press(Key::Enter);
    w.settle();
    assert_eq!(w.rt.state.name(), "Soup one");
    assert_eq!(first(&mut w, "soup"), "Soup one");
    assert!(w.rt.find(&soup).is_some());
}

#[test]
fn notes_go_in_folders() {
    let mut w = Window::day("folders", "Now.\n");
    let notes = w.folder.join("Notes");
    let bread = w.note("Bread");
    let soup = w.note("Soup");
    // From a note's menu, into a new folder.
    w.right_click(&soup);
    w.click("menu-move");
    w.click("menu-new-folder");
    w.write("Food\n");
    w.settle();
    assert!(notes.join("Food/Soup.whorl").exists() && !notes.join("Soup.whorl").exists());
    assert_eq!(w.rt.state.page, Page::Note(notes.join("Food/Soup.whorl")));
    // Dragged on to it.
    let folder = format!("folder-{}", notes.join("Food").display());
    let ((x, y), (tx, ty)) = (w.rt.find(&bread).unwrap(), w.rt.find(&folder).unwrap());
    w.rt.pointer_move(x, y);
    w.rt.pointer_down(x, y);
    for n in 1..=10 {
        let t = n as f32 / 10.0;
        w.rt.pointer_move(x + (tx - x) * t, y + (ty - y) * t);
        w.rt.frame(1.0 / 60.0);
    }
    w.rt.pointer_up(tx, ty);
    w.settle();
    assert!(notes.join("Food/Bread.whorl").exists() && w.rt.state.over.is_none());
    // Dropped on a note already in a folder, it goes in that folder too, not just on the name.
    w.click("new-note");
    w.settle();
    w.write("Toast");
    w.settle();
    let toast = note_key(&notes.join("Toast.whorl"));
    let inside = note_key(&notes.join("Food/Bread.whorl"));
    let ((x, y), (tx, ty)) = (w.rt.find(&toast).unwrap(), w.rt.find(&inside).unwrap());
    w.rt.pointer_move(x, y);
    w.rt.pointer_down(x, y);
    for n in 1..=10 {
        let t = n as f32 / 10.0;
        w.rt.pointer_move(x + (tx - x) * t, y + (ty - y) * t);
        w.rt.frame(1.0 / 60.0);
    }
    w.rt.pointer_up(tx, ty);
    w.settle();
    assert!(notes.join("Food/Toast.whorl").exists() && !notes.join("Toast.whorl").exists());
    w.go(Page::Note(notes.join("Food/Soup.whorl")));
    w.settle();
    // A new title keeps the open note in its folder, and a new note joins it there.
    w.click("title-field");
    w.press(Key::End);
    w.write("s");
    w.settle();
    assert!(notes.join("Food/Soups.whorl").exists());
    w.ctrl('n');
    w.settle();
    w.write("Cake");
    w.settle();
    assert!(notes.join("Food/Cake.whorl").exists());
    // Renaming the folder takes the open note with it.
    w.right_click(&folder);
    w.click("menu-rename");
    w.write("Kitchen\n");
    w.settle();
    assert_eq!(w.rt.state.page, Page::Note(notes.join("Kitchen/Cake.whorl")));
    w.click("title-field");
    w.press(Key::End);
    w.write("\nFlour");
    w.settle();
    assert_eq!(read(&notes.join("Kitchen/Cake.whorl")), "# Cake\n\nFlour\n");
    // Deleting it keeps everything, and Undo puts it back.
    let folder = format!("folder-{}", notes.join("Kitchen").display());
    w.right_click(&folder);
    w.click("menu-delete");
    assert!(w.folder.join("Deleted/Kitchen/Cake.whorl").exists() && !notes.join("Kitchen").exists());
    assert_eq!(w.rt.state.page, Page::Day(today()));
    w.click("toast-undo");
    assert!(notes.join("Kitchen/Cake.whorl").exists());
    assert_eq!(w.rt.state.journal.notes.len(), 4);
    // Closed, its notes are out of the way.
    let cake = note_key(&notes.join("Kitchen/Cake.whorl"));
    assert!(w.rt.find(&cake).is_some());
    w.click(&folder);
    assert!(w.rt.find(&cake).is_none());
    // Escape gives up on a new one.
    w.click("new-folder");
    w.write("No");
    w.press(Key::Escape);
    w.settle();
    assert!(!notes.join("No").exists() && w.rt.state.naming.is_none());
}

#[test]
fn vaults_are_kept_apart() {
    let mut w = Window::day("vaults", "Home.\n");
    let home = w.folder.clone();
    let work = home.join("Work vault");
    std::fs::create_dir_all(&work).unwrap();
    w.write("More");
    let to = work.clone();
    w.rt.update(move |s, tx| s.open_vault(to, tx));
    w.settle();
    assert_eq!(read(&home.join(format!("{}.whorl", today()))), "Home.\n\nMore\n");
    w.write("Work.");
    w.settle();
    assert_eq!(read(&work.join(format!("{}.whorl", today()))), "Work.\n");
    w.click("vault");
    w.click(&format!("menu-vault-{}", home.file_name().unwrap().to_str().unwrap()));
    w.reads("Home.\n\nMore\n");
    assert_eq!(w.rt.state.vaults().len(), 2);
    // Off the list, but still on the disk.
    w.click("vault");
    w.click("menu-forget");
    assert_eq!((w.rt.state.journal.folder.clone(), w.rt.state.vaults().len()), (work, 1));
    assert!(home.join(format!("{}.whorl", today())).exists());
}

#[test]
fn thoughts_can_be_hidden() {
    let source = "One.\n\n- a\n  - b\n    - c\n\nTwo.\n";
    let mut w = Window::day("alone", source);
    let (one, c) = (w.id("One."), w.id("c"));
    w.rt.update(move |s, tx| s.focus(c, Some(0), tx));
    w.settle();
    w.click("alone");
    assert!(w.rt.find(&block_key(c)).is_none());
    assert_eq!((w.here(), w.rt.state.seen.get().1), ("One.", 0.0));
    assert_eq!(w.rt.presented(&block_key(one)).unwrap().0[2], 748.0);
    // Nothing is lost, and Tab has somewhere to go, so they come back.
    w.reads(source);
    w.write("\tnew");
    w.settle();
    assert!(!w.rt.state.alone && w.rt.find(&block_key(c)).is_some());
    w.reads("One.\n\n- a\n  - b\n    - c\n- new\n\nTwo.\n");
    w.ctrl('e');
    w.ctrl('e');
    w.settle();
    assert!(w.rt.find(&block_key(c)).is_some());
}

/// However tall the window and wherever it's scrolled to, a list shows whole rows.
#[test]
fn the_sidebar_never_cuts_a_name_in_two() {
    for tall in [420.0, 613.0, 860.0] {
        let mut w = Window::sized("rows", "Now.\n", (1280.0, tall));
        for n in 0..20 {
            std::fs::create_dir_all(w.folder.join("Notes")).unwrap();
            std::fs::write(w.folder.join(format!("Notes/{n}.whorl")), "x\n").unwrap();
            let day = today().checked_sub(jiff::ToSpan::days(n * 9 + 1)).unwrap();
            std::fs::write(w.folder.join(format!("{day}.whorl")), "x\n").unwrap();
        }
        let f = w.folder.clone();
        w.rt.update(move |s, _| {
            s.journal = whorl::journal::Journal::open(f);
            s.listed += 1;
        });
        w.settle();
        for (n, key) in whorl::app::LISTS.into_iter().enumerate() {
            let [_, y, _, h] = w.rt.presented(key).unwrap().0;
            assert!(h >= 32.0 && h % 32.0 == 0.0 && y + h <= tall - 48.0, "{tall} {key} {y} {h}");
            w.rt.update(move |_, tx| tx.scroll_to_instant(key, 0.0, 45.0));
            w.settle();
            w.settle();
            assert!((w.rt.state.lists[n].get() - 32.0).abs() < 0.6, "{tall} {key} {}", w.rt.state.lists[n].get());
        }
    }
}

#[test]
fn the_sidebar_can_be_resized() {
    let mut w = Window::day("resize", "Now.\n");
    for n in 0..9 {
        w.note(&format!("Note {n}"));
    }
    let drag = |w: &mut Window, key: &str, dx: f32, dy: f32| {
        let (x, y) = w.rt.find(key).unwrap();
        w.rt.pointer_move(x, y);
        w.rt.pointer_down(x, y);
        for n in 1..=10 {
            w.rt.pointer_move(x + dx * n as f32 / 10.0, y + dy * n as f32 / 10.0);
            w.rt.frame(1.0 / 60.0);
        }
        w.rt.pointer_up(x + dx, y + dy);
        w.settle();
    };
    drag(&mut w, "side-edge", 80.0, 0.0);
    assert_eq!((w.rt.state.side_w, w.rt.presented("notes").unwrap().0[2]), (344.0, 344.0));
    drag(&mut w, "side-edge", -900.0, 0.0);
    assert_eq!(w.rt.state.side_w, 200.0);
    drag(&mut w, "split", 0.0, -130.0);
    assert_eq!(w.rt.presented("notes").unwrap().0[3], 5.0 * 32.0);
    drag(&mut w, "split", 0.0, 900.0);
    assert_eq!(w.rt.presented("notes").unwrap().0[3], 9.0 * 32.0);
}

#[test]
fn the_text_size_can_be_changed() {
    let mut w = Window::day("sizes", "Now.\n");
    w.ctrl(',');
    assert!(w.rt.state.settings);
    for _ in 0..4 {
        w.click("bigger");
    }
    assert_eq!(w.rt.state.zoom, 1.4);
    // The sidebar is still there.
    assert!(w.rt.find("days").is_some());
    w.click("size-reset");
    assert_eq!(w.rt.state.zoom, 1.0);
    w.press(Key::Escape);
    w.settle();
    assert!(!w.rt.state.settings);
    // Ctrl and the wheel, over the writing.
    let (x, y) = w.rt.find("page").unwrap();
    w.rt.pointer_move(x, y);
    for _ in 0..3 {
        w.rt.magnify_event(rune::MagnifyEvent::new(0.2).at(x, y).wheel(true));
        w.rt.frame(1.0 / 60.0);
    }
    assert_eq!(w.rt.state.zoom, 1.3);
}

#[test]
fn settings_change_what_they_say() {
    let mut w = Window::day("settings", "Now.\n");
    w.click("settings-open");
    assert!(w.rt.state.settings);
    w.click("theme-dark");
    assert_eq!(w.rt.state.dark, Some(true));
    w.click("theme-system");
    assert_eq!(w.rt.state.dark, None);
    let fold = w.rt.state.fold;
    w.click("fold-setting");
    assert_eq!(w.rt.state.fold, !fold);
    let spelling = w.rt.state.spelling;
    w.click("spelling-setting");
    assert_eq!(w.rt.state.spelling, !spelling);
    // A copy built here has nothing to look for, so asking changes nothing.
    w.click("check-now");
    assert_eq!(w.rt.state.updates, whorl::app::Updates::Unknown);
    // What the look finds is said in the settings, not over the page.
    w.rt.update(|s, _| s.updated(whorl::update::News::Out("9.9.9".into())));
    w.settle();
    assert!(w.rt.state.toast.is_none());
    assert!(w.rt.find("download").is_some());
    w.click("settings-close");
    assert!(!w.rt.state.settings);
}

#[test]
fn sync_is_in_the_settings_and_the_palette() {
    let mut w = Window::day("sync-ui", "Now.\n");
    w.click("settings-open");
    assert!(w.rt.find("sync-server-field").is_some());
    assert!(w.rt.find("sync-token-field").is_some());
    assert!(w.rt.find("sync-vault-field").is_some());
    assert!(w.rt.find("sync-now").is_some());
    w.click("sync-server-field");
    w.write("http://127.0.0.1:9");
    w.settle();
    assert_eq!(w.rt.state.sync_server.text, "http://127.0.0.1:9");
    w.click("settings-close");
    // In the palette, under Ctrl+K, as Sync now.
    w.ctrl('k');
    w.write("sync now");
    let at = w.rt.state.palette.as_ref().unwrap().offers.iter().position(|o| o.label == "Sync now").expect("Sync now is offered");
    for _ in 0..at {
        w.press(Key::Down);
    }
    w.press(Key::Enter);
    w.settle();
    // With no token there's nothing to sync with, but what was typed is kept.
    assert_eq!(w.rt.state.sync_status, whorl::app::SyncStatus::NotSet);
    assert!(read(&w.folder.join(".whorl-sync")).contains("server\thttp://127.0.0.1:9"));
}

#[test]
fn updating_the_server_is_in_the_settings_and_the_palette() {
    let mut w = Window::day("server-update-ui", "Now.\n");
    w.click("settings-open");
    assert!(w.rt.find("update-server").is_some());
    assert_eq!(w.rt.state.server_update, whorl::app::ServerUpdate::Unknown);

    // What the server answers is said in the settings.
    let info = |version: &str, updating: bool, latest: Option<&str>, error: Option<&str>| {
        whorl::sync::ServerResult {
            attempt: 0,
            result: Ok(whorl::sync::ServerOutcome::Info(whorl::sync::ServerInfo {
                version: version.into(),
                updating,
                latest: latest.map(str::to_owned),
                error: error.map(str::to_owned),
            })),
        }
    };
    w.rt.update(|s, _| s.server_done(info("0.9.2", false, None, None)));
    assert_eq!(w.rt.state.server_update, whorl::app::ServerUpdate::Known("0.9.2".into()));
    w.rt.update(|s, _| s.server_done(info("0.9.2", true, Some("0.10.0"), None)));
    assert_eq!(w.rt.state.server_update, whorl::app::ServerUpdate::Updating("0.10.0".into()));
    let updated = whorl::sync::ServerResult { attempt: 0, result: Ok(whorl::sync::ServerOutcome::Updated("0.10.0".into())) };
    w.rt.update(|s, _| s.server_done(updated));
    assert_eq!(w.rt.state.server_update, whorl::app::ServerUpdate::Updated("0.10.0".into()));
    // A stale answer (another look was asked for since) lands nowhere.
    let stale = whorl::sync::ServerResult { attempt: 99, result: Ok(whorl::sync::ServerOutcome::TooOld) };
    w.rt.update(|s, _| s.server_done(stale));
    assert_eq!(w.rt.state.server_update, whorl::app::ServerUpdate::Updated("0.10.0".into()));
    w.rt.update(|s, _| s.server_done(whorl::sync::ServerResult { attempt: 0, result: Ok(whorl::sync::ServerOutcome::TooOld) }));
    assert_eq!(w.rt.state.server_update, whorl::app::ServerUpdate::TooOld);
    w.click("settings-close");

    // In the palette, under Ctrl+K.
    w.ctrl('k');
    w.write("update server");
    let offers = &w.rt.state.palette.as_ref().unwrap().offers;
    assert!(offers.iter().any(|o| o.label == "Update server"));
}

#[test]
fn notes_sort_by_name_or_last_edited() {
    let mut w = Window::day("sort", "Now.\n");
    let (b, a, c) = (w.note("Bread"), w.note("apples"), w.note("Cheese"));
    let order = |w: &Window| {
        let mut at: Vec<(f32, &str)> = [&a, &b, &c].iter().map(|k| (w.rt.presented(k).unwrap().0[1], k.as_str())).collect();
        at.sort_by(|x, y| x.0.total_cmp(&y.0));
        at.into_iter().map(|(_, k)| k.to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(order(&w), [c.clone(), a.clone(), b.clone()]);
    w.click("sort");
    w.click("menu-by-name");
    assert!(w.rt.state.by_name);
    assert_eq!(order(&w), [a.clone(), b.clone(), c.clone()]);
    w.click("sort");
    w.click("menu-by-date");
    assert_eq!(order(&w), [c, a, b]);
}

#[test]
fn the_notes_grow_before_they_scroll() {
    let mut w = Window::day("grow", "Now.\n");
    for n in 0..14 {
        w.note(&format!("Note {n}"));
    }
    // More than half the sidebar, all of them in view.
    assert_eq!(w.rt.presented("notes").unwrap().0[3], 14.0 * 32.0);
}

#[test]
fn home_shows_actions_and_recent_notes_and_typing_does_nothing() {
    let mut w = Window::day_files("home", "Today's words\n", &[("Notes/Soup.whorl", "# Soup\n\nHot.\n")]);
    w.click("home");
    assert!(w.rt.state.home);
    assert!(w.rt.find("home-today").is_some() && w.rt.find("home-recent").is_some() && w.rt.find("home-shortcuts").is_none());
    w.write("nope");
    w.settle();
    assert_eq!(read(&w.file()), "Today's words\n");
    w.click("home-today");
    assert!(!w.rt.state.home);
}

#[test]
fn double_clicking_a_note_in_the_sidebar_renames_it() {
    let mut w = Window::day_files("dblrename", "", &[("Notes/Soup.whorl", "# Soup\n\nHot.\n")]);
    let notes = w.folder.join("Notes");
    let soup = note_key(&notes.join("Soup.whorl"));
    w.click_wait(&soup, 0.05);
    w.click_wait(&soup, 0.05);
    w.settle();
    assert_eq!(w.rt.state.page, Page::Note(notes.join("Soup.whorl")));
    w.write("Stew\n");
    w.settle();
    assert!(notes.join("Stew.whorl").exists() && !notes.join("Soup.whorl").exists());
    assert_eq!(read(&notes.join("Stew.whorl")), "# Stew\n\nHot.\n");
}

#[test]
fn an_unusable_vault_name_in_settings_leaves_the_saved_sync_place_alone() {
    let saved = "server\thttp://127.0.0.1:9\nvault\tJournal\ndevice\tDesktop\nrev\t7\nbase\tabc\tNotes/A.whorl\n";
    let mut w = Window::day_files("syncbadname", "One.\n", &[(".whorl-sync", saved)]);
    w.click("settings-open");
    w.rt.update(|s, _| {
        s.sync_server = rune::TextEdit::new("http://127.0.0.1:9");
        s.sync_vault = rune::TextEdit::new("Bad.Name");
    });
    w.settle();
    w.rt.update(|s, tx| s.sync_now(tx));
    w.settle();
    assert_eq!(
        w.rt.state.sync_status,
        whorl::app::SyncStatus::Failed("Vault names can hold letters, numbers, spaces, - and _.".into()),
        "{:?}",
        w.rt.state.sync_status
    );
    assert_eq!(read(&w.folder.join(".whorl-sync")), saved, "rev and base survive a typo");
}
