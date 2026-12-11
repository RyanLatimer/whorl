//! Whorl's tear model tests: a host binary the `tear` CLI drives, one trial after another,
//! shrinking any failure to the fewest steps and printing a token that replays it.
//!
//! - `sync`: devices saving, deleting and syncing against one server (sync.rs).
//! - `page`: a page edited block by block, saved and read back after every step (tree.rs).
//!
//! ```sh
//! cargo build --example tear
//! tear test --host target/debug/examples/tear --runs 1000            # both tests
//! tear test --host target/debug/examples/tear --test sync --plant-bug # must fail: no-loss
//! tear test --host target/debug/examples/tear --test sync --replay tpbt1_…
//! ```
//!
//! The pure rules (parsers, encoders, names) are property tests in tests/tear_props.rs.

mod sync;
mod tree;

fn main() {
    if let Err(err) = tear_host::serve_tests(vec![Box::new(sync::SyncTest), Box::new(tree::PageTest)]) {
        eprintln!("tear: {err}");
        std::process::exit(1);
    }
}
