//! The map: its layout and links on their own, and as a person finds it in the app.

mod shot;

use shot::Shot as Window;

use std::path::PathBuf;

use rune::Key;
use whorl::app::{Command, Go, Page};
use whorl::journal::{Journal, today};
use whorl::format::wiki_titles;
use whorl::map::{self, Kind, Map, Scope};
use whorl::tree::Tree;

const EXAMPLE: &str = include_str!("../examples/the-long-way.whorl");

// ---- the layout and the links ----

#[test]
fn wikilinks_name_their_targets() {
    assert_eq!(wiki_titles("See [[Bakery]] and [[Walks|the walks]], [[Notes#Top]]."), ["Bakery", "Walks", "Notes"]);
    // Empty ones and ones over a line break are not links.
    assert_eq!(wiki_titles("[[]] [[broken\nlink]] [[ Spaced ]]"), ["Spaced"]);
    assert!(wiki_titles("no links, [[only one bracket]").is_empty());
}

#[test]
fn a_page_is_its_entry_and_thoughts_left_to_right() {
    let tree = Tree::parse(EXAMPLE);
    let m = map::page(&tree, &Page::Day(today()));
    assert_eq!(m.scope, Scope::Page);
    assert_eq!(m.nodes.len(), tree.order().len());
    let entries = m.nodes.iter().filter(|n| n.kind == Kind::Entry).count();
    assert_eq!(entries, tree.paragraphs().len());
    // Every thought has exactly one line to it, from what it came from, one column further along.
    assert_eq!(m.edges.len(), m.nodes.len() - entries);
    for e in &m.edges {
        let (from, to) = (&m.nodes[e.from], &m.nodes[e.to]);
        assert!(from.at[0] < to.at[0]);
        assert!(!e.soft);
    }
    // A thought sits midway between its first and last child.
    for (n, node) in m.nodes.iter().enumerate() {
        let ys: Vec<f32> = m.edges.iter().filter(|e| e.from == n).map(|e| m.nodes[e.to].at[1]).collect();
        if let (Some(lo), Some(hi)) = (ys.iter().copied().reduce(f32::min), ys.iter().copied().reduce(f32::max)) {
            assert!((node.at[1] - (lo + hi) / 2.0).abs() < 0.01, "{}", node.label);
        }
    }
    // Labels have their marks taken off, and each goes to its block in reading order.
    assert_eq!(m.nodes[0].label, "Walked to work the long way today instead of taking the bus. It only adds twenty minutes, and I got in feeling like I’d already had a morning. I used to do this every day and I want to know why I ever stopped.");
    for (i, node) in m.nodes.iter().enumerate() {
        assert_eq!(node.go, Go::Block(Page::Day(today()), i, 0));
        assert_eq!(node.block, Some(tree.order()[i]));
    }
}

#[test]
fn an_empty_page_has_nothing_to_map() {
    let m = map::page(&Tree::parse(""), &Page::Day(today()));
    assert!(m.nodes.is_empty() && m.edges.is_empty());
}

