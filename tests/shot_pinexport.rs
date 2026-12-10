//! Screenshots for pinned pages and export, in a vault that looks lived in. Run with
//! `cargo test --features shots --test shot_pinexport -- --ignored`. The PNGs land in `target/shots`.
mod shot;

use std::path::PathBuf;
use std::process::Command;

use jiff::ToSpan;
use whorl::app::Page;
use whorl::export::{self, Format};
use whorl::journal::today;
use whorl::tree::Tree;

const TODAY: &str = "The bakery on the corner has gone. I walked past it twice before I believed it: the shutter down, and a sheet of paper taped inside the glass that says *thank you for twenty years* in marker.

- Mrs Okafor says it was the rent, not the flour. I’m not sure which I’d rather hear.
  - Should I go back for the rye before the weekend?
  - She still keeps the starter in a jar behind the till, I think.
- The long way round was twenty minutes longer, and worth it.

Three pages on the harbour essay before lunch. The middle one is still wrong.

- It opens on the ferry timetable. It should open on the gulls.
  - Start with the gulls, and cut the timetable down to a line.
- Read it aloud on the stairs. It’s better aloud.

## What the week leaves

A quote from the notice, word for word:

> Twenty years in marker, and the rent was the reason.

Dinner was bread and the last of the soup. Good enough. **Write it down before it goes.**
";

/// The vault: today, a few days before, and some notes, some of which get pinned.
fn vault() -> Vec<(String, String)> {
    let day = |n: i64| today().checked_sub(n.days()).unwrap().to_string();
    vec![
        ("TODAY.whorl".into(), TODAY.into()),
        (format!("{}.whorl", day(1)), "The rain kept up all afternoon.\n\n- Finished the Patrick Leigh Fermor at last. Sent it back to the library early.\n\nSoup for dinner, then down to the river and back in the dark.\n".into()),
        (format!("{}.whorl", day(3)), "Nothing much. Called Dad.\n\n- He’s getting the hearing aids in January.\n  - Ask whether the insurance covers the second pair.\n".into()),
        (format!("{}.whorl", day(6)), "Started the harbour essay properly today.\n\n- Two thousand words, mostly wrong.\n- Found a good line about gulls in the notebook from August.\n".into()),
        ("Notes/Harbour essay.whorl".into(), "# Harbour essay\n\nWhat the town looks like at six in the morning, before the ferry. The gulls come first, then the bakery van, then the men with the nets.\n\n- Keep it to one ferry.\n".into()),
        ("Notes/Sourdough starter.whorl".into(), "# Sourdough starter\n\nFeed at eight, twice on hot days.\n\n- 100 g flour and 100 g water, no more.\n- Keep it in the blue jar, not the glass one.\n".into()),
        ("Notes/Books to read.whorl".into(), "# Books to read\n\n- The Overstory\n- Ice, by Anna Kavan\n- Lanny\n".into()),
        ("Notes/Christmas list.whorl".into(), "# Christmas list\n\n- Dad: a proper torch\n- Priya: the cookbook with the blue cover\n".into()),
    ]
}

fn shot_with_vault() -> shot::Shot {
    let files = vault();
    let refs: Vec<(&str, &str)> = files.iter().map(|(p, s)| (p.as_str(), s.as_str())).collect();
    shot::Shot::new("pinexport", &refs, false)
}

/// A right-click on something on the page, as a person makes it.
fn right_click(s: &mut shot::Shot, key: &str) {
    let (x, y) = s.rt.find(key).unwrap_or_else(|| panic!("nothing on the page is called {key}"));
    s.rt.pointer_move(x, y);
    s.rt.secondary_down(x, y);
    s.rt.secondary_up(x, y);
    s.settle();
}

#[test]
#[ignore]
fn pinned() {
    let mut s = shot_with_vault();
    let folder = s.folder.clone();
    // The pinned pages, in the order they were pinned: today, then the essay and the starter.
    let pins = vec![
        Page::Day(today()),
        Page::Note(folder.join("Notes/Harbour essay.whorl")),
        Page::Note(folder.join("Notes/Sourdough starter.whorl")),
    ];
    s.rt.update(move |app, _| {
        for page in &pins {
            app.toggle_pin(page);
        }
    });
    s.settle();
    s.save("pinned");
}

#[test]
#[ignore]
fn export() {
    let mut s = shot_with_vault();
    // A right-click on the writing's heading opens the menu for the page, with the export and print
    // commands in it.
    right_click(&mut s, "title");
    s.save("export");
}

/// The exported PDF of a day, rendered as a page, so the file itself can be seen.
#[test]
#[ignore]
fn export_pdf() {
    let tree = Tree::parse(TODAY);
    let bytes = export::render(Format::Pdf, &today().strftime("%A, %B %-d").to_string(), "Journal", &tree);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/shots");
    std::fs::create_dir_all(&dir).unwrap();
    let pdf = dir.join("export-pdf.pdf");
    std::fs::write(&pdf, bytes).unwrap();
    let png = dir.join("export-pdf.png");
    let status = Command::new("gs")
        .args(["-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-sDEVICE=png16m", "-r110", "-dFirstPage=1", "-dLastPage=1"])
        .arg(format!("-sOutputFile={}", png.display()))
        .arg(&pdf)
        .status();
    match status {
        Ok(s) if s.success() => {}
        _ => eprintln!("ghostscript isn’t here, so the PDF was only written to {}", pdf.display()),
    }
}
