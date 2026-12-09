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
