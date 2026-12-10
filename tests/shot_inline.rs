//! Screenshots of checkboxes, highlights and spell check. Run with
//! `cargo test --features shots --test shot_inline -- --ignored`; the pictures land in `target/shots`.

mod shot;

#[test]
#[ignore]
fn checkboxes() {
    let src = "Groceries before Sunday, and the shops shut at four.\n\n* [x] Oat milk\n* [x] Bin bags, the heavy ones\n* [ ] Eggs, the brown ones, from the market\n* [ ] Stamps, for the two letters\n* [ ] Bread for the morning\n\nThe list is shorter than I thought it would be.\n\n- Take the rucksack, ==not a single carrier bag==\n  - [ ] And the list itself, so nothing gets forgotten\n";
    let mut s = shot::Shot::new("checkboxes", &[("TODAY.whorl", src)], false);
    s.save("checkboxes");
}

#[test]
#[ignore]
fn highlight() {
    let src = "Met Priya for lunch, ==the plan finally made sense== once we had a whiteboard.\n\n- ==Ask about the lease== before the 14th\n- Quiet morning, ==no phone until noon== worked well\n";
    let mut s = shot::Shot::new("highlight", &[("TODAY.whorl", src)], false);
    s.save("highlight");
}

#[test]
#[ignore]
fn spellcheck() {
    let src = "Recieved the letter on Febuary 3rd, and I definately need to seperate the paperwork.\n\n- Look into the occurence of rain\n";
    let mut s = shot::Shot::new("spellcheck", &[("TODAY.whorl", src)], false);
    s.save("spellcheck");
}
