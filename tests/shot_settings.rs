//! Screenshots of the settings, light and dark. Run with `cargo test --features shots --test shot_settings -- --ignored`.
mod shot;

#[test]
#[ignore]
fn settings() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/the-long-way.whorl")).unwrap();
    for dark in [false, true] {
        let mut s = shot::Shot::new(if dark { "settings-dark" } else { "settings" }, &[("TODAY.whorl", &src), ("Notes/Reading.whorl", "Reading\n\nA list.\n")], dark);
        s.click("settings-open");
        s.rt.update(|s, _| s.updated(whorl::update::News::Current));
        s.save(if dark { "settings-dark" } else { "settings" });
        s.rt.update(|s, _| s.settings = false);
        s.settle();
        s.save(if dark { "sidebar-dark" } else { "sidebar" });
    }
}

/// The Sync section scrolled into view, filled in, with a failed sync said plainly.
#[test]
#[ignore]
fn sync() {
    let mut s = shot::Shot::new("settings-sync", &[("TODAY.whorl", "Walked to work.\n")], false);
    s.click("settings-open");
    s.rt.update(|s, _| {
        s.sync_server = rune::TextEdit::new("https://whorl.example.com");
        s.sync_token = rune::TextEdit::new("a-token-from-the-server");
        s.sync_vault = rune::TextEdit::new("Journal");
        s.sync_status = whorl::app::SyncStatus::Failed("The server doesn’t recognise this token — check it and sync again.".into());
    });
    s.rt.update(|_, tx| tx.scroll_to_instant("settings-scroll", 0.0, 300.0));
    s.save("settings-sync");
}

#[test]
#[ignore]
fn sorting() {
    let names = ["Reading", "bread", "Garden plan", "Trip to the coast", "Christmas list", "Allotment", "Recipes", "Work ideas", "Letters", "Books to read", "Questions"];
    let files: Vec<(String, String)> = names.iter().map(|n| (format!("Notes/{n}.whorl"), format!("{n}\n\nSomething.\n"))).collect();
    let mut refs: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    refs.push(("TODAY.whorl", "Walked to work.\n"));
    let mut s = shot::Shot::new("sorting", &refs, false);
    s.click("sort");
    s.click("menu-by-name");
    s.click("sort");
    s.save("sort-menu");
}
