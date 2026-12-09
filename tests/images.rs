//! Pictures, driven as a person drives them: pasted or dropped in, kept in the vault, written as
//! links that read back as the same pictures, and moved with keys like any other block.

mod shot;

use shot::Shot as Window;

use rune::{ClipboardContent, ClipboardImage, Key};
use whorl::app::Page;
use whorl::format;
use whorl::journal::today;
use whorl::tree::Tree;

impl Window {

    /// The pictures in the attachments folder, by name.
    fn kept(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.folder.join("Attachments")).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    /// Opens the page again from its file, as if the window had just been opened on it.
    fn reopen(&mut self, page: Page) {
        self.rt.update(move |s, tx| {
            s.page = Page::File("/nowhere/else".into());
            s.go(page, tx);
        });
        self.settle();
    }
}

/// A picture of `w` by `h`, as PNG bytes: a gradient, so it's plainly a picture.
fn png(w: u32, h: u32) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba.extend([(x * 255 / w) as u8, (y * 255 / h) as u8, 160, 255]);
        }
    }
    ClipboardImage::from_rgba(w, h, &rgba).expect("a picture").png().to_vec()
}

fn paste_picture(w: &mut Window) {
    let image = ClipboardImage::from_png(png(4, 3)).expect("a picture");
    w.rt.paste_content(ClipboardContent::new("").with_image(image));
    w.settle();
}

#[test]
fn a_picture_is_its_own_block_and_reads_back_as_it_was_written() {
    for src in ["Before.\n\n![](Attachments/2026-12-09-143210.png)\n\nAfter.\n", "After.\n\n- ![](../Attachments/river.png)\n", "![a](b.png)\n\n![](c.gif)\n"] {
        let t = Tree::parse(src);
        assert_eq!(t.source(), src);
        assert_eq!(Tree::parse(&t.source()).source(), src);
    }
    let t = Tree::parse("Before.\n\n![](Attachments/x.png)\n");
    let pictures: Vec<_> = t.order().into_iter().filter_map(|id| t.picture(id)).collect();
    assert_eq!(pictures, [("", "Attachments/x.png")]);
}

#[test]
fn a_link_that_is_not_a_picture_is_text() {
    let web = "![a](https://example.com/a.png)";
    let t = Tree::parse(&format!("{web}\n"));
    assert_eq!(t.order().len(), 1);
    assert!(t.picture(t.order()[0]).is_none());
    // A link is text with a link in it, and writes back as the same link.
    assert_eq!(t.source(), format!("{web}\n"));
    let again = Tree::parse(&t.source());
    assert_eq!(again.source(), format!("{web}\n"));
    assert_eq!(format::picture("![a](my pic.png)"), None);
    assert_eq!(format::picture("![a](pic.png)"), Some(("a", "pic.png")));
    assert_eq!(format::words("![alt](pic.png)"), "alt");
}

#[test]
fn a_pasted_picture_is_copied_into_the_vault_and_linked_after_the_block() {
    let mut w = Window::day_folder("paste", "");
    w.write("Walked to work.");
    paste_picture(&mut w);
    let kept = w.kept();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].ends_with(".png"));
    assert!(w.folder.join("Attachments").join(&kept[0]).is_file());
    assert_eq!(w.source(), format!("Walked to work.\n\n![](Attachments/{})\n", kept[0]));
    // The writing goes on below the picture.
    w.write("Then the river.");
    assert!(w.source().ends_with("\n\nThen the river.\n"), "{:?}", w.source());
}

#[test]
fn a_dropped_picture_file_is_copied_and_a_dropped_document_still_opens() {
    let mut w = Window::day_folder("drop", "Morning.\n");
    let from = w.folder.join("IMG 0042.JPG");
    std::fs::write(&from, png(6, 4)).unwrap();
    w.rt.drop_files(vec![from.clone()], None);
    w.settle();
    let kept = w.kept();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].ends_with(".jpg"), "{kept:?}");
    assert!(w.source().starts_with("Morning.\n\n![](Attachments/"), "{:?}", w.source());
    assert!(matches!(w.rt.state.page, Page::Day(_)));
    // Anything else dropped opens as a page, as it always has.
    let other = w.folder.join("elsewhere.whorl");
    std::fs::write(&other, "Not ours.\n").unwrap();
    w.rt.drop_files(vec![other.clone()], None);
    w.settle();
    assert_eq!(w.rt.state.page, Page::File(other));
}

#[test]
fn keys_on_a_picture_move_around_it() {
    let mut w = Window::day_folder("keys", "");
    w.write("Walked.");
    paste_picture(&mut w);
    let with_picture = w.source();
    // Up moves onto the picture, and typing goes in after it.
    w.press(Key::Up);
    w.write("x");
    assert_eq!(w.source(), format!("{}\n\nx\n", with_picture.trim_end()));
    // Backspace in that new paragraph removes the text; Backspace on the picture removes it.
    w.press(Key::Backspace);
    w.press(Key::Up);
    w.press(Key::Backspace);
    assert_eq!(w.source(), "Walked.\n");
}

#[test]
fn a_picture_comes_back_on_a_reopened_page_and_is_still_there() {
    let mut w = Window::day_folder("reopen", "");
    w.write("Here.");
    paste_picture(&mut w);
    w.rt.update(|s, _| {
        s.save();
    });
    let saved = std::fs::read_to_string(w.folder.join(format!("{}.whorl", today()))).unwrap();
    assert_eq!(saved, w.source());
    w.reopen(Page::Day(today()));
    assert_eq!(w.source(), saved);
    let shown = w.rt.state.tree.order().into_iter().find(|&id| w.rt.state.tree.picture(id).is_some()).expect("a picture");
    let (_, src) = w.rt.state.tree.picture(shown).unwrap();
    assert!(w.rt.state.picture_file(src).is_some());
}

#[test]
fn a_picture_that_moved_with_its_note_is_found_and_relinked_on_save() {
    let mut w = Window::day_folder("moved", "");
    std::fs::create_dir_all(w.folder.join("Attachments")).unwrap();
    std::fs::write(w.folder.join("Attachments/kettle.png"), png(4, 4)).unwrap();
    // The note is one folder down, so its link should say ../../, but says ../.
    let note = w.folder.join("Notes/Work/Kettle.whorl");
    std::fs::create_dir_all(note.parent().unwrap()).unwrap();
    std::fs::write(&note, "# Kettle\n\n![](../Attachments/kettle.png)\n\nDescale it.\n").unwrap();
    w.reopen(Page::Note(note.clone()));
    let found = w.rt.state.tree.order().into_iter().find_map(|id| w.rt.state.tree.picture(id).map(|p| p.1.to_owned())).unwrap();
    assert!(w.rt.state.picture_file(&found).is_some(), "the picture shows by its name");
    // Writing the note puts its link right.
    w.rt.update(|s, tx| {
        let id = s.tree.order().into_iter().find(|&id| s.tree[id].body.text.starts_with("Descale")).unwrap();
        s.focus(id, None, tx);
        s.field(id).insert_user("!");
        s.typed(id, tx);
        s.save();
    });
    let written = std::fs::read_to_string(&note).unwrap();
    assert!(written.contains("![](../../Attachments/kettle.png)"), "{written:?}");
    // Focus with no caret puts it at the start of the paragraph.
    assert!(written.ends_with("\n\n!Descale it.\n"), "{written:?}");
}
