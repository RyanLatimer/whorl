//! Tables, footnotes and maths: how they're read and written, and how the editor treats them.

use std::path::PathBuf;

use rune::{Env, Key, KeyEvent, Mods, Runtime, prefs::Prefs};
use whorl::app::{App, Command, Page};
use whorl::format::{self, Notes, parse, read_source, write_body};
use whorl::journal::today;

/// `source` read as a day's entry and written back.
fn round_trip(source: &str) -> String {
    write_body(&parse(source)[0].body)
}

#[test]
fn a_table_round_trips() {
    let source = "Before the table.\n\n| Keeper | Lamps |\n| --- | :-: |\n|  |  |\n| Ada | 9 |\n\nAfter it.";
    assert_eq!(round_trip(source), source);
}

#[test]
fn table_rows_are_marked_and_kept_whole() {
    let body = &parse("| a | b |\n| - | - |\n| 1 | *2* |\n")[0].body;
    assert_eq!(body.text, "| a | b |\n| - | - |\n| 1 | *2* |");
    // The header isn't marked, as line 0 of a block can't be: the delimiter row under it is.
    assert_eq!(body.soft_breaks(), [1, 2]);
    assert!(body.blocks().iter().all(|b| *b == rune::Block::Code));
}

#[test]
fn a_pipe_line_without_a_delimiter_is_only_text() {
    let source = "a | b\nc | d";
    assert!(!format::is_rich(&parse(source)[0].body));
    assert_eq!(round_trip(source), "a | b c | d");
}

#[test]
fn a_fenced_block_that_looks_like_a_table_stays_fenced() {
    let source = "```\n| a | b |\n| - | - |\n```";
    assert_eq!(round_trip(source), source);
    assert!(!format::is_rich(&parse(source)[0].body));
}

#[test]
fn footnotes_round_trip_as_written() {
    let source = "A claim.[^1] Another.[^two]\n\n[^1]: The note.\n\n[^two]: The other note.";
    assert_eq!(round_trip(source), source);
}

#[test]
fn maths_round_trips_as_written() {
    let source = "Euler said $e^{i\\pi} + 1 = 0$, and $$\\sum_{n} a_n*b$$ is display.\n\nPrices of $5 and $6 aren't maths.";
    assert_eq!(round_trip(source), source);
}

#[test]
fn a_block_with_maths_or_footnotes_is_drawn_away_from_the_caret() {
    for source in ["Maths $x_1$ here.", "A note.[^1]", "[^1]: Only a definition."] {
        assert!(format::is_rich(&parse(source)[0].body), "{source}");
    }
    assert!(!format::is_rich(&parse("Plain, with a $5 price.")[0].body));
}

#[test]
fn footnotes_are_numbered_in_the_order_they_are_referred_to() {
    let trunk = parse("First.[^b] Then.[^a]\n\n[^a]: Alpha.\n\n[^b]: Beta.\n\nLast.[^c]\n\n[^c]: Gamma.");
    let notes = Notes::of(trunk.iter().map(|s| &s.body));
    let listed: Vec<_> = notes.list.iter().map(|n| (n.number, n.source.as_str())).collect();
    assert_eq!(listed, [(1, "Beta."), (2, "Alpha."), (3, "Gamma.")]);
}

#[test]
fn the_drawn_source_raises_references_and_leaves_definitions_at_the_foot() {
    let trunk = parse("A claim.[^x] And `code`.\n\n[^x]: The note, **bold**.\n\n$a^2$ stays.");
    let notes = Notes::of(trunk.iter().map(|s| &s.body));
    let drawn = read_source(&trunk[0].body, &notes);
    assert_eq!(drawn, "A claim.¹ And `code`.\n\n$a^2$ stays.");
}

#[test]
fn a_footnote_with_no_definition_is_numbered_but_not_listed() {
    let trunk = parse("Hanging.[^9]");
    let notes = Notes::of(trunk.iter().map(|s| &s.body));
    assert!(notes.list.is_empty());
    assert_eq!(read_source(&trunk[0].body, &notes), "Hanging.¹");
}

