//! Run with `cargo test --features shots --test shot_history -- --ignored`.

mod shot;

use jiff::ToSpan;
use rune::Key;

/// The history of today's page, with three earlier versions and the one picked, looking at what
/// bringing it back would change.
#[test]
#[ignore]
fn history() {
    let now = jiff::ZonedDateTime::now();
    // Versions as they were kept, at the times they were kept.
    let kept = |minutes: i64| {
        let at = now.checked_sub(minutes.minutes()).unwrap();
        format!(".history/TODAY.whorl/{}.whorl", at.strftime("%Y-%m-%d %H.%M.%S"))
    };
    let entry = "Walked to work the long way today, along the canal, which I haven’t done since the spring.\n\n\
        The bakery on the corner has shut for good. There’s a sign in the window about a new place opening in January.\n\n\
        - I stopped in winter, which was fair enough.\n  - What else am I still not doing?\n    - Cooking on Sundays.\n- Twenty minutes is nothing.\n\n\
        Spent the afternoon on the kitchen table. Made the soup from Mum’s card, and it was better than I expected.\n";
    let first = "Walked to work the long way today.\n\n- I stopped in winter.\n";
    let middle = "Walked to work the long way today.\n\nThe bakery on the corner has gone.\n\n- I stopped in winter, which was fair enough.\n  - What else am I still not doing?\n- Twenty minutes is nothing.\n";
    let later = "Walked to work the long way today, along the canal, which I haven’t done since the spring.\n\nThe bakery on the corner has shut for good. There’s a sign in the window about a new place opening in January.\n\n- I stopped in winter, which was fair enough.\n  - What else am I still not doing?\n    - Cooking on Sundays.\n- Twenty minutes is nothing.\n";
    let (a, b, c) = (kept(150), kept(75), kept(40));
    let files: Vec<(&str, &str)> = vec![
        ("TODAY.whorl", entry),
        ("Notes/Bread.whorl", "# Bread\n\nFlour, water, salt, and a day to wait.\n\n- Leave it overnight.\n"),
        ("Notes/Ideas for spring.whorl", "# Ideas for spring\n\n- A bench by the canal.\n- Ask about the allotment.\n"),
        (a.as_str(), first),
        (b.as_str(), middle),
        (c.as_str(), later),
    ];
    let mut s = shot::Shot::new("history", &files, false);
    // Ctrl+K finds the history, and the arrow keys pick an earlier version to look at.
    s.ctrl('k');
    s.write("history");
    s.press(Key::Enter);
    s.press(Key::Down);
    s.press(Key::Down);
    s.save("history");
}
