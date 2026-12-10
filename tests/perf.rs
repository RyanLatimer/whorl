//! Frame-time measurements, headless: run with `cargo test --release --features perf --test perf -- --ignored --nocapture`.
//! Prints medians; asserts nothing about speed (machine-dependent), everything about not hanging.

use std::path::PathBuf;
use std::time::Instant;

use rune::{Env, Key, KeyEvent, Mods, Runtime, prefs::Prefs};
use whorl::app::{App, Page};
use whorl::journal::today;

fn median(mut us: Vec<f64>) -> f64 {
    us.sort_by(|a, b| a.partial_cmp(b).unwrap());
    us[us.len() / 2]
}

/// A page of `paras` paragraphs, each with two thoughts (three blocks each).
fn page_source(paras: usize) -> String {
    let mut s = String::new();
    for i in 0..paras {
        s.push_str(&format!("Paragraph {i} with some ordinary writing in it, and **bold** words.\n\n"));
        s.push_str(&format!("- A thought about paragraph {i} and what it led to next.\n"));
        s.push_str(&format!("  - And a thought under that one, {i}.\n"));
        s.push_str("\n");
    }
    s
}

struct Bench {
    rt: Runtime<App>,
    folder: PathBuf,
}

impl Bench {
    fn open(name: &str, files: &[(&str, String)]) -> Bench {
        let folder = std::env::temp_dir().join(format!("whorl-perf-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        for (path, text) in files {
            let path = folder.join(path.replace("TODAY", &today().to_string()));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
        let app = whorl::program(|| App::new(Prefs::memory(), PathBuf::from("/nowhere")));
        let mut rt = app.headless_runtime((1400.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let f = folder.clone();
        rt.update(move |s, tx| {
            *s = App::new(Prefs::memory(), f);
            s.page = Page::File("/nowhere/else".into());
            s.go(Page::Day(today()), tx);
        });
        let mut b = Bench { rt, folder };
        b.settle();
        b
    }

    fn settle(&mut self) {
        for _ in 0..60 {
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn timed<T>(&mut self, note: &str, n: usize, mut f: impl FnMut(&mut Bench) -> T) -> Vec<T> {
        self.settle();
        let mut out = vec![];
        for _ in 0..n {
            let t = Instant::now();
            let r = f(self);
            out.push((t.elapsed().as_secs_f64() * 1e6, r));
            let _ = note;
        }
        out.into_iter().map(|(_, r)| r).collect()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn key(rt: &mut Runtime<App>, k: Key) {
    rt.key(KeyEvent { key: k, mods: Mods::default() });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
}

#[test]
#[ignore]
fn frame_times() {
    for paras in [30usize, 300, 900, 3000] {
        let src = page_source(paras);
        let mut b = Bench::open(&format!("typing{paras}"), &[("TODAY.whorl", src)]);
        let blocks = b.rt.state.tree.order().len();
        // Type into the first block, one keystroke (2 frames) at a time.
        let us: Vec<f64> = b
            .timed("type", 15, |b| {
                let t = Instant::now();
                b.rt.key(KeyEvent { key: Key::Text("x".into()), mods: Mods::default() });
                let queued = t.elapsed().as_secs_f64() * 1e6;
                b.rt.frame(1.0 / 60.0);
                b.rt.frame(1.0 / 60.0);
                (queued, t.elapsed().as_secs_f64() * 1e6 - queued)
            })
            .into_iter()
            .map(|(q, f)| q + f)
            .collect();
        // Pointer travelling down the page.
        let mus: Vec<f64> = b
            .timed("move", 15, |b| {
                let t = Instant::now();
                b.rt.pointer_move(700.0, 400.0 + (us.len() as f32));
                b.rt.frame(1.0 / 60.0);
                t.elapsed().as_secs_f64() * 1e6
            })
            .into_iter()
            .collect();
        // Scroll jumps: a commit at a new scroll offset.
        let sus: Vec<f64> = b
            .timed("scroll", 15, |b| {
                let t = Instant::now();
                let y = (b.rt.state.scroll.get() + 373.0) % 20000.0;
                b.rt.update(move |_, tx| tx.scroll_to_instant("page", 0.0, y));
                b.rt.frame(1.0 / 60.0);
                b.rt.frame(1.0 / 60.0);
                t.elapsed().as_secs_f64() * 1e6
            })
            .into_iter()
            .collect();
        eprintln!(
            "paras={paras} blocks={blocks}: type={:.0}us move={:.0}us scroll={:.0}us per action (median of 15)",
            median(us),
            median(mus),
            median(sus)
        );
    }
}

/// A long page draws only the blocks near the viewport, so scrolling (by wheel or by focusing a
/// far block) must draw the blocks it arrives at.
#[test]
fn long_pages_draw_what_you_scroll_to() {
    let mut b = Bench::open("virtual", &[("TODAY.whorl", page_source(300))]);
    let first = b.rt.state.tree.order()[0];
    let at = |b: &Bench, id: whorl::tree::Id| b.rt.find(&format!("at-{id}")).is_some();
    // Today opens with the caret at the end; put it at the start so the end is off-screen.
    // (That also takes out the empty block today opened on, so read the order again after.)
    b.rt.update(move |s, tx| s.focus(first, None, tx));
    b.settle();
    let order = b.rt.state.tree.order();
    let last = *order.last().unwrap();
    assert!(at(&b, first), "the top block is drawn");
    assert!(!at(&b, last), "the last block is far off-screen and not drawn");
    // Wheel down the page, a frame at a time, until the last block draws.
    b.rt.pointer_move(700.0, 400.0);
    for _ in 0..400 {
        b.rt.wheel(700.0, 400.0, -600.0);
        b.rt.frame(1.0 / 60.0);
        if at(&b, last) {
            break;
        }
    }
    assert!(at(&b, last), "scrolling to the bottom draws the last block");
    // Focusing a far block draws it too, wherever the scroll is.
    let mid = order[order.len() / 2];
    b.rt.update(move |s, tx| s.focus(mid, None, tx));
    b.settle();
    assert!(at(&b, mid), "the focused block is drawn");
}

#[test]
#[ignore]
fn startup_cost() {
    use jiff::ToSpan;
    let folder = std::env::temp_dir().join(format!("whorl-perf-startup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("Notes")).unwrap();
    for i in 0..2000 {
        std::fs::write(
            folder.join(format!("Notes/note{i}.whorl")),
            format!("# Note {i}\n\nSome writing about topic {} with **bold** and [[links]].\n\n- a thought\n", i % 50),
        )
        .unwrap();
    }
    let today = today();
    for i in 0..1000i64 {
        let d = today.checked_sub(i.days()).unwrap();
        std::fs::write(folder.join(format!("{d}.whorl")), format!("Day {d} writing.\n\n- thought {i}\n")).unwrap();
    }
    let t = Instant::now();
    let mut journal = whorl::journal::Journal::open(folder.clone());
    let opened = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    journal.refresh();
    let refreshed = t.elapsed().as_secs_f64() * 1e3;
    eprintln!("startup: unchanged refresh = {refreshed:.1}ms");
    let _ = std::fs::remove_dir_all(&folder);
    eprintln!("startup: Journal::open over 2000 notes + 1000 days = {opened:.0}ms ({} days, {} notes)", journal.days.len(), journal.notes.len());
}

#[test]
#[ignore]
fn pure_costs() {
    use whorl::layout::{self, Widths};
    use whorl::tree::Tree;
    let src = page_source(900);
    let t0 = Instant::now();
    let tree = Tree::parse(&src);
    let parse = t0.elapsed().as_secs_f64() * 1e3;
    let t0 = Instant::now();
    let _out = tree.source();
    let source = t0.elapsed().as_secs_f64() * 1e3;
    let full: std::collections::HashMap<whorl::tree::Id, f32> = tree.order().into_iter().map(|id| (id, 40.0 + (id % 7) as f32 * 20.0)).collect();
    let t0 = Instant::now();
    let _ = layout::rest(&tree, &|id| full[&id]);
    let rest = t0.elapsed().as_secs_f64() * 1e3;
    let t0 = Instant::now();
    let folded = layout::rest(&tree, &|id| full[&id]);
    let _ = layout::lay(&tree, Widths::of(1100.0, 3), &|id| folded[&id]);
    let lay = t0.elapsed().as_secs_f64() * 1e3;
    let t0 = Instant::now();
    for _ in 0..20 {
        std::hint::black_box(tree.clone());
    }
    let clone = t0.elapsed().as_secs_f64() * 1e3 / 20.0;
    eprintln!("blocks={} parse={parse:.2}ms source={source:.2}ms rest={rest:.2}ms rest+lay={lay:.2}ms clone={clone:.2}ms", tree.order().len());
}

#[test]
#[ignore]
fn palette_search_cost() {
    let mut files = vec![];
    for i in 0..600 {
        files.push((format!("Notes/note{i}.whorl"), format!("# Zebra topic {i}\n\nOrdinary writing about apples and zebras {i} here.\n")));
    }
    let owned: Vec<(String, String)> = files;
    let refs: Vec<(&str, String)> = owned.iter().map(|(p, t)| (p.as_str(), t.clone())).collect();
    let mut all: Vec<(&str, String)> = refs;
    all.push(("TODAY.whorl", page_source(50)));
    let mut b = Bench::open("palette", &all);
    b.rt.update(|s, tx| s.open_palette(tx));
    b.settle();
    let us: Vec<f64> = b
        .timed("palette", 9, |b| {
            let t = Instant::now();
            key(&mut b.rt, Key::Text("z".into()));
            t.elapsed().as_secs_f64() * 1e6
        })
        .into_iter()
        .collect();
    eprintln!("palette keystroke (600 notes): {:.0}us median", median(us));
}
