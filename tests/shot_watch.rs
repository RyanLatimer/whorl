//! The window after a page has changed outside Whorl, from sync: it's read again, a note has
//! appeared in the sidebar, and the toast says what happened.
//! Run with `cargo test --features shots --test shot_watch -- --ignored`.

mod shot;

#[test]
#[ignore]
fn watch() {
    let day = "The bakery on the corner has finally gone. Someone has put up a sign about a new place over the road, and the queue there was out the door.\n\n- I stood in it anyway, which was a mistake.\n  - What else am I still not doing?\n    - Ringing my sister back.\n- Twenty minutes is nothing, the walk is the point.\n\nRain by four. Read in the garden until the light went, then made soup from what was left.\n";
    let files = [
        ("TODAY.whorl", day),
        ("Notes/Sourdough.whorl", "# Sourdough\n\nFeed at seven and keep it somewhere warm. 100g flour, 100g water.\n"),
        ("Notes/Books to read.whorl", "# Books to read\n\n- Piranesi\n- The Overstory\n- Stoner\n"),
    ];
    let mut s = shot::Shot::new("watch", &files, false);
    // From the phone, through sync: a new paragraph on today, and a note that didn't exist before.
    let today = s.folder.join(format!("{}.whorl", whorl::journal::today()));
    let mut changed = day.to_owned();
    changed.push_str("\nRang the bakery. They reopen on Monday, so the walk wasn’t wasted after all.\n");
    std::fs::write(today, changed).unwrap();
    std::fs::write(s.folder.join("Notes/Sourdough starter.whorl"), "# Sourdough starter\n\nSaturday’s loaf: 80% hydration, cold proof overnight.\n").unwrap();
    for _ in 0..180 {
        s.rt.frame(1.0 / 60.0);
    }
    s.save("watch");
}
