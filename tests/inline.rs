//! Checkboxes, highlights and spell check, driven as a person drives them: typed, clicked and
//! read back from the file.

use std::path::{Path, PathBuf};

use rune::{Env, Key, KeyEvent, Mods, Runtime, prefs::Prefs};
use whorl::app::{App, Page, field_key};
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
        let folder = std::env::temp_dir().join(format!("whorl-inline-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        if !source.is_empty() {
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(format!("{}.whorl", today())), source).unwrap();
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

    fn shift(&mut self, key: Key) {
        self.key(key, Mods { shift: true, ..Mods::default() });
    }

    fn ctrl(&mut self, c: char) {
        self.key(Key::Command(c), Mods { cmd: true, ctrl: true, ..Mods::default() });
    }

    /// Types, with `\n` for Enter, `\r` for Ctrl+Enter and `\t` for Tab.
    fn write(&mut self, words: &str) {
        for c in words.chars() {
            if c == '\r' {
                self.key(Key::Enter, Mods { cmd: true, ctrl: true, ..Mods::default() });
                continue;
            }
            self.press(match c {
                '\n' => Key::Enter,
                '\t' => Key::Tab,
                c => Key::Text(c.into()),
            });
        }
    }

    fn click(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("nothing on the page is called {key}"));
        self.click_at(x, y);
    }

    fn click_at(&mut self, x: f32, y: f32) {
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.settle();
    }

    /// The block whose words, without any box, start with `starts`.
    fn id(&self, starts: &str) -> Id {
        let t = &self.rt.state.tree;
        t.order().into_iter().find(|&id| {
            let text = &t[id].body.text;
            let text = whorl::task::split(text).map_or(text.as_str(), |(_, rest)| rest);
            text.trim_start_matches(['\u{2610}', '\u{2611}']).trim_start().starts_with(starts)
        }).unwrap_or_else(|| panic!("no block starts with {starts}"))
    }

    /// The source of the day as it would be saved.
    fn source(&self) -> String {
        self.rt.state.tree.source()
    }

    #[track_caller]
    fn reads(&self, source: &str) {
        assert_eq!(self.source(), source);
    }

    /// The highlighted words of block `id`, as the text they cover.
    fn highlighted(&self, id: Id) -> Vec<String> {
        let body = &self.rt.state.tree[id].body;
        body.marks().iter().filter(|m| whorl::format::is_highlight(&m.mark)).map(|m| body.text[m.range()].to_owned()).collect()
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[test]
fn a_box_is_typed_at_the_start_of_an_item() {
    let mut w = Window::new("typed", "");
    w.write("* [ ] milk\n[x] eggs");
    w.reads("* [ ] milk\n* [x] eggs\n");
    w.settle();
    assert_eq!(read(&w.file()), "* [ ] milk\n* [x] eggs\n");
}

#[test]
fn a_box_in_a_thought_is_typed_on_its_first_line() {
    let mut w = Window::new("thought-box", "One.\n\n- a\n");
    w.click(&field_key(w.id("a")));
    w.press(Key::Home);
    w.write("[x] ");
    w.reads("One.\n\n- [x] a\n");
}

#[test]
fn brackets_in_the_middle_of_writing_stay_text() {
    let mut w = Window::new("brackets", "");
    w.write("[ ] milk");
    w.reads("\\[ \\] milk\n");
    let w2 = Window::new("brackets-back", "\\[ \\] milk\n");
    let block = w2.id("milk");
    assert_eq!(w2.rt.state.tree[block].body.text, "[ ] milk");
    assert!(w2.rt.state.tree[block].body.marks().is_empty());
}

#[test]
fn boxes_read_back_as_boxes_and_stay_put() {
    for source in [
        "* [ ] milk\n* [x] eggs\n",
        "One.\n\n- [ ] a\n  - [x] b\n- c\n",
        "* [x] done, and then more\n\nAfter.\n",
        "\\[ \\] written out\n",
    ] {
        let w = Window::new("stays", source);
        w.reads(source);
    }
}

#[test]
fn a_box_is_ticked_by_a_click_and_undone_by_undo() {
    let mut w = Window::new("tick", "* [ ] milk\n* [x] eggs\n");
    let field = w.rt.presented(&field_key(w.id("milk"))).expect("the item is on the page").0;
    // The box is the first thing on the line, after the bullet's indent, and the first line is
    // about 24px tall from the top of the field.
    w.click_at(field[0] + 30.0, field[1] + 14.0);
    w.reads("* [x] milk\n* [x] eggs\n");
    w.ctrl('z');
    w.reads("* [ ] milk\n* [x] eggs\n");
    w.ctrl('z');
    w.reads("* [ ] milk\n* [x] eggs\n");
}

#[test]
fn letters_typed_at_the_start_of_a_box_go_after_it() {
    let mut w = Window::new("after-box", "* [ ] milk\n");
    w.click(&field_key(w.id("milk")));
    w.press(Key::Home);
    w.write("Oat ");
    // The space that was after the box stays, and the typed one goes before it.
    w.reads("* [ ] Oat  milk\n");
}

#[test]
fn enter_on_an_empty_box_leaves_the_list() {
    let mut w = Window::new("box-empty", "");
    w.write("* [ ] ");
    w.press(Key::Enter);
    assert!(!w.source().contains("[ ]"), "{}", w.source());
}

#[test]
fn highlights_are_typed_between_double_equals() {
    let mut w = Window::new("typed-hl", "");
    w.write("A ==bright== day");
    let id = w.id("A bright day");
    assert_eq!(w.highlighted(id), ["bright"]);
    w.reads("A ==bright== day\n");
}

#[test]
fn a_highlight_is_made_from_a_selection_and_removed_again() {
    let mut w = Window::new("hl-key", "Some words here.\n");
    w.click(&field_key(w.id("Some")));
    w.press(Key::Home);
    for _ in 0..4 {
        w.shift(Key::Right);
    }
    w.key(Key::Command('h'), Mods { cmd: true, ctrl: true, shift: true, ..Mods::default() });
    w.reads("==Some== words here.\n");
    w.key(Key::Command('h'), Mods { cmd: true, ctrl: true, shift: true, ..Mods::default() });
    w.reads("Some words here.\n");
}

#[test]
fn highlights_round_trip_beside_other_marks() {
    for source in ["==a== and **b** and ==c d==\n", "==*both*==\n", "a \\=\\= b\n", "x\\=\\=y and ==z==\n"] {
        let w = Window::new("hl-stays", source);
        w.reads(source);
    }
}

#[test]
fn spell_check_is_switched_from_the_palette_and_remembered() {
    let mut w = Window::new("spell", "Hello.\n");
    assert!(w.rt.state.spelling);
    w.ctrl('k');
    w.write("spell");
    w.press(Key::Enter);
    assert!(!w.rt.state.spelling);
    w.ctrl('k');
    w.write("spell");
    w.press(Key::Enter);
    assert!(w.rt.state.spelling);
}

