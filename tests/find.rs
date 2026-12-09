//! Find and replace in the open page, driven as a person drives it.

mod shot;

use rune::{Key, Mods};
use shot::Shot;
use whorl::app::{Page, field_key};
use whorl::search::occurrences;

const DAY: &str = "The bakery has gone.\n\n- Ice cream by the river\n  - the Bakery on the corner was lovely\n\nWalked past a bakery today.\n";

fn shift(s: &mut Shot, key: Key) {
    s.key(key, Mods { shift: true, ..Mods::default() });
}

/// Where the current match is, as the block's text and the match in it.
fn current(s: &Shot) -> (String, String) {
    let f = s.rt.state.find.as_ref().expect("the find bar is open");
    let (id, r) = f.hits[f.at.expect("a current match")].clone();
    let body = &s.rt.state.tree[id].body;
    (body.text.clone(), body.text[r].to_owned())
}

#[test]
fn matches_ignore_case_accents_and_curly_quotes() {
    let text = "The Bakery, the bakerY, a café and don’t";
    assert_eq!(occurrences("bakery", text).len(), 2);
    let found = occurrences("CAFE", text);
    assert_eq!(&text[found[0].clone()], "café");
    assert_eq!(occurrences("don't", text).len(), 1);
    assert!(occurrences("", text).is_empty());
    assert!(occurrences("zzz", text).is_empty());
    // A decomposed accent belongs to the letter it sits on.
    let nfd = "cafe\u{301} au lait";
    let found = occurrences("cafe", nfd);
    assert_eq!(&nfd[found[0].clone()], "cafe\u{301}");
    // Matches don't overlap.
    assert_eq!(occurrences("aa", "aaaa").len(), 2);
}

#[test]
fn ctrl_f_finds_in_the_entry_and_the_thoughts() {
    let mut s = Shot::new("find-lights", &[("TODAY.whorl", DAY)], false);
    s.ctrl('f');
    assert!(s.rt.state.find.is_some());
    s.write("bakery");
    let f = s.rt.state.find.as_ref().unwrap();
    assert_eq!(f.hits.len(), 3);
    assert!(f.at.is_some());
    // Enter steps on, round the page and back.
    let first = f.at;
    s.press(Key::Enter);
    let next = s.rt.state.find.as_ref().unwrap().at;
    assert_eq!(next, first.map(|i| (i + 1) % 3));
    shift(&mut s, Key::Enter);
    assert_eq!(s.rt.state.find.as_ref().unwrap().at, first);
    s.press(Key::Down);
    s.press(Key::Up);
    assert_eq!(s.rt.state.find.as_ref().unwrap().at, first);
}

#[test]
fn stepping_shows_the_match_in_its_block() {
    let mut s = Shot::new("find-shows", &[("TODAY.whorl", DAY)], false);
    s.ctrl('f');
    s.write("corner");
    let (block, matched) = current(&s);
    assert_eq!(matched, "corner");
    assert!(block.contains("corner"));
    // The thought is the one lit, with its selection on the match.
    let id = s.rt.state.me.expect("the block is lit");
    assert_eq!(s.rt.state.tree[id].body.text, block);
    let r = s.rt.state.tree[id].body.range();
    assert_eq!(&block[r.0..r.1], "corner");
    // Still typing in the find bar, not the page.
    s.write("s");
    assert!(s.rt.state.find.is_some());
    assert_eq!(s.rt.state.find.as_ref().unwrap().query.text, "corners");
}

#[test]
fn no_matches_is_said_and_nothing_changes() {
    let mut s = Shot::new("find-none", &[("TODAY.whorl", DAY)], false);
    let before = s.rt.state.tree.source();
    s.ctrl('f');
    s.write("zebra");
    assert!(s.rt.state.find.as_ref().unwrap().hits.is_empty());
    s.press(Key::Enter);
    assert_eq!(s.rt.state.tree.source(), before);
}

#[test]
fn replace_all_is_one_step_that_undo_takes_back() {
    let mut s = Shot::new("find-all", &[("TODAY.whorl", DAY)], false);
    let before = s.rt.state.tree.source();
    s.ctrl('f');
    s.write("bakery");
    s.ctrl('h');
    s.write("loaf");
    s.click("find-replace-all");
    let after = s.rt.state.tree.source();
    assert!(!after.contains("akery"), "{after}");
    assert_eq!(after.matches("loaf").count(), 3);
    assert!(s.rt.state.find.as_ref().unwrap().hits.is_empty());
    s.ctrl('z');
    assert_eq!(s.rt.state.tree.source(), before);
}

#[test]
fn replace_one_then_the_next_is_current() {
    let mut s = Shot::new("find-one", &[("TODAY.whorl", DAY)], false);
    s.ctrl('f');
    s.write("bakery");
    assert_eq!(s.rt.state.find.as_ref().unwrap().hits.len(), 3);
    s.ctrl('h');
    s.write("loaf");
    s.press(Key::Enter);
    let f = s.rt.state.find.as_ref().unwrap();
    assert_eq!(f.hits.len(), 2);
    let (block, matched) = current(&s);
    assert_eq!(matched, "Bakery", "{block}");
    assert!(s.rt.state.tree.source().contains("loaf"));
}

#[test]
fn escape_closes_and_leaves_the_match_selected() {
    let mut s = Shot::new("find-close", &[("TODAY.whorl", DAY)], false);
    s.ctrl('f');
    s.write("river");
    s.press(Key::Escape);
    assert!(s.rt.state.find.is_none());
    let id = s.rt.state.me.expect("the caret went back to the match");
    let body = &s.rt.state.tree[id].body;
    assert_eq!(&body.text[body.range().0..body.range().1], "river");
    assert!(s.rt.find(&field_key(id)).is_some());
    // The caret is back in the writing, so typing replaces the selected match.
    s.write("!");
    let source = s.rt.state.tree.source();
    assert!(source.contains("Ice cream by the !"), "{source}");
}

#[test]
fn opening_another_page_looks_again_there() {
    let mut s = Shot::new("find-turn", &[("TODAY.whorl", DAY)], false);
    s.ctrl('f');
    s.write("bakery");
    s.go(Page::Note("/nowhere/note.md".into()));
    assert!(s.rt.state.find.as_ref().unwrap().hits.is_empty());
}
