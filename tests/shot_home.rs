//! Screenshots of home, light and dark. Run with `cargo test --features shots --test shot_home -- --ignored`.
mod shot;

#[test]
#[ignore]
fn home() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/the-long-way.whorl")).unwrap();
    for dark in [false, true] {
        let mut s = shot::Shot::new(if dark { "home-dark" } else { "home" }, &[("TODAY.whorl", &src), ("Notes/Reading.whorl", "# Reading\n\nA list.\n"), ("Notes/Garden plan.whorl", "# Garden plan\n\nWhat to plant.\n")], dark);
        s.click("home");
        s.save(if dark { "home-dark" } else { "home" });
    }
}
