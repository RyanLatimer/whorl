//! Screenshots for links between pages and thoughts turned into notes. Run with
//! `cargo test --features shots --test shot_links -- --ignored`; the PNGs go to `target/shots`.
mod shot;

use shot::Shot;
use whorl::app::Page;
use whorl::journal::today;

/// Some days' writing, a note, and the notes it links to, in the same vault.
fn sourdough() -> (String, String, Vec<(String, String)>) {
    let starter = "Notes/Sourdough starter.whorl".to_owned();
    let note = "# Sourdough starter\n\nFeed it every morning with equal parts [[Flour]] and water, and keep it somewhere warm. \
                The notes in [[Bread]] say to start with rye.\n\n- It smells of pears when it's ready.\n  - Ask about the rye in [[Bread]].\n\
                - Keep a spare jar of [[Flour]] for the bad days.\n\nThe [[2026-12-05]] bubbles were the first real sign.\n";
    let files = vec![
        ("2026-12-03.whorl".to_owned(), "Mixed the first [[Sourdough starter]] tonight. It did nothing at all.\n".to_owned()),
        ("2026-12-05.whorl".to_owned(), "The [[Sourdough starter]] has bubbles now, the first real sign.\n\n- Did a small dance in the kitchen.\n".to_owned()),
        ("2026-12-07.whorl".to_owned(), "Toast for breakfast, which was the best of the week.\n\n- Thought about the [[Sourdough starter]] again on the walk.\n".to_owned()),
        (starter.clone(), note.to_owned()),
        ("Notes/Bread.whorl".to_owned(), "# Bread\n\nFlour, water, salt, and patience.\n".to_owned()),
    ];
    (starter, note.to_owned(), files)
}

#[test]
#[ignore]
fn links() {
    let (_, _, files) = sourdough();
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut s = Shot::new("links", &refs, false);
    s.go(Page::Note(s.folder.join("Notes/Sourdough starter.whorl")));
    s.save("links");
}

#[test]
#[ignore]
fn link_picker() {
    let (_, _, mut files) = sourdough();
    files.push(("TODAY.whorl".to_owned(), "Toast for breakfast, which was the best of the week.\n\n- Thought about the [[Sourdough starter]] again on the walk.\n".to_owned()));
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut s = Shot::new("link-picker", &refs, false);
    // Today opens ready to carry on, so this types on a line of its own.
    s.write("Feed the starter tomorrow with [[sour");
    s.save("link-picker");
}

#[test]
#[ignore]
fn thought_note() {
    let day = today();
    let today_file = "Walked to work the long way today.\n\n- [[I stopped in winter, which was fair enough]]\n- Twenty minutes is nothing.\n\nThe bakery on the corner has gone.\n";
    let note = format!(
        "# I stopped in winter, which was fair enough\n\nCame from [[{day}]].\n\n- What else am I still not doing?\n  - Cooking on Sundays.\n- Walking is the only plan that has ever worked.\n"
    );
    let (_, _, mut files) = sourdough();
    files.push(("TODAY.whorl".to_owned(), today_file.to_owned()));
    files.push(("Notes/I stopped in winter, which was fair enough.whorl".to_owned(), note));
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut s = Shot::new("thought-note", &refs, false);
    s.save("thought-note");
}

#[test]
#[ignore]
fn links_dark() {
    let (_, _, files) = sourdough();
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let mut s = Shot::new("links-dark", &refs, true);
    s.go(Page::Note(s.folder.join("Notes/Sourdough starter.whorl")));
    // The caret starts in the note's first thought, so the page opens settled.
    s.rt.update(|app, tx| {
        let id = app.tree.order().into_iter().find(|&id| app.tree[id].first_line().starts_with("It smells of pears")).expect("the thought");
        app.focus(id, Some(0), tx);
    });
    s.settle();
    s.save("links-dark");
}