#[test]
fn the_vault_joins_pages_by_their_links_and_by_date_or_folder() {
    let folder = scratch("links");
    let note = |path: &str, text: &str| {
        std::fs::create_dir_all(folder.join(path).parent().unwrap()).unwrap();
        std::fs::write(folder.join(path), text).unwrap();
    };
    note("2026-12-01.whorl", "Walked.\n\nSee [[Bakery]] again.\n");
    note("2026-12-02.whorl", "Nothing linked.\n");
    note("2026-12-03.whorl", "Asked about [[walks]].\n");
    note("2026-12-04.whorl", "Still on [[Walks]].\n");
    note("Notes/Bakery.whorl", "# Bakery\n\nGone now.\n");
    note("Notes/Work/Report.whorl", "# Report\n\nDraft of the [[Bakery]] piece.\n");
    note("Notes/Work/Budget.whorl", "# Budget\n\nNumbers.\n");
    note("Notes/Work/Plan.whorl", "# Plan\n\nNo links.\n");
    let journal = Journal::open(folder.clone());
    let m = map::vault(&journal);
    assert_eq!(m.scope, Scope::Vault);
    assert_eq!(m.nodes.len(), 8);

    let at = |page: Page| m.nodes.iter().position(|n| n.page == page).expect("a node for the page");
    let day = |d: &str| at(Page::Day(d.parse().unwrap()));
    let bakery = at(Page::Note(folder.join("Notes/Bakery.whorl")));
    let report = at(Page::Note(folder.join("Notes/Work/Report.whorl")));
    let budget = at(Page::Note(folder.join("Notes/Work/Budget.whorl")));
    let plan = at(Page::Note(folder.join("Notes/Work/Plan.whorl")));
    let joined = |soft: bool| -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = m.edges.iter().filter(|e| e.soft == soft).map(|e| (e.from.min(e.to), e.from.max(e.to))).collect();
        out.sort();
        out
    };
    let mut want = vec![
        (day("2026-12-01").min(bakery), day("2026-12-01").max(bakery)),
        (report.min(bakery), report.max(bakery)),
        (day("2026-12-03").min(day("2026-12-04")), day("2026-12-03").max(day("2026-12-04"))),
    ];
    want.sort();
    assert_eq!(joined(false), want, "links");
    let mut soft = vec![(day("2026-12-01").min(day("2026-12-02")), day("2026-12-01").max(day("2026-12-02"))), (budget.min(plan), budget.max(plan))];
    soft.sort();
    assert_eq!(joined(true), soft, "date and folder");
    // The map is the same every time it's made.
    let again = map::vault(&journal);
    for (a, b) in m.nodes.iter().zip(&again.nodes) {
        assert_eq!(a.at, b.at);
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn no_two_pages_of_the_vault_sit_on_one_another() {
    let folder = scratch("spread");
    for d in 1..=12 {
        let text = format!("Day {d}. Writing about [[Topic {}]] and [[Topic {}]].\n", d % 3, d % 4);
        std::fs::write(folder.join(format!("2026-11-{d:02}.whorl")), text).unwrap();
    }
    for n in 0..6 {
        std::fs::create_dir_all(folder.join("Notes")).unwrap();
        std::fs::write(folder.join(format!("Notes/Note {n} about nothing much.whorl")), format!("# Note {n} about nothing much\n\nSee [[Topic {}]].\n", n % 3)).unwrap();
    }
    let m = map::vault(&Journal::open(folder.clone()));
    assert_eq!(m.nodes.len(), 18);
    for (i, a) in m.nodes.iter().enumerate() {
        assert!(a.at[0] - a.w / 2.0 >= 0.0 && a.at[0] + a.w / 2.0 <= m.size[0]);
        assert!(a.at[1] - map::NODE_H / 2.0 >= 0.0 && a.at[1] + map::NODE_H / 2.0 <= m.size[1]);
        for b in &m.nodes[i + 1..] {
            let apart = (a.at[0] - b.at[0]).abs() >= (a.w + b.w) / 2.0 - 0.5 || (a.at[1] - b.at[1]).abs() >= map::NODE_H - 0.5;
            assert!(apart, "{} and {} touch", a.label, b.label);
        }
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_vault_stays_about_the_size_of_its_writing() {
    // Pages that link to nothing drift apart unless they're kept together. A dozen mostly
    // unlinked pages stay within a window or two, not spread over the screen and beyond.
    let folder = scratch("compact");
    for d in 1..=8 {
        std::fs::write(folder.join(format!("2026-12-{d:02}.whorl")), format!("Day {d}, nothing linked.\n")).unwrap();
    }
    for n in 0..4 {
        std::fs::create_dir_all(folder.join("Notes")).unwrap();
        std::fs::write(folder.join(format!("Notes/Loose {n}.whorl")), format!("# Loose {n}\n\nAlone.\n")).unwrap();
    }
    let m = map::vault(&Journal::open(folder.clone()));
    assert_eq!(m.nodes.len(), 12);
    assert!(m.size[0] <= 1400.0 && m.size[1] <= 1400.0, "{:?}", m.size);
    for n in &m.nodes {
        assert!(n.at[0].is_finite() && n.at[1].is_finite());
        assert!(n.at[0] >= 0.0 && n.at[0] <= m.size[0] && n.at[1] >= 0.0 && n.at[1] <= m.size[1]);
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn an_empty_vault_has_nothing_to_map() {
    let folder = scratch("empty");
    let m = map::vault(&Journal::open(folder.clone()));
    assert!(m.nodes.is_empty());
    std::fs::remove_dir_all(&folder).unwrap();
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("whorl-map-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

// ---- as a person finds it ----

impl Window {

    fn map(&self) -> &Map {
        self.rt.state.map.as_ref().expect("the map is open")
    }

    fn node(&self, starts: &str) -> usize {
        self.map().nodes.iter().position(|n| n.label.starts_with(starts)).unwrap_or_else(|| panic!("no node starts with {starts}"))
    }
}

#[test]
fn the_map_opens_from_the_palette_and_escape_returns() {
    let mut w = Window::day_folder("palette", EXAMPLE);
    w.ctrl('k');
    w.write("page map");
    let first = w.rt.state.palette.as_ref().unwrap().offers.first().map(|o| o.label.clone());
    assert_eq!(first.as_deref(), Some("Page map"));
    w.press(Key::Enter);
    w.settle();
    assert_eq!(w.map().scope, Scope::Page);
    w.press(Key::Escape);
    w.settle();
    assert!(w.rt.state.map.is_none());
    // The writing is still there, ready to carry on with.
    assert!(w.rt.state.tree.source().starts_with("Walked to work"));
}

#[test]
fn pressing_a_thought_on_the_map_goes_to_it() {
    let mut w = Window::day_folder("goto", EXAMPLE);
    w.rt.update(|s, tx| s.run(Command::Map, tx));
    w.settle();
    let n = w.node("Try it on purpose");
    w.click(&format!("map-node-{n}"));
    assert!(w.rt.state.map.is_none());
    assert!(w.rt.state.me.is_some_and(|me| w.rt.state.tree[me].body.text.starts_with("Try it on purpose")));
}

#[test]
fn the_map_takes_no_writing() {
    let mut w = Window::day_folder("still", EXAMPLE);
    w.rt.update(|s, tx| s.run(Command::Map, tx));
    w.settle();
    let before = w.rt.state.tree.source();
    w.write("nothing\n");
    w.ctrl('b');
    w.ctrl('z');
    assert!(w.rt.state.map.is_some());
    assert_eq!(w.rt.state.tree.source(), before);
}

#[test]
fn the_vault_map_is_one_click_away() {
    let mut w = Window::day_folder("vault", EXAMPLE);
    w.click("map");
    assert_eq!(w.map().scope, Scope::Page);
    w.click("map-scope-vault");
    assert_eq!(w.map().scope, Scope::Vault);
    assert!(w.map().nodes.iter().any(|n| n.page == Page::Day(today())));
    // Going to a page leaves the map.
    w.rt.update(|s, tx| s.go(Page::Day(today().yesterday().unwrap()), tx));
    w.settle();
    assert!(w.rt.state.map.is_none());
}
