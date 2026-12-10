//! Screenshot of find and replace. Run with `cargo test --features shots --test shot_find -- --ignored`.
mod shot;

use rune::Key;

#[test]
#[ignore]
fn find() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/the-long-way.whorl")).unwrap();
    let mut s = shot::Shot::new("find", &[("TODAY.whorl", &src)], false);
    s.ctrl('f');
    s.write("bus");
    s.ctrl('h');
    s.write("tram");
    // Down from the replace field goes to the next match.
    s.press(Key::Down);
    assert!(s.rt.state.palette.is_none(), "the find bar is what should be open");
    let f = s.rt.state.find.as_ref().expect("the find bar is open");
    assert_eq!((f.query.text.as_str(), f.with.text.as_str(), f.hits.len(), f.at), ("bus", "tram", 4, Some(1)));
    s.save("find");
}
