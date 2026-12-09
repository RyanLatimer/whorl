//! Pinned pages, and export and print, driven as a person drives them: real presses and keys,
//! through layout, with no window.

use std::path::{Path, PathBuf};

use rune::{Env, Key, KeyEvent, Mods, Runtime, prefs::Prefs};
use whorl::app::{App, Item, Page};
use whorl::export::{self, Format};
use whorl::journal::today;
use whorl::tree::Tree;

/// What a PDF says, read back the way a reader would: the glyphs on each page, through the
/// ToUnicode maps the file carries. The text isn't in the file as text any more — the fonts are
/// embedded and the words are glyph ids — so this is the honest way to ask what it says.
fn pdf_words(bytes: &[u8]) -> String {
    // A `<hex>` token at `at`: its digits and where it ends.
    let token = |at: usize| -> Option<(&[u8], usize)> {
        let close = bytes[at..].iter().position(|&b| b == b'>').map(|p| at + p)?;
        let hex = &bytes[at + 1..close];
        (!hex.is_empty() && hex.iter().all(|b| b.is_ascii_hexdigit())).then_some((hex, close + 1))
    };
    let number = |hex: &[u8]| u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok();

    let mut glyphs: std::collections::HashMap<u16, char> = Default::default();
    // Only inside a beginbfchar block: the font files themselves are full of stray `<…>` shapes,
    // and reading the whole file as text would corrupt the maps. The first face wins a glyph id,
    // since the maps come in object order and the writing is mostly the regular face.
    let (mut i, mut mapping) = (0, false);
    while i < bytes.len() {
        if bytes[i..].starts_with(b"beginbfchar") {
            mapping = true;
            i += 11;
        } else if bytes[i..].starts_with(b"endbfchar") {
            mapping = false;
            i += 9;
        } else if mapping && bytes[i] == b'<' {
            let mut done = false;
            if let Some((gid_hex, after)) = token(i)
                && bytes.get(after) == Some(&b' ')
                && bytes.get(after + 1) == Some(&b'<')
                && let Some((uni_hex, end)) = token(after + 1)
            {
                if let Some(gid) = number(gid_hex) {
                    let units: Vec<u16> = uni_hex.chunks(4).filter_map(number).collect();
                    if let Some(Ok(c)) = char::decode_utf16(units).next() {
                        glyphs.entry(gid).or_insert(c);
                    }
                }
                i = end;
                done = true;
            }
            if !done {
                i += 1;
            }
        } else {
            i += 1;
        }
    }

    let mut out = String::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'<' {
            if let Some((hex, end)) = token(at)
                && hex.len() % 4 == 0
                && bytes.get(end..end + 3) == Some(b" Tj")
            {
                for chunk in hex.chunks(4) {
                    if let Some(g) = number(chunk) && let Some(c) = glyphs.get(&g) {
                        out.push(*c);
                    }
                }
                at = end;
                continue;
            }
        }
        at += 1;
    }
    out
}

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
    /// A journal with `source` as today.
    fn new(name: &str, source: &str) -> Window {
        let folder = std::env::temp_dir().join(format!("whorl-pinexport-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{}.whorl", today())), source).unwrap();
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

    /// Types, with `\n` for Enter.
    fn write(&mut self, words: &str) {
        for c in words.chars() {
            self.press(match c {
                '\n' => Key::Enter,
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

    fn right_click(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("nothing on the page is called {key}"));
        self.rt.pointer_move(x, y);
        self.rt.secondary_down(x, y);
        self.rt.secondary_up(x, y);
        self.settle();
    }

    /// Pick a line of the palette by typing its name.
    fn command(&mut self, name: &str) {
        self.ctrl('k');
        self.write(name);
        self.press(Key::Enter);
        self.settle();
    }

    fn note(&mut self, title: &str) -> PathBuf {
        self.ctrl('n');
        self.settle();
        self.write(title);
        self.settle();
        self.folder.join("Notes").join(format!("{title}.whorl"))
    }

    fn file(&self) -> PathBuf {
        self.folder.join(format!("{}.whorl", today()))
    }
}

/// The key of a row in the Pinned section, for the page at `rel` from the vault.
fn pin_key(rel: &str) -> String {
    format!("pin-{}", Path::new(rel).display())
}

fn note_rel(title: &str) -> String {
    Path::new("Notes").join(format!("{title}.whorl")).display().to_string()
}

fn day_rel() -> String {
    today().to_string()
}

#[test]
fn pins_keep_their_order_and_belong_to_their_vault() {
    let mut w = Window::new("pins", "Now.\n");
    let soup = w.note("Soup");
    w.right_click(&format!("note-{}", soup.display()));
    w.click("menu-pin");
    w.right_click(&format!("day-{}", today()));
    w.click("menu-pin");
    assert_eq!(w.rt.state.pinned(), vec![Page::Note(soup.clone()), Page::Day(today())]);
    assert!(w.rt.find(&pin_key(&note_rel("Soup"))).is_some() && w.rt.find(&pin_key(&day_rel())).is_some());

    // The menu says Unpin for a page that's pinned, and takes it off.
    w.right_click(&pin_key(&note_rel("Soup")));
    let labels: Vec<String> = w.rt.state.menu.as_ref().unwrap().items.iter().map(|i: &Item| i.label(&w.rt.state)).collect();
    assert!(labels.contains(&"Unpin".to_string()), "{labels:?}");
    w.click("menu-pin");
    assert_eq!(w.rt.state.pinned(), vec![Page::Day(today())]);

    // The palette pins and unpins the page that's open, which is today once we've gone there.
    w.ctrl('t');
    w.settle();
    w.command("unpin this page");
    assert!(w.rt.state.pinned().is_empty());
    w.command("pin this page");
    assert_eq!(w.rt.state.pinned(), vec![Page::Day(today())]);
    // Back to a vault with the one pin, for what follows.
    w.command("unpin this page");
    assert!(w.rt.state.pinned().is_empty());

    // Pins are kept per vault: another vault has none, and this one's come back when it's opened again.
    w.right_click(&format!("note-{}", soup.display()));
    w.click("menu-pin");
    let home = w.folder.clone();
    let work = home.join("Work vault");
    std::fs::create_dir_all(&work).unwrap();
    let to = work.clone();
    w.rt.update(move |s, tx| s.open_vault(to, tx));
    w.settle();
    assert!(w.rt.state.pinned().is_empty());
    w.rt.update(move |s, tx| s.open_vault(home, tx));
    w.settle();
    assert_eq!(w.rt.state.pinned(), vec![Page::Note(soup)]);
}

#[test]
fn a_pinned_note_follows_its_name_and_is_forgotten_when_deleted() {
    let mut w = Window::new("pins-follow", "Now.\n");
    let bread = w.note("Bread");
    w.right_click(&format!("note-{}", bread.display()));
    w.click("menu-pin");
    assert_eq!(w.rt.state.pinned(), vec![Page::Note(bread.clone())]);

    // Renaming it keeps it pinned, under its new name.
    w.right_click(&pin_key(&note_rel("Bread")));
    w.press(Key::Down);
    w.press(Key::Enter);
    w.settle();
    w.write("Toast");
    w.settle();
    let toast = w.folder.join("Notes/Toast.whorl");
    assert_eq!(w.rt.state.pinned(), vec![Page::Note(toast.clone())]);
    assert!(w.rt.find(&pin_key(&note_rel("Toast"))).is_some());

    // Deleting it takes the pin with it, so nothing is left in the sidebar that isn't there.
    w.right_click(&pin_key(&note_rel("Toast")));
    w.click("menu-delete");
    assert!(w.rt.state.pinned().is_empty());
    assert!(w.rt.find(&pin_key(&note_rel("Toast"))).is_none());
}

#[test]
fn a_note_moved_into_a_folder_stays_pinned() {
    let mut w = Window::new("pins-folder", "Now.\n");
    let soup = w.note("Soup");
    w.right_click(&format!("note-{}", soup.display()));
    w.click("menu-pin");
    w.right_click(&pin_key(&note_rel("Soup")));
    w.click("menu-move");
    w.click("menu-new-folder");
    w.write("Food\n");
    w.settle();
    let moved = w.folder.join("Notes/Food/Soup.whorl");
    assert!(moved.exists());
    assert_eq!(w.rt.state.pinned(), vec![Page::Note(moved)]);
}

#[test]
fn the_writing_menu_exports_and_prints() {
    let source = "Walked to work the long way.\n\n- I stopped in winter, which was fair enough.\n  - What else am I still not doing?\n- Twenty minutes is nothing.\n";
    let mut w = Window::new("export", source);
    // A right-click on the day's name opens the menu for the writing.
    w.right_click("title");
    assert!(w.rt.find("menu-export-pdf").is_some() && w.rt.find("menu-export-html").is_some() && w.rt.find("menu-print").is_some());
    assert!(w.rt.find("menu-delete").is_none());
    w.press(Key::Escape);
    w.settle();

    // Export as PDF: the save dialog answers with a path, and the file is written there.
    let pdf = w.folder.join("out.pdf");
    w.right_click("title");
    w.click("menu-export-pdf");
    w.rt.resolve_file_dialog(Some(pdf.clone())).unwrap();
    w.settle();
    let bytes = std::fs::read(&pdf).unwrap();
    assert!(bytes.starts_with(b"%PDF-1.4"), "{:?}", &bytes[..12.min(bytes.len())]);
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("/FontFile2") && text.contains("/Identity-H"), "the fonts are embedded, not named");
    let words = pdf_words(&bytes);
    assert!(words.contains("Walked to work the long way."), "{words}");
    assert!(words.contains("What else am I still not doing?"), "{words}");
    assert!(w.rt.state.toast.as_ref().is_some_and(|t| t.text.starts_with("Exported")));

    // Export as HTML, from the palette.
    let html = w.folder.join("out.html");
    w.ctrl('k');
    w.write("export as html");
    w.press(Key::Enter);
    w.settle();
    w.rt.resolve_file_dialog(Some(html.clone())).unwrap();
    w.settle();
    let page = std::fs::read_to_string(&html).unwrap();
    assert!(page.starts_with("<!doctype html>") && page.contains("<ul class=\"thoughts\">") && page.contains("I stopped in winter, which was fair enough."));
    assert!(!page.contains("http://") && !page.contains("https://"), "an export reaches out to nothing");

    // Print sends the PDF to the system. Headless, there's no printer to send it to, and it says so.
    w.command("print");
    let said = w.rt.state.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
    assert!(said.starts_with("Printing isn’t set up here"), "{said}");
}

#[test]
fn a_blank_page_has_nothing_to_export() {
    let mut w = Window::new("blank-export", "");
    w.right_click("title");
    assert!(w.rt.find("menu-export-pdf").is_none() && w.rt.find("menu-print").is_none());
    w.press(Key::Escape);
    w.settle();
    w.ctrl('k');
    w.write("export");
    assert!(w.rt.state.palette.as_ref().unwrap().offers.iter().all(|o| !o.label.contains("Export")));
}

#[test]
fn a_html_export_nests_thoughts_under_what_they_came_from() {
    let tree = Tree::parse("One paragraph & <tags>.\n\n- a thought\n  - what it led to\n- a second thought\n\nTwo.\n");
    let html = String::from_utf8(export::render(Format::Html, "Monday", "Journal", &tree)).unwrap();
    assert!(html.contains("One paragraph &amp; &lt;tags&gt;"), "{html}");
    assert_eq!(html.matches("<ul class=\"thoughts\">").count(), 2, "{html}");
    let nested = html.find("what it led to").unwrap();
    let under = html[..nested].rfind("<ul class=\"thoughts\">").unwrap();
    assert!(under > html.find("a thought").unwrap(), "a thought's own thoughts are under it");
    assert!(html.contains("<h1>Monday</h1>") && html.contains("<p class=\"kicker\">Journal</p>"));
    // The page is one file, and the font is inside it.
    assert!(html.contains("data:font/ttf;base64,"));
    let empty = Tree::parse("");
    assert!(String::from_utf8(export::render(Format::Html, "Empty", "", &empty)).unwrap().contains("<h1>Empty</h1>"));
}

/// The object offsets in a PDF's cross-reference table lead to the objects they name.
#[test]
fn a_pdf_is_a_well_formed_file() {
    let mut source = String::new();
    for n in 0..120 {
        source.push_str(&format!("Paragraph {n}, with enough words in it to wrap onto a second line of the page and then a little more beyond that so the layout has work to do.\n\n"));
    }
    let tree = Tree::parse(&source);
    let bytes = export::render(Format::Pdf, "A long one", "Note", &tree);
    // The tail is plain ASCII, so it can be read as text to find where the cross-reference table starts.
    let tail = String::from_utf8_lossy(&bytes[bytes.len() - 40..]).into_owned();
    let start: usize = tail.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
    assert!(bytes[start..].starts_with(b"xref\n"));
    let table = String::from_utf8_lossy(&bytes[start..]).into_owned();
    let entries: Vec<&str> = table.lines().skip(3).take_while(|l| !l.starts_with("trailer")).collect();
    // The first entry is object 1: the table's own free entry has already been skipped.
    for (i, entry) in entries.iter().enumerate() {
        let at: usize = entry[..10].parse().unwrap();
        assert!(bytes[at..].starts_with(format!("{} 0 obj", i + 1).as_bytes()), "object {} at {at}", i + 1);
    }
    // Long enough for more than one page, and each page is counted.
    let text: String = bytes.iter().map(|&b| char::from(b)).collect();
    let pages = text.matches("/Type /Page /").count();
    assert!(pages >= 3, "{pages} pages");
    assert!(text.contains(&format!("/Count {pages}")));
    let words = pdf_words(&bytes);
    assert!(words.contains("Paragraph 0, with enough words") && words.contains("Paragraph 119, with"), "{words}");
}

#[test]
fn a_pdf_of_nothing_is_still_a_page() {
    let bytes = export::render(Format::Pdf, "Empty", "", &Tree::parse(""));
    assert!(bytes.starts_with(b"%PDF-1.4") && bytes.ends_with(b"%%EOF\n"));
}

#[test]
fn an_export_is_a_file_in_the_folder_it_was_given() {
    // Nothing about the page is written back when it's exported.
    let mut w = Window::new("export-untouched", "Kept as it was.\n");
    let before = std::fs::read_to_string(w.file()).unwrap();
    let pdf: PathBuf = w.folder.join("copy.pdf");
    w.right_click("title");
    w.click("menu-export-pdf");
    w.rt.resolve_file_dialog(Some(pdf.clone())).unwrap();
    w.settle();
    assert!(pdf.exists());
    assert_eq!(std::fs::read_to_string(w.file()).unwrap(), before);
}

