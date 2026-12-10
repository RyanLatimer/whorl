//! Screenshots of the map, for showing it off. Run with `cargo test --features shots --test shot_map -- --ignored`;
//! the pictures land in `target/shots`.
mod shot;

use shot::Shot;

/// Moves the pointer off the buttons, so no tooltip or pressed button is caught in the picture.
fn away(s: &mut Shot) {
    s.rt.pointer_move(760.0, 780.0);
    s.settle();
}

const EXAMPLE: &str = include_str!("../examples/the-long-way.whorl");

#[test]
#[ignore]
fn map_page() {
    let mut s = Shot::new("map-page", &[("TODAY.whorl", EXAMPLE)], false);
    // Caret in a thought a few steps down, so the line of thought it came from is lit.
    s.rt.update(|app, tx| {
        let id = app.tree.order().into_iter().find(|&id| app.tree[id].first_line().starts_with("Try it on purpose")).expect("the thought");
        app.focus(id, Some(0), tx);
    });
    s.settle();
    s.click("map");
    away(&mut s);
    s.save("map-page");
}

#[test]
#[ignore]
fn map_vault() {
    let files = [
        ("TODAY.whorl", "The report went in at last. [[Quarterly report]] is done, and I didn’t need the weekend after all.\n\n- The walk is what got me unstuck. [[Morning walks]] again.\n  - Next time, bring the notebook: [[Notebook habit]].\n- Sam will be pleased about the churn figures.\n\nThe bus was quiet on the way home.\n"),
        ("2026-12-07.whorl", "Quiet day. Read the [[Reading list]] on the sofa.\n\n- Two chapters before bed.\n"),
        ("2026-12-06.whorl", "The sign came down from the bakery window. [[Bakery on the corner]] has really gone.\n\n- Sam says he remembers the rye.\n"),
        ("2026-12-04.whorl", "[[Notebook habit]] has worked for a whole week now.\n\n- Cheap pens are the secret.\n"),
        ("2026-12-03.whorl", "Lunch with [[Sam]]. We talked about the [[Ideas]] for the garden.\n\nHe is right about the calls.\n"),
        ("2026-12-02.whorl", "Cold on the river path, and nobody about. Twenty minutes was enough.\n"),
        ("2026-12-01.whorl", "Walked the long way again, as in [[Morning walks]]. Good start to the month.\n\n- The river was high.\n"),
        ("2026-11-30.whorl", "Rain on the bus. Thought about the [[Quarterly report]] all the way in.\n"),
        ("Notes/Bakery on the corner.whorl", "# Bakery on the corner\n\nThe sign is still up but the window is papered over.\n\n- That was where we went the morning I got the job.\n"),
        ("Notes/Morning walks.whorl", "# Morning walks\n\nTen minutes before the phone. The river route is the one to keep.\n\n- Carry a notebook, see [[Notebook habit]].\n- I think better when I’m moving. [[Ideas]] turn up on the bridge.\n"),
        ("Notes/Notebook habit.whorl", "# Notebook habit\n\nOne line each morning, before the phone.\n\n- Keep it in the coat pocket, not the bag.\n"),
        ("Notes/Quarterly report.whorl", "# Quarterly report\n\nThe numbers are fine. The story is not yet.\n\n- Ask [[Sam]] about the churn figures.\n- Draft due Friday.\n"),
        ("Notes/Sam.whorl", "# Sam\n\nHas been saying I should call people for years. He’s usually right.\n\n- Lunch on the 14th, somewhere by the river.\n"),
        ("Notes/Reading list.whorl", "# Reading list\n\n- A book about rivers, from the library.\n- Something short for the bus.\n\nSee [[Ideas]] for the rest.\n"),
        ("Notes/Work/Budget.whorl", "# Budget\n\nKeep the receipts for the bakery and the bus pass.\n\nRelated: [[Ideas]].\n"),
    ];
    let mut s = Shot::new("map-vault", &files, false);
    s.click("map");
    s.click("map-scope-vault");
    away(&mut s);
    s.save("map-vault");
}

#[test]
#[ignore]
fn map_page_dark() {
    let mut s = Shot::new("map-page-dark", &[("TODAY.whorl", EXAMPLE)], true);
    s.rt.update(|app, tx| {
        let id = app.tree.order().into_iter().find(|&id| app.tree[id].first_line().starts_with("Try it on purpose")).expect("the thought");
        app.focus(id, Some(0), tx);
    });
    s.settle();
    s.click("map");
    away(&mut s);
    s.save("map-page-dark");
}
