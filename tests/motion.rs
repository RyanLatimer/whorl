//! Everything that moves, watched frame by frame by Rune's motion checker. It finds what a person
//! would see go wrong: something that jumps, blinks, changes twice or leaves its path.

use rune::motion_gate::{Finding, Run, check};
use rune::{Env, Key, KeyEvent, Mods, prefs::Prefs};
use whorl::app::{App, Page, block_key};
use whorl::journal::today;

/// Meant: dialogs and pages fade across each other, a thought's first line swaps for the same line
/// in full, and the name of the day
/// settles out of noise.
fn meant(f: &Finding) -> bool {
    ["ink-overlap", "text-swap", "pop-in", "pop-out", "appear-then-jump"].contains(&f.kind) || f.element.contains("bar-left") || f.element.contains("title")
}

fn key(rt: &mut rune::Runtime<App>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
}

/// A day with thoughts of every kind, `first` to set it up, then `act`, recorded.
fn record(name: &'static str, first: fn(&mut rune::Runtime<App>), act: fn(&mut rune::Runtime<App>)) {
    let folder = std::env::temp_dir().join(format!("whorl-motion-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let long = "word ".repeat(40);
    let source = format!("One.\n\n- a {long}\n- b {long}\n  - c\n- d\n\nTwo {long}\n\n- e {long}\n");
    std::fs::write(folder.join(format!("{}.whorl", today())), source).unwrap();
    std::fs::write(folder.join(format!("{}.whorl", today().yesterday().unwrap())), "Then.\n\n- x\n- y\n").unwrap();
    std::fs::write(folder.join(format!("{}.whorl", essay())), format!("One {long}\n\nTwo {long}\n\nThree.\n")).unwrap();
    let app = whorl::program(|| App::new(Prefs::memory(), "/nowhere".into()));
    let mut r = Run::new(app.headless_runtime((1400.0, 860.0), Env::new(true, 1.0)), 120.0);
    let f = folder.clone();
    r.rt.update(move |s, tx| {
        *s = App::new(Prefs::memory(), f);
        s.listed = 1;
        s.page = Page::File("/nowhere/else".into());
        s.go(Page::Day(today()), tx);
    });
    r.idle(1.0);
    key(&mut r.rt, Key::Escape, Mods::default());
    r.idle(1.0);
    first(&mut r.rt);
    r.idle(1.5);
    r.step();
    r.act(name, act);
    r.play(1.5);
    let _ = std::fs::remove_dir_all(&folder);
    let wrong: Vec<Finding> = check(&r.rec).into_iter().filter(|f| !meant(f)).collect();
    assert!(wrong.is_empty(), "{name}: {wrong:#?}");
}

/// A day that hasn't branched.
fn essay() -> jiff::civil::Date {
    today().yesterday().unwrap().yesterday().unwrap()
}

fn open_essay(rt: &mut rune::Runtime<App>) {
    rt.update(|s, tx| {
        s.go(Page::Day(essay()), tx);
        s.focus(2, Some(usize::MAX), tx);
    });
}

fn open_b(rt: &mut rune::Runtime<App>) {
    Run::tap(rt, &block_key(3));
}

/// Three columns, so the next one is off the side of the page.
fn deep(rt: &mut rune::Runtime<App>) {
    Run::tap(rt, &block_key(4));
}

#[test]
fn nothing_jumps() {
    record("open", |_| {}, open_b);
    record("close", open_b, |rt| key(rt, Key::Escape, Mods::default()));
    record("another", open_b, |rt| Run::tap(rt, &block_key(2)));
    record("beside", open_b, |rt| key(rt, Key::Enter, Mods { cmd: true, ctrl: true, ..Mods::default() }));
    record("line", open_b, |rt| key(rt, Key::Enter, Mods::default()));
    record("hop", open_b, |rt| key(rt, Key::Right, Mods { alt: true, ..Mods::default() }));
    record("slide", deep, |rt| key(rt, Key::Tab, Mods::default()));
    record("slide-back", |rt| { deep(rt); for _ in 0..120 { rt.frame(1.0 / 120.0); } key(rt, Key::Tab, Mods::default()) }, |rt| key(rt, Key::Backspace, Mods::default()));
    record("led", open_b, |rt| key(rt, Key::Tab, Mods::default()));
    record("new-column", |rt| Run::tap(rt, &block_key(4)), |rt| key(rt, Key::Tab, Mods::default()));
    record("branch", open_essay, |rt| key(rt, Key::Tab, Mods::default()));
    record("new-note", |_| {}, |rt| Run::tap(rt, "new-note"));
    record("move", open_b, |rt| key(rt, Key::Up, Mods { alt: true, shift: true, ..Mods::default() }));
    record("delete", open_b, |rt| Run::tap(rt, "delete-3"));
    record("unfold", |_| {}, |rt| Run::tap(rt, "fold"));
    record("alone", |_| {}, |rt| Run::tap(rt, "alone"));
    record("alone-back", |rt| Run::tap(rt, "alone"), |rt| Run::tap(rt, "alone"));
    record("sidebar", |_| {}, |rt| Run::tap(rt, "sidebar"));
    record("sidebar-back", |rt| Run::tap(rt, "sidebar"), |rt| Run::tap(rt, "sidebar"));
    record("day", |_| {}, |rt| Run::tap(rt, "older"));
    record("search", |_| {}, |rt| Run::tap(rt, "search"));
    record("search-done", |rt| Run::tap(rt, "search"), |rt| key(rt, Key::Escape, Mods::default()));
    record("keys", |_| {}, |rt| Run::tap(rt, "keys"));
    record("dark", |_| {}, |rt| rt.update(|s, tx| s.run(whorl::app::Command::Dark, tx)));
}
