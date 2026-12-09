//! Links between pages, and thoughts turned into notes: the app driven as a person drives it.

use std::path::{Path, PathBuf};

use rune::{Env, Key, KeyEvent, Mods, Runtime, prefs::Prefs};
use whorl::app::{App, Command, Page};
use whorl::format::WIKI;
use whorl::journal::{Journal, today};
use whorl::tree::Tree;

struct Window {
    rt: Runtime<App>,
    folder: PathBuf,
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Window {
    /// A journal with `source` as today and `files` beside it, relative to the vault.
    fn new(name: &str, source: &str, files: &[(&str, &str)]) -> Window {
        let folder = std::env::temp_dir().join(format!("whorl-links-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        if !source.is_empty() {
            std::fs::write(folder.join(format!("{}.whorl", today())), source).unwrap();
        }
        for (path, text) in files {
            let path = folder.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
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
        let mut w = Window { rt, folder };
        w.settle();
        w
    }

    fn settle(&mut self) {
        for _ in 0..60 {
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn key(&mut self, key: Key, mods: Mods) {
        self.rt.key(KeyEvent { key, mods });
        self.rt.frame(1.0 / 60.0);
        self.rt.frame(1.0 / 60.0);
    }

    fn press(&mut self, key: Key) {
        self.key(key, Mods::default());
    }

    fn ctrl(&mut self, c: char) {
        self.key(Key::Command(c), Mods { cmd: true, ctrl: true, ..Mods::default() });
    }

    /// Types, with `\n` for Enter, `\r` for Ctrl+Enter and `\t` for Tab.
    fn write(&mut self, words: &str) {
        for c in words.chars() {
            if c == '\r' {
                self.key(Key::Enter, Mods { cmd: true, ctrl: true, ..Mods::default() });
                continue;
            }
            self.press(match c {
                '\n' => Key::Enter,
                '\t' => Key::Tab,
                c => Key::Text(c.into()),
            });
        }
    }

    fn click(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("nothing on the page is called {key}"));
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.settle();
    }

    fn go(&mut self, page: Page) {
        self.rt.update(move |s, tx| s.go(page, tx));
        self.settle();
    }

    fn file(&self) -> PathBuf {
        self.folder.join(format!("{}.whorl", today()))
    }

    fn note_file(&self, name: &str) -> PathBuf {
        self.folder.join("Notes").join(format!("{name}.whorl"))
    }

    fn thought(&self, starts: &str) -> whorl::tree::Id {
        let t = &self.rt.state.tree;
        t.order().into_iter().find(|&id| t[id].body.text.starts_with(starts)).unwrap_or_else(|| panic!("no block starts with {starts}"))
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// The text of each link in a block, as the editor marks them.
fn links_in(tree: &Tree, starts: &str) -> Vec<String> {
    let body = tree.order().into_iter().map(|id| &tree[id].body).find(|b| b.text.starts_with(starts)).expect("a block");
    body.marks().iter().filter(|m| m.mark.link_url() == Some(WIKI)).map(|m| body.text[m.range()].to_owned()).collect()
}

#[test]
fn wikilinks_read_and_write_as_they_look() {
    let source = "See [[Bread]] and [[2026-12-07]], and `[[code]]`.\n";
    let t = Tree::parse(source);
    assert_eq!(t.source(), source);
    assert_eq!(links_in(&t, "See"), ["[[Bread]]", "[[2026-12-07]]"]);
    // Whatever is typed inside the brackets is kept as it is, and comes back the same.
    let odd = Tree::parse("Bread *and* [[Bread *now*]] ok\n").source();
    assert_eq!(Tree::parse(&odd).source(), odd);
}

#[test]
fn a_day_and_a_note_find_each_other() {
    let dir = std::env::temp_dir().join(format!("whorl-links-journal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (day, now) = (today().yesterday().unwrap().yesterday().unwrap(), today());
    std::fs::create_dir_all(dir.join("Notes")).unwrap();
    std::fs::write(dir.join(format!("{day}.whorl")), "Went to [[Bread]] and then to [[Soup]].\n").unwrap();
    std::fs::write(dir.join(format!("{now}.whorl")), "Nothing linked.\n").unwrap();
    std::fs::write(dir.join("Notes/Bread.whorl"), "# Bread\n\nFlour, water.\n").unwrap();
    std::fs::write(dir.join("Notes/Soup.whorl"), "# Soup\n\nSee [[bread]] again.\n").unwrap();
    let mut j = Journal::open(dir.clone());
    let bread = dir.join("Notes/Bread.whorl");
    assert_eq!(j.linked("bread"), Some(Page::Note(bread.clone())));
    assert_eq!(j.linked(&day.to_string()), Some(Page::Day(day)));
    assert_eq!(j.linked("Nowhere"), None);
    // What links to Bread, days first, and never Bread itself.
    let backs: Vec<Page> = j.linking_to(&Page::Note(bread.clone())).into_iter().map(|b| b.page).collect();
    assert_eq!(backs, [Page::Day(day), Page::Note(dir.join("Notes/Soup.whorl"))]);
    // Renaming Bread rewrites the links in the files, and in what the journal remembers of them.
    j.retitle("Bread", "Loaf", &Page::File(PathBuf::new())).unwrap();
    assert_eq!(read(&dir.join(format!("{day}.whorl"))), "Went to [[Loaf]] and then to [[Soup]].\n");
    assert!(read(&dir.join("Notes/Soup.whorl")).contains("See [[Loaf]] again."));
    assert_eq!(j.days[&day].blocks[0], "Went to [[Loaf]] and then to [[Soup]].");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_note_made_from_a_day_is_nested_under_it() {
    let dir = std::env::temp_dir().join(format!("whorl-links-origin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let day = today();
    std::fs::create_dir_all(dir.join("Notes")).unwrap();
    std::fs::write(dir.join(format!("{day}.whorl")), "Started.\n").unwrap();
    let made = dir.join("Notes/Flour.whorl");
    std::fs::write(&made, format!("# Flour\n\nCame from [[{day}]].\n\n- Sieve it\n")).unwrap();
    // A note that came from a page that isn't there is just a note.
    let lost = dir.join("Notes/Lost.whorl");
    std::fs::write(&lost, "# Lost\n\nCame from [[2001-01-01]].\n").unwrap();
    // Two notes that came from each other are both shown, flat, rather than hidden.
    std::fs::write(dir.join("Notes/Ping.whorl"), "# Ping\n\nCame from [[Pong]].\n").unwrap();
    std::fs::write(dir.join("Notes/Pong.whorl"), "# Pong\n\nCame from [[Ping]].\n").unwrap();
    let j = Journal::open(dir.clone());
    let branches = j.branches();
    assert_eq!(branches.get(&Page::Day(day)), Some(&vec![made]));
    assert_eq!(branches.len(), 1, "{branches:?}");
    assert!(j.parent_of(&lost).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn typing_double_brackets_offers_a_link_and_picking_one_makes_it() {
    let mut w = Window::new("picker", "Ask about\n", &[("Notes/Bread.whorl", "# Bread\n\nFlour.\n")]);
    w.rt.update(|s, tx| {
        let p = s.tree.paragraphs()[0];
        s.focus(p, Some(usize::MAX), tx);
    });
    w.settle();
    w.write(" [[");
    assert!(w.rt.state.link.is_some(), "the picker opens after [[");
    assert!(w.rt.find("link-0").is_some(), "the picker is drawn under the writing");
    w.write("bre");
    w.settle();
    assert_eq!(w.rt.state.link.as_ref().map(|l| l.offers[0].label.clone()), Some("Bread".into()));
    w.press(Key::Enter);
    w.settle();
    assert!(w.rt.state.link.is_none());
    assert_eq!(links_in(&w.rt.state.tree, "Ask about"), ["[[Bread]]"]);
    assert_eq!(w.rt.state.source(), "Ask about [[Bread]]\n");
}

#[test]
fn the_brackets_close_themselves_and_the_caret_sits_between_them() {
    let mut w = Window::new("picker-close", "Ask about\n", &[("Notes/Bread.whorl", "# Bread\n\nFlour.\n")]);
    w.rt.update(|s, tx| {
        let p = s.tree.paragraphs()[0];
        s.focus(p, Some(usize::MAX), tx);
    });
    w.settle();
    w.write(" [[");
    w.settle();
    let me = w.rt.state.me.unwrap();
    assert_eq!(w.rt.state.tree[me].body.text, "Ask about [[]]");
    assert_eq!(w.rt.state.tree[me].body.focus, "Ask about [[".len(), "the caret is between the brackets");
    // What's typed goes between them.
    w.write("bre");
    w.settle();
    assert_eq!(w.rt.state.tree[me].body.text, "Ask about [[bre]]");
    // A closing bracket typed by hand doesn't make a third: it goes past the pair.
    w.write("]");
    w.settle();
    assert_eq!(w.rt.state.tree[me].body.text, "Ask about [[bre]]");
    assert_eq!(w.rt.state.tree[me].body.focus, "Ask about [[bre]]".len());
}

#[test]
fn the_picker_steps_with_the_arrows_and_leaves_the_brackets_alone_on_escape() {
    let mut w = Window::new("picker-keys", "Ask about\n", &[("Notes/Bread.whorl", "# Bread\n\nFlour.\n"), ("Notes/Butter.whorl", "# Butter\n\nSalt.\n")]);
    w.rt.update(|s, tx| {
        let p = s.tree.paragraphs()[0];
        s.focus(p, Some(usize::MAX), tx);
    });
    w.settle();
    w.write(" [[b");
    w.settle();
    assert_eq!(w.rt.state.link.as_ref().map(|l| l.offers.len()), Some(3));
    w.press(Key::Down);
    w.settle();
    assert_eq!(w.rt.state.link.as_ref().map(|l| l.picked), Some(1));
    w.press(Key::Up);
    w.settle();
    assert_eq!(w.rt.state.link.as_ref().map(|l| l.picked), Some(0));
    // Escape leaves what was typed as it was: the brackets closed themselves, so it's a link.
    w.press(Key::Escape);
    w.settle();
    assert!(w.rt.state.link.is_none());
    assert!(w.rt.state.source().starts_with("Ask about [[b]]"), "{}", w.rt.state.source());
}

#[test]
fn a_link_to_nothing_makes_a_note_when_followed() {
    let mut w = Window::new("follow", "Went to [[Plum tart]].\n", &[]);
    w.rt.update(|s, tx| s.open_name("Plum tart", tx));
    w.settle();
    assert_eq!(w.rt.state.page, Page::Note(w.note_file("Plum tart")));
    assert_eq!(w.rt.state.name(), "Plum tart");
    assert_eq!(read(&w.note_file("Plum tart")), "# Plum tart\n");
    // Links to a day are followed by its date.
    w.rt.update(|s, tx| s.open_name(&today().to_string(), tx));
    w.settle();
    assert_eq!(w.rt.state.page, Page::Day(today()));
}

#[test]
fn a_page_lists_what_links_to_it_and_renaming_it_follows_them() {
    let mut w = Window::new("backlinks", "Went to [[Bread]].\n", &[("Notes/Bread.whorl", "# Bread\n\nFlour, water.\n")]);
    w.go(Page::Note(w.note_file("Bread")));
    assert!(w.rt.find("backlink-0").is_some(), "the day that links here is listed");
    assert!(w.rt.find("backlink-1").is_none());
    // Renaming the note, then going away, rewrites the day.
    w.click("title-field");
    w.press(Key::End);
    w.write(" loaf");
    w.ctrl('t');
    w.settle();
    assert_eq!(read(&w.file()), "Went to [[Bread loaf]].\n");
    assert_eq!(w.rt.state.journal.linked("Bread loaf"), Some(Page::Note(w.note_file("Bread loaf"))));
}

#[test]
fn a_thought_becomes_a_note_that_links_back_and_sits_under_its_day() {
    let day = today();
    let source = "Walked to work the long way.\n\n- I stopped in winter, which was fair enough\n  - What else am I still not doing?\n- Twenty minutes is nothing.\n";
    let mut w = Window::new("thought", source, &[]);
    let id = w.thought("I stopped");
    w.rt.update(move |s, tx| s.focus(id, Some(0), tx));
    w.settle();
    w.rt.update(|s, tx| s.run(Command::MakeNote, tx));
    w.settle();
    let note = w.note_file("I stopped in winter, which was fair enough");
    assert_eq!(
        read(&note),
        format!("# I stopped in winter, which was fair enough\n\nCame from [[{day}]].\n\n- What else am I still not doing?\n")
    );
    // Where the thought was keeps a link to the note, and nothing under it.
    assert_eq!(read(&w.file()), "Walked to work the long way.\n\n- [[I stopped in winter, which was fair enough]]\n- Twenty minutes is nothing.\n");
    assert_eq!(links_in(&w.rt.state.tree, "[[I stopped"), ["[[I stopped in winter, which was fair enough]]"]);
    // The note is in the sidebar, under the day it came from.
    assert!(w.rt.find(&format!("note-{}", note.display())).is_some());
    assert_eq!(w.rt.state.journal.branches().get(&Page::Day(day)), Some(&vec![note.clone()]));
    // Following the link there opens the note.
    w.rt.update(|s, tx| s.open_name("I stopped in winter, which was fair enough", tx));
    w.settle();
    assert_eq!(w.rt.state.page, Page::Note(note));
}

#[test]
fn a_thought_with_a_second_paragraph_keeps_it_at_the_top_of_the_note() {
    let day = today();
    let mut w = Window::new("paragraphs", "Morning.\n\n- Bread first\n\n  more about it\n", &[]);
    let id = w.thought("Bread first");
    w.rt.update(move |s, tx| s.focus(id, Some(0), tx));
    w.settle();
    w.rt.update(|s, tx| s.run(Command::MakeNote, tx));
    w.settle();
    assert_eq!(read(&w.note_file("Bread first")), format!("# Bread first\n\nmore about it\n\nCame from [[{day}]].\n"));
}
