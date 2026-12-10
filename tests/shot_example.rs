//! Screenshot of the bundled example. Run with `cargo test --features shots --test shot_example -- --ignored`.

mod shot;

#[test]
#[ignore]
fn example() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/the-long-way.whorl")).unwrap();
    let mut s = shot::Shot::new("example", &[("TODAY.whorl", &src)], false);
    s.save("example");
}

#[test]
#[ignore]
fn example_dark() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/the-long-way.whorl")).unwrap();
    let mut s = shot::Shot::new("example-dark", &[("TODAY.whorl", &src)], true);
    s.save("example-dark");
}

/// An ordinary essay note, alone in its column. The website's essay picture.
#[test]
#[ignore]
fn essay() {
    essay_shot(false);
}

#[test]
#[ignore]
fn essay_dark() {
    essay_shot(true);
}

fn essay_shot(dark: bool) {
    use whorl::app::Page;
    let essay = "# On walking\n\nI have started taking the long way to work again, round the river instead of up the high street. It takes twenty minutes more and I arrive in a better temper than the bus ever gave me.\n\nThe path is mostly empty before eight. A heron stands in the shallows by the bridge most mornings, grey and completely unbothered. I have started timing my leaving by when I might see it.\n\nPeople ask if I am training for something. I am not. The walk is the point, and finishing it is not improved by hurrying.\n";
    let mut s = shot::Shot::new(
        "essay",
        &[
            ("TODAY.whorl", "Walked to work the long way today.\n"),
            ("2026-12-07.whorl", "Toast for breakfast, which was the best of the week.\n"),
            ("2026-12-05.whorl", "The starter has bubbles now, the first real sign.\n"),
            ("Notes/On walking.whorl", essay),
            ("Notes/Sourdough starter.whorl", "# Sourdough starter\n\nFeed it every morning with equal parts flour and water.\n"),
            ("Notes/Bread.whorl", "# Bread\n\nFlour, water, salt, and patience.\n"),
        ],
        dark,
    );
    s.go(Page::Note(s.folder.join("Notes/On walking.whorl")));
    s.save(if dark { "essay-dark" } else { "essay" });
}
