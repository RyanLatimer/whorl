//! Screenshots of the settings, light and dark. Run with `cargo test --test shot_settings -- --ignored`.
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
