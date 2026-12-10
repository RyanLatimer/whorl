//! Screenshots of tables, footnotes and maths. Run with `cargo test --features shots --test shot_blocks -- --ignored`;
//! the PNGs land in `target/shots`.

mod shot;

use shot::Shot;

#[test]
#[ignore]
fn tables() {
    let day = "The back room finally has shelves that are all the same height. It took most of Saturday, and I broke a thumbnail on the second bracket.\n\n\
        Counted the books by shelf while I was at it, so I'd know what to take to the sale.\n\n\
        | Shelf | Books | Keeping |\n| --- | ---: | :---: |\n| Poetry | 84 | yes |\n| Gardening | 37 | no |\n| Travel | 112 | mostly |\n\n\
        Most of the travel books are Dad's, which makes deciding harder than it should be. The gardening ones can go.\n";
    let mut s = Shot::new("tables", &[("TODAY.whorl", day)], false);
    s.save("tables");
}

#[test]
#[ignore]
fn footnotes() {
    let day = "The lighthouse log has a gap of nine days in March.[^gap] I'd assumed the keeper was ill, but the next entry is in a different hand, which is odd.[^hand]\n\n\
        Went back to the harbour office to ask. They said the logbooks were all copied out again in the fifties, and nobody checked the copies.\n\n\
        [^gap]: The entries stop on the 3rd and start again on the 12th.\n\n\
        [^hand]: Compare the capital Ws. The earlier keeper crossed them, the later one doesn't.\n";
    let mut s = Shot::new("footnotes", &[("TODAY.whorl", day)], false);
    s.save("footnotes");
}

#[test]
#[ignore]
fn maths() {
    let day = "Worked out the drag on the kite again, since the numbers from last week didn't match the test. The formula is $F = \\tfrac{1}{2}\\rho v^2 C_d A$, where $\\rho$ is the air density.\n\n\
        $$\\int_0^{\\pi} \\sin x \\, dx = 2$$\n\n\
        Checked it against the wind speed I wrote down on Sunday: $v = 6\\,\\text{m/s}$ gives about $0.9\\,\\text{N}$ at $C_d \\approx 1.2$. Close enough to the scale reading.\n";
    let mut s = Shot::new("maths", &[("TODAY.whorl", day)], false);
    // Maths is typeset on a background thread, so give it real time before the picture is taken.
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        s.settle();
    }
    s.save("maths");
}
