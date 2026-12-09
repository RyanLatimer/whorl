//! Checkboxes, highlights and spell check, driven as a person drives them: typed, clicked and
//! read back from the file.

mod shot;

use shot::Shot as Window;
use shot::read;

use rune::{Key, Mods};
use whorl::app::field_key;
use whorl::tree::Id;

impl Window {

    /// The block whose words, without any box, start with `starts`.
    fn id(&self, starts: &str) -> Id {
        let t = &self.rt.state.tree;
        t.order().into_iter().find(|&id| {
            let text = &t[id].body.text;
            let text = whorl::task::split(text).map_or(text.as_str(), |(_, rest)| rest);
            text.trim_start_matches(['\u{2610}', '\u{2611}']).trim_start().starts_with(starts)
        }).unwrap_or_else(|| panic!("no block starts with {starts}"))
    }

    /// The highlighted words of block `id`, as the text they cover.
    fn highlighted(&self, id: Id) -> Vec<String> {
        let body = &self.rt.state.tree[id].body;
        body.marks().iter().filter(|m| whorl::format::is_highlight(&m.mark)).map(|m| body.text[m.range()].to_owned()).collect()
    }
}

#[test]
fn a_box_is_typed_at_the_start_of_an_item() {
    let mut w = Window::day("typed", "");
    w.write("* [ ] milk\n[x] eggs");
    w.reads("* [ ] milk\n* [x] eggs\n");
    w.settle();
    assert_eq!(read(&w.file()), "* [ ] milk\n* [x] eggs\n");
}

#[test]
fn a_box_in_a_thought_is_typed_on_its_first_line() {
    let mut w = Window::day("thought-box", "One.\n\n- a\n");
    w.click(&field_key(w.id("a")));
    w.press(Key::Home);
    w.write("[x] ");
    w.reads("One.\n\n- [x] a\n");
}

#[test]
fn brackets_in_the_middle_of_writing_stay_text() {
    let mut w = Window::day("brackets", "");
    w.write("[ ] milk");
    w.reads("\\[ \\] milk\n");
    let w2 = Window::day("brackets-back", "\\[ \\] milk\n");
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
        let w = Window::day("stays", source);
        w.reads(source);
    }
}

#[test]
fn a_box_is_ticked_by_a_click_and_undone_by_undo() {
    let mut w = Window::day("tick", "* [ ] milk\n* [x] eggs\n");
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
    let mut w = Window::day("after-box", "* [ ] milk\n");
    w.click(&field_key(w.id("milk")));
    w.press(Key::Home);
    w.write("Oat ");
    // The space that was after the box stays, and the typed one goes before it.
    w.reads("* [ ] Oat  milk\n");
}

#[test]
fn enter_on_an_empty_box_leaves_the_list() {
    let mut w = Window::day("box-empty", "");
    w.write("* [ ] ");
    w.press(Key::Enter);
    assert!(!w.source().contains("[ ]"), "{}", w.source());
}

#[test]
fn highlights_are_typed_between_double_equals() {
    let mut w = Window::day("typed-hl", "");
    w.write("A ==bright== day");
    let id = w.id("A bright day");
    assert_eq!(w.highlighted(id), ["bright"]);
    w.reads("A ==bright== day\n");
}

#[test]
fn a_highlight_is_made_from_a_selection_and_removed_again() {
    let mut w = Window::day("hl-key", "Some words here.\n");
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
        let w = Window::day("hl-stays", source);
        w.reads(source);
    }
}

#[test]
fn spell_check_is_switched_from_the_palette_and_remembered() {
    let mut w = Window::day("spell", "Hello.\n");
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