/// Damaged or hand-typed tables, notes and maths are read without panicking, and then settle.
#[test]
fn any_input_with_tables_notes_and_maths_settles_after_one_save() {
    let pieces = [
        "|", "| a |", "| - |", "|---|", "$", "$$", "$x$", "[^1]", "[^1]: ", "[", "]", "^", "\n", "\n\n", " ", "a", "*", "\\", "`", "```\n",
        "é", "字", "- ", "> ", "1. ", "---\n", ":", "|-|\n",
    ];
    let mut seed = 11u64;
    for _ in 0..20_000 {
        let mut source = String::new();
        for _ in 0..14 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            source.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
        }
        let first = parse(&source);
        let second = parse(&write_body_of(&first));
        let lines = |t: &str| t.trim().lines().map(|l| l.trim().to_owned()).collect::<Vec<_>>();
        let words = |s: &[format::Strand]| s.iter().map(|s| (s.id.clone(), lines(&s.body.text))).collect::<Vec<_>>();
        assert_eq!(words(&first), words(&second), "{source:?}");
    }
}

/// The strands of a file written back, the way Whorl would write them.
fn write_body_of(strands: &[format::Strand]) -> String {
    let mut out = String::new();
    for s in strands {
        if !s.id.is_empty() {
            out.push_str(&format!("\n\n~~ {}: {}\n\n", s.id, s.title));
        }
        out.push_str(&write_body(&s.body));
        out.push('\n');
    }
    out
}

// ---- the editor ----

/// The app driven the way a person drives it, as in `tests/app.rs`.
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
    fn new(name: &str, source: &str) -> Window {
        let folder = std::env::temp_dir().join(format!("whorl-blocks-{}-{name}", std::process::id()));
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

    fn press(&mut self, key: Key) {
        self.rt.key(KeyEvent { key, mods: Mods::default() });
        self.rt.frame(1.0 / 60.0);
        self.rt.frame(1.0 / 60.0);
    }

    /// Types, with `\n` for Enter and `\t` for Tab.
    fn write(&mut self, words: &str) {
        for c in words.chars() {
            self.press(match c {
                '\n' => Key::Enter,
                '\t' => Key::Tab,
                c => Key::Text(c.into()),
            });
        }
    }

    fn run(&mut self, c: Command) {
        self.rt.update(move |s, tx| s.run(c, tx));
        self.settle();
    }

    /// The entry as it's saved, once the autosave has had its turn.
    fn saved(&mut self) -> String {
        self.rt.update(|s, _| {
            s.save();
        });
        std::fs::read_to_string(self.folder.join(format!("{}.whorl", today()))).unwrap()
    }
}

#[test]
fn enter_in_a_table_starts_a_row_and_an_empty_row_ends_it() {
    let mut w = Window::new("enter", "Rows:\n\n| a | b |\n| - | - |\n");
    w.rt.update(|s, tx| {
        // The table is the second paragraph; the last is the empty one that carries on below it.
        let table = s.tree.paragraphs()[1];
        s.focus(table, Some(usize::MAX), tx);
    });
    w.settle();
    w.write("\n| c | d |\n\nAfter.");
    let saved = w.saved();
    assert_eq!(saved, "Rows:\n\n| a | b |\n| - | - |\n| c | d |\n\nAfter.\n");
}

#[test]
fn tab_moves_from_cell_to_cell() {
    let mut w = Window::new("tab", "| a | b |\n| - | - |\n");
    w.rt.update(|s, tx| {
        let first = s.tree.paragraphs()[0];
        s.focus(first, Some(0), tx);
    });
    w.settle();
    w.write("\tX\tY");
    assert_eq!(w.saved(), "| Xa | Yb |\n| - | - |\n");
}

#[test]
fn a_footnote_is_inserted_from_the_palette_with_its_note_at_the_foot() {
    let mut w = Window::new("footnote", "Some words.");
    w.rt.update(|s, tx| {
        let first = s.tree.paragraphs()[0];
        s.focus(first, Some(usize::MAX), tx);
    });
    w.settle();
    w.run(Command::Footnote);
    w.write("A note.");
    assert_eq!(w.saved(), "Some words.[^1]\n\n[^1]: A note.\n");
}

#[test]
fn a_table_is_inserted_from_the_palette_with_the_caret_in_its_first_cell() {
    let mut w = Window::new("table", "Some words.");
    w.run(Command::Table);
    w.write("Name");
    assert_eq!(w.saved(), "Some words.\n\n| Name |  |\n| --- | --- |\n|  |  |\n");
}

