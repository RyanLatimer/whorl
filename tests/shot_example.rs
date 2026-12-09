mod shot;

#[test]
#[ignore]
fn example() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/the-long-way.whorl")).unwrap();
    let mut s = shot::Shot::new("example", &[("TODAY.whorl", &src)], false);
    s.save("example");
}
