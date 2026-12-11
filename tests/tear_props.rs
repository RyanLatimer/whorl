//! Tear property tests: rules that hold for every input to Whorl's pure code (reading and
//! writing pages, sync's paths, decisions and saved state, diffs, names, sealing, search,
//! stats). Oracles are the contracts in FORMAT.md / SYNC.md and the modules' own docs, never
//! a second implementation.
//!
//! Anything that depends on what happened before (sync between devices, a page edited step
//! by step) is a tear model test instead: examples/tear/, run by the `tear` CLI.
//!
//! A failure prints its minimal input and `PBT_REPLAY=tpbt1_… cargo test --test tear_props
//! <name>`; once it's fixed, pin that input with `.example(...)`. `PBT_PROFILE=nightly` runs
//! 1,000 cases per property, and `PBT_SEED` reruns one whole search.

use std::collections::HashSet;
use std::path::PathBuf;

use jiff::ToSpan;

use tear_pbt::prelude::*;

use rune::{Block, Mark, MarkRange, TextEdit};
use whorl::format::{TRUNK, highlight, is_id, new_id, parse, wiki_spans, wiki_titles, write_body};
use whorl::history::{Change, changes};
use whorl::journal::{safe, titled};
use whorl::search::{class, fold, folded_needle, occurrences, recency};
use whorl::seal::Lock;
use whorl::stats::{shade, thousands, weeks};
use whorl::sync::{Pull, Push, SyncState, WriteOp, chunk_ops, decide_pull, decide_push, encode_path, encode_segment, is_syncable};
use whorl::task;
use whorl::tree::Tree;

/// Words and the punctuation Whorl's writer has to escape, joined by single
/// spaces: the shape a person types into one paragraph.
fn typed_text() -> Gen<String> {
    let token = r#gen::one_of([
        r#gen::constant("word".to_string()),
        r#gen::constant("a".to_string()),
        r#gen::constant("x_y".to_string()),
        r#gen::constant("1".to_string()),
        r#gen::constant("*".to_string()),
        r#gen::constant("#".to_string()),
        r#gen::constant("-".to_string()),
        r#gen::constant("~".to_string()),
        r#gen::constant("`".to_string()),
        r#gen::constant("[".to_string()),
        r#gen::constant("]".to_string()),
        r#gen::constant("\\".to_string()),
        r#gen::constant("_".to_string()),
        r#gen::constant("<".to_string()),
        r#gen::constant(">".to_string()),
        r#gen::constant("2".to_string()),
        r#gen::constant("a*b".to_string()),
        r#gen::constant("it's".to_string()),
    ]);
    r#gen::vec(token, 0..=6).map(|words| words.join(" "))
}

/// Typed plain text survives being written as Markdown and read back: same
/// words, still one plain paragraph, no marks invented.
#[tear_pbt::test(runs = 300)]
fn typed_plain_text_round_trips() {
    property(typed_text(), |_cx, text| {
        let edit = TextEdit::new(&text).rich();
        let file = write_body(&edit);
        let back = parse(&file);
        prop_assert_eq!(back.len(), 1, "written file: {file:?}");
        prop_assert_eq!(&back[0].body.text, &text, "written file: {file:?}");
        prop_assert!(back[0].body.marks().is_empty(), "written file: {file:?}");
        if !text.is_empty() {
            prop_assert_eq!(back[0].body.blocks(), [Block::Paragraph], "written file: {file:?}");
        }
    })
    .check();
}

/// Reading never fails (format.rs): any text parses without panicking, the
/// trunk is first, and every other strand id is a valid, unique id.
#[tear_pbt::test(runs = 300, id = "reading_never_panics")]
fn reading_arbitrary_text_never_panics() {
    let source = r#gen::one_of([r#gen::string().max_len(64), messy_markdown()]);
    property(source, |_cx, source| {
        let strands = parse(&source);
        prop_assert!(!strands.is_empty());
        prop_assert_eq!(&strands[0].id, TRUNK);
        let mut seen = HashSet::new();
        for strand in &strands[1..] {
            prop_assert!(is_id(&strand.id), "bad strand id {:?} from {source:?}", strand.id);
            prop_assert!(seen.insert(strand.id.clone()), "duplicate strand id {:?} from {source:?}", strand.id);
        }
        for strand in &strands {
            let _ = write_body(&strand.body);
        }
    })
    .check();
}

/// `new_id` always lands on a free, valid id, even when everything it might
/// first try is taken.
#[tear_pbt::test(runs = 200)]
fn new_id_is_valid_and_untaken() {
    let pool: r#gen::Gen<Vec<String>> = r#gen::vec(
        r#gen::one_of([
            r#gen::constant("tangent".to_string()),
            r#gen::constant("tangent-2".to_string()),
            r#gen::constant("a".to_string()),
            r#gen::constant("a-2".to_string()),
            r#gen::constant("bread".to_string()),
            r#gen::constant("x".to_string()),
        ]),
        0..=3,
    );
    let words = r#gen::vec(
        r#gen::one_of([
            r#gen::constant("Bread".to_string()),
            r#gen::constant("a".to_string()),
            r#gen::constant("café".to_string()),
            r#gen::constant("".to_string()),
            r#gen::constant("!!!".to_string()),
        ]),
        0..=4,
    );
    property((words, pool), |_cx, (words, taken)| {
        let taken_set: HashSet<String> = taken.iter().cloned().collect();
        let id = new_id(&words.join(" "), |c| taken_set.contains(c));
        prop_assert!(is_id(&id), "id {id:?} from {words:?}");
        prop_assert!(!taken_set.contains(&id), "id {id:?} already taken, from {words:?}");
    })
    .check();
}

/// One clean path part: no slash, no leading dot, short.
fn clean_part() -> Gen<String> {
    r#gen::vec(r#gen::constant_from(['a', 'b', 'c', '1', '-', '_', ' ']), 1..=6)
        .map(|chars| chars.into_iter().collect::<String>())
}

fn clean_path(extra_last: Gen<String>) -> Gen<String> {
    let tail = r#gen::vec(clean_part(), 0..=2);
    r#gen::tuple((tail, extra_last)).map(|(dirs, last)| {
        let mut parts = dirs;
        parts.push(last);
        parts.join("/")
    })
}

/// Paths SYNC.md says sync do: `.whorl-lock`, a clean `*.whorl`, anything
/// clean under `Attachments/`, and a `.folder` marker under clean folders.
#[tear_pbt::test(runs = 200)]
fn syncable_constructs_sync() {
    let whorl = clean_path(clean_part().map(|p| format!("{p}.whorl")));
    let attachment = clean_path(clean_part()).map(|p| format!("Attachments/{p}"));
    let marker = r#gen::vec(clean_part(), 1..=2).map(|dirs| format!("{}/.folder", dirs.join("/")));
    let lock = r#gen::constant(".whorl-lock".to_string());
    property(r#gen::one_of([whorl, attachment, marker, lock]), |_cx, path| {
        prop_assert!(is_syncable(&path), "{path:?} should sync");
    })
    .check();
}

fn path_token() -> Gen<String> {
    r#gen::one_of([
        r#gen::constant("Notes".to_string()),
        r#gen::constant("Attachments".to_string()),
        r#gen::constant("a.whorl".to_string()),
        r#gen::constant(".folder".to_string()),
        r#gen::constant(".hidden".to_string()),
        r#gen::constant("..".to_string()),
        r#gen::constant("".to_string()),
        r#gen::constant("x.part".to_string()),
        r#gen::constant("x.tmp".to_string()),
        r#gen::constant("a\\b".to_string()),
        r#gen::constant("long name".to_string()),
        r#gen::constant("a".repeat(300)),
    ])
}

/// Whatever syncs obeys SYNC.md's exclusions, stated as invariants over the
/// parts rather than as a second implementation.
#[tear_pbt::test(runs = 300, id = "syncable_invariants")]
fn syncable_paths_obey_the_rules() {
    let path = r#gen::vec(path_token(), 1..=4).map(|parts| parts.join("/"));
    property(path, |cx, path| {
        if !is_syncable(&path) {
            cx.collect("not syncing");
            return;
        }
        cx.collect("syncing");
        prop_assert!(!path.contains('\\') && !path.contains('\0'), "{path:?}");
        prop_assert!(!path.ends_with(".part") && !path.ends_with(".tmp"), "{path:?}");
        if path == ".whorl-lock" {
            return;
        }
        let parts: Vec<&str> = path.split('/').collect();
        let (folders, name) = parts.split_at(parts.len() - 1);
        for part in folders {
            prop_assert!(!part.is_empty() && !part.starts_with('.') && part.len() <= 255, "{path:?}");
        }
        prop_assert!(!name[0].is_empty() && name[0].len() <= 255, "{path:?}");
        prop_assert!(
            !name[0].starts_with('.') || name[0] == ".folder",
            "{path:?} last part {name:?}"
        );
        if name[0] == ".folder" {
            prop_assert!(!folders.is_empty(), "{path:?}");
        }
        prop_assert!(
            parts[0] == "Attachments" && parts.len() > 1 || name[0].ends_with(".whorl") || name[0] == ".folder",
            "{path:?} is none of the syncing kinds"
        );
    })
    .check();
}

/// Batched writes: the chunks partition the ops in order, and each chunk is
/// within the byte limit unless it is a single oversized op on its own.
#[tear_pbt::test(runs = 200)]
fn chunk_ops_partitions_within_the_limit() {
    let op = r#gen::vec(r#gen::usize_range(0..=30), 0..=6).map(|sizes| {
        sizes
            .into_iter()
            .enumerate()
            .map(|(i, size)| WriteOp { path: format!("f{i}"), base: None, bytes: Some(vec![0u8; size]) })
            .collect::<Vec<_>>()
    });
    let limit = r#gen::usize_range(0..=40usize);
    property((op, limit), |_cx, (ops, limit)| {
        let chunks = chunk_ops(&ops, limit);
        let flat: Vec<&WriteOp> = chunks.iter().flat_map(|c| c.iter()).collect();
        prop_assert_eq!(flat.len(), ops.len());
        for (got, want) in flat.iter().zip(&ops) {
            prop_assert_eq!(got.path, want.path);
        }
        for chunk in &chunks {
            prop_assert!(!chunk.is_empty());
            let total: usize = chunk.iter().map(|o| o.bytes.as_ref().map_or(0, Vec::len)).sum();
            prop_assert!(total <= limit || chunk.len() == 1, "chunk of {total} over limit {limit}");
        }
    })
    .check();
}

/// The pull/push decisions of SYNC.md, over a two-hash world.
#[tear_pbt::test(runs = 200)]
fn pull_and_push_decisions_follow_sync_md() {
    let hash = r#gen::one_of([
        r#gen::constant(None),
        r#gen::constant(Some("a".to_string())),
        r#gen::constant(Some("b".to_string())),
    ]);
    let triple = r#gen::tuple((hash.clone(), hash.clone(), hash));
    property(triple, |_cx, (local, base, remote)| {
        let want = if local == remote {
            Pull::Already
        } else if local == base {
            Pull::Apply
        } else {
            Pull::Conflict
        };
        prop_assert_eq!(decide_pull(local.as_deref(), base.as_deref(), remote.as_deref()), want);
        let want_push = if local == base {
            None
        } else if local.is_some() {
            Some(Push::Put)
        } else {
            Some(Push::Delete)
        };
        prop_assert_eq!(decide_push(local.as_deref(), base.as_deref()), want_push);
    })
    .check();
}

fn line_pool() -> Gen<String> {
    r#gen::one_of([
        r#gen::constant("a".to_string()),
        r#gen::constant("b".to_string()),
        r#gen::constant("c".to_string()),
        r#gen::constant("".to_string()),
    ])
}

fn text_of(lines: Vec<String>) -> String {
    let mut text = lines.join("\n");
    if !lines.is_empty() {
        text.push('\n');
    }
    text
}

/// A diff reconstructs both sides: Same+Removed is `now`, Same+Added is the
/// version, in order — whatever alignment it picks.
#[tear_pbt::test(runs = 300, id = "diff_reconstructs")]
fn diff_reconstructs_both_sides() {
    let pair = r#gen::tuple((
        r#gen::vec(line_pool(), 0..=8).map(text_of),
        r#gen::vec(line_pool(), 0..=8).map(text_of),
    ));
    property(pair, |_cx, (now, version)| {
        let diff = changes(&now, &version);
        let from_now: Vec<String> = diff
            .iter()
            .filter_map(|c| match c {
                Change::Same(s) | Change::Removed(s) => Some(s.clone()),
                Change::Added(_) => None,
            })
            .collect();
        let from_version: Vec<String> = diff
            .iter()
            .filter_map(|c| match c {
                Change::Same(s) | Change::Added(s) => Some(s.clone()),
                Change::Removed(_) => None,
            })
            .collect();
        let want_now: Vec<String> = now.lines().map(str::to_string).collect();
        let want_version: Vec<String> = version.lines().map(str::to_string).collect();
        prop_assert_eq!(from_now, want_now, "now={now:?} version={version:?}");
        prop_assert_eq!(from_version, want_version, "now={now:?} version={version:?}");
    })
    .check();
}

/// Identical sides diff as all-Same, line for line.
#[tear_pbt::test(runs = 100)]
fn diff_of_a_text_with_itself_is_all_same() {
    property(r#gen::vec(line_pool(), 0..=8).map(text_of), |_cx, text| {
        let diff = changes(&text, &text);
        prop_assert!(diff.iter().all(|c| matches!(c, Change::Same(_))));
        prop_assert_eq!(diff.len(), text.lines().count());
    })
    .check();
}

/// Checkbox pills: an id says its ticked state, `next` steps past every id
/// in use, and a box written out splits back off the words after it.
#[tear_pbt::test(runs = 200)]
fn task_pills_round_trip() {
    let args = r#gen::tuple((
        r#gen::bool(),
        r#gen::usize_range(0..=20usize),
        r#gen::one_of([r#gen::constant("".to_string()), r#gen::constant(" milk".to_string())]),
    ));
    property(args, |_cx, (done, n, rest)| {
        prop_assert_eq!(task::done(&task::id(done, n)), Some(done));
        prop_assert_eq!(task::next([task::id(done, n).as_str()].into_iter()), n + 1);
        let md = format!("{}{}", task::text(done), rest);
        prop_assert_eq!(task::split(&md).map(|(d, r)| (d, r.to_string())), Some((done, rest)));
    })
    .check();
}

/// Wikilink spans are in order, never overlap, and each is a well-formed
/// `[[title]]`; every reported title is words that appear in the text.
#[tear_pbt::test(runs = 300, id = "wiki_spans_well_formed")]
fn wiki_spans_are_well_formed() {
    let token = r#gen::one_of([
        r#gen::constant("[[".to_string()),
        r#gen::constant("]]".to_string()),
        r#gen::constant("a".to_string()),
        r#gen::constant("[".to_string()),
        r#gen::constant("]".to_string()),
        r#gen::constant(" ".to_string()),
        r#gen::constant("[[Bread]]".to_string()),
        r#gen::constant("\n".to_string()),
    ]);
    property(r#gen::vec(token, 0..=8).map(|ts| ts.concat()), |_cx, text| {
        let spans = wiki_spans(&text);
        let mut at = 0;
        for span in &spans {
            prop_assert!(span.start >= at && span.start < span.end && span.end <= text.len(), "{text:?}");
            let inside = &text[span.clone()];
            prop_assert!(inside.starts_with("[[") && inside.ends_with("]]"), "{text:?} span {inside:?}");
            let title = &inside[2..inside.len() - 2];
            prop_assert!(!title.trim().is_empty() && !title.contains(['[', ']', '\n']), "{text:?} span {inside:?}");
            at = span.end;
        }
        for title in wiki_titles(&text) {
            prop_assert!(text.contains(title), "{text:?} title {title:?}");
            prop_assert!(!title.is_empty());
        }
    })
    .check();
}

// ---- whole files, paths, names, sealing ----

fn doc_line() -> Gen<String> {
    r#gen::one_of([
        r#gen::constant("Plain words here.".to_string()),
        r#gen::constant("# Head".to_string()),
        r#gen::constant("## Sub head".to_string()),
        r#gen::constant("- a thought".to_string()),
        r#gen::constant("* a bullet".to_string()),
        r#gen::constant("1. numbered".to_string()),
        r#gen::constant("12. numbered again".to_string()),
        r#gen::constant("  - nested thought".to_string()),
        r#gen::constant("    indented words".to_string()),
        r#gen::constant("> quoted words".to_string()),
        r#gen::constant("```".to_string()),
        r#gen::constant("code with `tick`".to_string()),
        r#gen::constant("---".to_string()),
        r#gen::constant("\\".to_string()),
        r#gen::constant("broken line\\".to_string()),
        r#gen::constant("| a | b |".to_string()),
        r#gen::constant("| --- | :-: |".to_string()),
        r#gen::constant("| 1 | 2 |".to_string()),
        r#gen::constant("![alt text](Attachments/x.png)".to_string()),
        r#gen::constant("Maths $x+1$ and $$y$$ done.".to_string()),
        r#gen::constant("Prices $5 and $6 stay.".to_string()),
        r#gen::constant("A claim.[^1]".to_string()),
        r#gen::constant("[^1]: The note.".to_string()),
        r#gen::constant("~~ strand-one: A Title".to_string()),
        r#gen::constant("**bold** and *italic* `code` [web](https://example.com)".to_string()),
        r#gen::constant("[[Bread]] linked.".to_string()),
        r#gen::constant("- [ ] open task".to_string()),
        r#gen::constant("- [x] done task".to_string()),
        r#gen::constant("Came from [[2026-12-07]].".to_string()),
        r#gen::constant("".to_string()),
    ])
}

/// Writing is a fixed point: a page written out, read back and written again
/// says the same thing, or reader and writer disagree.
#[tear_pbt::test(runs = 300, id = "writing_twice_is_stable")]
fn writing_a_page_twice_is_stable() {
    property(r#gen::vec(doc_line(), 0..=10), |_cx, lines| {
        let mut source = lines.join("\n");
        if !lines.is_empty() {
            source.push('\n');
        }
        let read = Tree::parse(&source);
        let once = read.source();
        let again = Tree::parse(&once);
        let twice = again.source();
        prop_assert_eq!(&twice, &once, "source was {source:?}");
        // And the first write keeps the page it read: the same blocks, depths and words,
        // strands files included. A strands file is reshaped as it's read (titles glued
        // on), but what that first read makes is what the next read must give back.
        prop_assert_eq!(page_shape(&again), page_shape(&read), "source was {source:?}, written {once:?}");
    })
    // A strand whose body starts with a fence: gluing its title onto the code
    // used to escape a wikilink in it on the first write only.
    .example(vec![
        "~~ strand-one: A Title".to_string(),
        "```".to_string(),
        "[[Bread]] linked.".to_string(),
    ])
    // A strand whose first line is a task: gluing its title before the box with ". "
    // used to write the box as a literal `\[ \]` and lose the task on the next read.
    .example(vec!["~~ strand-one: A Title".to_string(), "- [ ] open task".to_string()])
    .example(vec!["~~ strand-one: A Title".to_string(), "- [x] done task".to_string()])
    // A picture after a lone `\` line in a strand: read inline it was the words `!alt text`
    // with a link, and only a picture after a save and reopen.
    .example(vec![
        "~~ strand-one: A Title".to_string(),
        "\\".to_string(),
        "![alt text](Attachments/x.png)".to_string(),
    ])
    // The same picture on a broken line, then a lone `\` line of its own before more words:
    // the picture is written with the break on its own line, and must read back as it was.
    .example(vec![
        "\\".to_string(),
        "![alt text](Attachments/x.png)".to_string(),
        "\\".to_string(),
        "Plain words here.".to_string(),
    ])
    // A table followed by an unclosed empty fence: the empty fence shared the table's block on
    // the first read, so the first save wrote it out, and the blank line before it then made it
    // a blank block of its own, which the next save dropped. An empty fence is dropped at once.
    .example(vec!["| a | b |".to_string(), "| --- | :-: |".to_string(), "```".to_string()])
    .check();
}

/// Every block of a page that has words or something under it, in reading order: its depth
/// and its words (give or take spaces at the edges, which Markdown can't hold).
fn page_shape(tree: &Tree) -> Vec<(usize, String)> {
    tree.order()
        .into_iter()
        .filter(|&id| !tree[id].is_blank() || !tree.under(id).iter().all(|&k| tree[k].is_blank()))
        .map(|id| (tree.depth(id), tree[id].body.text.trim().to_owned()))
        .collect()
}

/// Markdown as a file edited outside Whorl might hold it: real lines with stray characters
/// and arbitrary text between them.
fn messy_markdown() -> Gen<String> {
    let line = r#gen::frequency([(4, doc_line()), (1, r#gen::string().max_len(12))]);
    r#gen::vec(line, 0..=10).map(|lines| lines.join("\n"))
}

/// Text that is hard to keep on one line of a file: tabs, line breaks, backslashes.
fn awkward_text() -> Gen<String> {
    let awkward = r#gen::string_of(r#gen::constant_from(['\t', '\n', '\r', '\\', 't', 'n', 'a', ' ', '/', 'é']), 0..=8);
    r#gen::one_of([awkward, r#gen::string().max_len(12)])
}

/// `.whorl-sync` reads back as the state that was saved, whatever its fields hold: a path
/// can hold tabs and line breaks, and a server, vault or device name can hold anything
/// (SyncState::save escapes them, a `v\t2` file unescapes them).
#[tear_pbt::test(runs = 200, id = "sync_state_round_trips")]
fn sync_state_round_trips() {
    let dir = std::env::temp_dir().join(format!("whorl-tear-state-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    let named = || awkward_text().map(|t| format!("x{t}"));
    let hex = r#gen::string_of(r#gen::constant_from(['0', '9', 'a', 'f']), 1..=8);
    let state = r#gen::tuple((
        r#gen::tuple((awkward_text(), named(), named(), awkward_text())),
        r#gen::u64_range(0..=u64::MAX),
        r#gen::option(r#gen::i64_range(i64::MIN..=i64::MAX)),
        r#gen::vec(r#gen::tuple((awkward_text(), hex)), 0..=4),
    ));
    property(state, |_cx, ((server, vault, device, etag), rev, last, base)| {
        let state = SyncState { server, vault, device, rev, etag, chain: String::new(), pushed_rev: 0, pushed_chain: String::new(), base: base.into_iter().collect(), last };
        prop_assert!(state.save(&dir).is_ok());
        let back = SyncState::load(&dir);
        prop_assert_eq!(back, state);
    })
    .check();
    let _ = std::fs::remove_dir_all(&dir);
}

fn pct_decode(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// Percent-encoding is reversible: decoding an encoded segment (or each
/// segment of an encoded path) gives back exactly the bytes that went in,
/// and the slashes between parts survive.
#[tear_pbt::test(runs = 200)]
fn percent_encoding_round_trips() {
    // A part of a path has no `/` in it: that's what splits the parts.
    let part = r#gen::string().max_len(16).map(|p| p.replace('/', ""));
    let path = r#gen::vec(part, 1..=4);
    property(path, |_cx, parts| {
        for part in &parts {
            prop_assert_eq!(pct_decode(&encode_segment(part)), part.as_bytes().to_vec(), "part {part:?}");
        }
        let joined = parts.join("/");
        let encoded = encode_path(&joined);
        prop_assert_eq!(encoded.matches('/').count(), joined.matches('/').count(), "{joined:?}");
        let back: Vec<Vec<u8>> = encoded.split('/').map(pct_decode).collect();
        let want: Vec<Vec<u8>> = parts.iter().map(|p| p.as_bytes().to_vec()).collect();
        prop_assert_eq!(back, want, "{joined:?}");
    })
    .check();
}

/// A file name made from a title is safe on every system, short, and making
/// a name from it again changes nothing.
#[tear_pbt::test(runs = 300, id = "safe_names")]
fn safe_names_are_safe_and_stable() {
    property(r#gen::string().max_len(80), |_cx, title| {
        let name = safe(&title);
        prop_assert!(!name.is_empty(), "{title:?}");
        prop_assert!(name.chars().count() <= 60, "{title:?} -> {name:?}");
        prop_assert!(
            name.chars().all(|c| !c.is_control() && !"\\/\\\\:*?\"<>|".contains(c)),
            "{title:?} -> {name:?}"
        );
        prop_assert!(!name.starts_with(['.', ' ']) && !name.ends_with(['.', ' ']), "{title:?} -> {name:?}");
        let head = name.split('.').next().unwrap_or_default().to_lowercase();
        let device = matches!(head.as_str(), "con" | "prn" | "aux" | "nul")
            || (1..=9).any(|n| head == format!("com{n}") || head == format!("lpt{n}"));
        prop_assert!(!device, "{title:?} -> {name:?}");
        prop_assert_eq!(safe(&name), name, "{title:?}");
    })
    .check();
}

/// A leading `# ` heading is the title and the rest is the body; without
/// one, the file's name is the title and the whole source is the body.
#[tear_pbt::test(runs = 200, id = "titled_pages")]
fn titled_pages() {
    let word = || {
        r#gen::one_of([
            r#gen::constant("Bread".to_string()),
            r#gen::constant("warm loaf".to_string()),
            r#gen::constant("café".to_string()),
            r#gen::constant("x".to_string()),
        ])
    };
    let args = r#gen::tuple((
        word(),
        r#gen::vec(word(), 0..=3),
        r#gen::one_of([
            r#gen::constant("Bread".to_string()),
            r#gen::constant("Untitled".to_string()),
            r#gen::constant("Untitled 3".to_string()),
        ]),
    ));
    property(args, |_cx, (title, body_words, stem)| {
        let path = PathBuf::from(format!("Notes/{stem}.whorl"));
        let headed = format!("# {title}\n{}", body_words.join(" "));
        let (got_title, got_body) = titled(&headed, &path);
        prop_assert_eq!(got_title, title.trim());
        prop_assert_eq!(got_body, body_words.join(" "));
        let plain = body_words.join(" ");
        let (got_title, got_body) = titled(&plain, &path);
        prop_assert_eq!(got_body, plain);
        prop_assert!(got_title == stem || got_title.is_empty(), "{stem:?} -> {got_title:?}");
        prop_assert!(!got_title.contains('\n'));
    })
    .check();
}

/// Sealing: a page opens with its key, a lock file reads back and opens
/// with the passphrase (composed or decomposed — NFC, FORMAT.md), the
/// wrong passphrase and any single changed byte open nothing.
#[tear_pbt::test(runs = 6, id = "sealing_round_trip")]
fn sealing_round_trips_and_tampering_fails() {
    let args = r#gen::tuple((
        r#gen::string().max_len(40),
        r#gen::usize_range(0..=40usize),
        r#gen::bool(),
    ));
    property(args, |_cx, (text, at, use_lock_bytes)| {
        let composed = "caf\u{e9} passphrase";
        let (lock, key) = Lock::new(composed);
        let sealed = key.seal(&text);
        prop_assert_eq!(key.open(&sealed).as_deref(), Some(text.as_str()));
        prop_assert!(lock.unlock("cafe\u{301} passphrase").is_some(), "NFC passphrase should open");
        prop_assert!(lock.unlock("wrong passphrase").is_none());
        let lock = if use_lock_bytes {
            match Lock::from_bytes(&lock.to_bytes()) {
                Some(again) => again,
                None => {
                    prop_assert!(false, "lock bytes did not read back");
                    return;
                }
            }
        } else {
            lock
        };
        prop_assert!(lock.unlock(composed).is_some());
        if !sealed.is_empty() {
            let mut tampered = sealed.clone();
            let i = at % tampered.len();
            tampered[i] ^= 1;
            prop_assert_eq!(key.open(&tampered), None, "byte {i} changed");
        }
    })
    .check();
}

// ---- marked-up text, search, stats ----

fn mark_kind() -> Gen<Mark> {
    r#gen::one_of([
        r#gen::constant(Mark::Bold),
        r#gen::constant(Mark::Italic),
        r#gen::constant(Mark::Strike),
        r#gen::constant(Mark::Code),
        r#gen::constant(Mark::Underline),
        r#gen::constant(Mark::Link("https://example.com/x".to_string())),
        r#gen::constant(Mark::Link("~strand".to_string())),
        r#gen::constant(Mark::Link("strand~".to_string())),
        r#gen::constant(highlight()),
    ])
}

/// Words with formatting over them — overlapping marks, marks at the edges
/// of words and across spaces — keep every word through being written as
/// Markdown and read back, and the writing is then stable.
/// (A mark may lose its grip on a space at its edge; the words may not change.)
#[tear_pbt::test(runs = 300, id = "marked_text_round_trips")]
fn marked_text_keeps_its_words() {
    let token = r#gen::one_of([
        r#gen::constant("word".to_string()),
        r#gen::constant("a".to_string()),
        r#gen::constant("bb".to_string()),
        r#gen::constant("x_y".to_string()),
        r#gen::constant("café".to_string()),
        r#gen::constant("it's".to_string()),
    ]);
    let spec = r#gen::tuple((
        r#gen::vec(token, 1..=5),
        r#gen::vec(
            r#gen::tuple((
                r#gen::usize_range(0..=4usize),
                r#gen::usize_range(0..=4usize),
                r#gen::bool(),
                r#gen::bool(),
                mark_kind(),
            )),
            0..=3,
        ),
    ));
    property(spec, |_cx, (tokens, specs)| {
        let text = tokens.join(" ");
        let mut starts = vec![];
        let mut at = 0;
        for token in &tokens {
            starts.push(at);
            at += token.len() + 1;
        }
        starts.push(text.len());
        let mut marks = vec![];
        for (a, b, shrink_a, shrink_b, kind) in specs {
            let last = starts.len() - 1;
            let (mut lo, mut hi) = (starts[a.min(last)], starts[b.min(last)]);
            if lo > hi {
                std::mem::swap(&mut lo, &mut hi);
            }
            if shrink_a && lo < text.len() && text.is_char_boundary(lo + 1) {
                lo += 1;
            }
            if shrink_b && hi > lo && text.is_char_boundary(hi - 1) {
                hi -= 1;
            }
            if lo < hi {
                marks.push(MarkRange::new(lo..hi, kind));
            }
        }
        if text.is_empty() {
            return;
        }
        let edit = TextEdit::from_parts(text.clone(), marks, vec![Block::Paragraph]);
        let written = write_body(&edit);
        let back = parse(&written);
        prop_assert_eq!(back.len(), 1, "written: {written:?}");
        prop_assert_eq!(back[0].body.text, text, "written: {written:?}");
        prop_assert_eq!(write_body(&back[0].body), written, "written: {written:?}");
    })
    // Highlight over `ord ` inside bold over `ord word`: the two used to share
    // a rank, so the nesting flipped between writes.
    .example((
        vec!["word".to_string(), "word".to_string()],
        vec![(0, 1, true, false, highlight()), (0, 2, true, false, Mark::Bold)],
    ))
    .check();
}

/// Every reported occurrence is a real one: in bounds, on character
/// boundaries, in order, not overlapping, and folding to the folded needle.
#[tear_pbt::test(runs = 300, id = "occurrences_are_real")]
fn occurrences_are_real() {
    let args = r#gen::tuple((
        r#gen::vec(
            r#gen::one_of([
                r#gen::constant("a".to_string()),
                r#gen::constant("b".to_string()),
                r#gen::constant("é".to_string()),
                r#gen::constant("e\u{301}".to_string()),
                r#gen::constant(" ".to_string()),
                r#gen::constant("ß".to_string()),
                r#gen::constant("Word".to_string()),
            ]),
            0..=12,
        ),
        r#gen::vec(
            r#gen::one_of([
                r#gen::constant("a".to_string()),
                r#gen::constant("b".to_string()),
                r#gen::constant("é".to_string()),
                r#gen::constant("e".to_string()),
            ]),
            0..=3,
        ),
    ));
    property(args, |_cx, (text_parts, needle_parts)| {
        let text: String = text_parts.concat();
        let typed: String = needle_parts.concat();
        let want_fold: String = folded_needle(&typed).into_iter().collect();
        let spans = occurrences(&typed, &text);
        let mut at = 0;
        for span in &spans {
            prop_assert!(span.start >= at && span.start < span.end && span.end <= text.len(), "{text:?} / {typed:?}");
            prop_assert!(text.is_char_boundary(span.start) && text.is_char_boundary(span.end), "{text:?} / {typed:?}");
            prop_assert_eq!(fold(&text[span.clone()]), want_fold, "{text:?} / {typed:?}");
            at = span.end;
        }
        if !typed.is_empty() && !want_fold.is_empty() && text.contains(&typed) {
            prop_assert!(!spans.is_empty(), "{text:?} should contain {typed:?}");
        }
    })
    .check();
}

/// Folding is idempotent, match classes rise with quality, and recency
/// lifts newer matches more.
#[tear_pbt::test(runs = 200, id = "fold_and_order")]
fn fold_classes_and_recency() {
    let args = r#gen::tuple((
        r#gen::string().max_len(40),
        r#gen::tuple((r#gen::f32_range(-1.0..=2.0f32), r#gen::f32_range(-1.0..=2.0f32))),
        r#gen::tuple((r#gen::f32_range(0.0..=1000.0f32), r#gen::f32_range(0.0..=100.0f32))),
    ));
    property(args, |_cx, (text, (q1, q2), (days, more))| {
        prop_assert_eq!(fold(&fold(&text)), fold(&text), "{text:?}");
        let (lo, hi) = if q1 <= q2 { (q1, q2) } else { (q2, q1) };
        prop_assert!(class(lo) <= class(hi) && class(hi) <= 3);
        let (near, far) = (recency(days), recency(days + more));
        prop_assert!((1.0..=2.0).contains(&near) && (1.0..=2.0).contains(&far));
        prop_assert!(near >= far);
        prop_assert_eq!(recency(0.0), 2.0);
    })
    .check();
}

/// Numbers grouped by thousands read back to the same number, shades only
/// deepen with more words, and a year's weeks are whole Monday-first weeks
/// covering the year exactly once.
#[tear_pbt::test(runs = 200, id = "stats_shapes")]
fn stats_shapes() {
    let args = r#gen::tuple((
        r#gen::u64_range(0..=u64::MAX),
        r#gen::tuple((r#gen::usize_range(0..=2000usize), r#gen::usize_range(0..=2000usize))),
        r#gen::i32_range(1900..=2100i32),
    ));
    property(args, |_cx, (n, (a, b), year)| {
        let shown = thousands(n as usize);
        let back: u64 = shown.replace(',', "").parse().unwrap_or(u64::MAX);
        prop_assert_eq!(back, n, "{shown:?}");
        let groups: Vec<&str> = shown.split(',').collect();
        prop_assert!(groups.iter().skip(1).all(|g| g.len() == 3), "{shown:?}");
        prop_assert!(!shown.starts_with(','), "{shown:?}");
        let (lo, hi) = (a.min(b), a.max(b));
        prop_assert!(shade(Some(lo)) <= shade(Some(hi)) && shade(Some(hi)) <= 4);
        prop_assert_eq!(shade(None), 0);
        prop_assert_eq!(shade(Some(0)), 1);

        let year = year as i16;
        let weeks = weeks(year);
        prop_assert!(!weeks.is_empty(), "year {year}");
        let jan1 = jiff::civil::Date::new(year, 1, 1).expect("a year");
        let dec31 = jiff::civil::Date::new(year, 12, 31).expect("a year");
        let mut days = std::collections::BTreeSet::new();
        let mut prev_monday: Option<jiff::civil::Date> = None;
        for week in &weeks {
            prop_assert_eq!(week[0].weekday().to_monday_zero_offset(), 0, "year {year}");
            for pair in week.windows(2) {
                prop_assert_eq!(pair[0].tomorrow().ok(), Some(pair[1]), "year {year}");
            }
            if let Some(prev) = prev_monday {
                prop_assert_eq!(prev.checked_add(7i64.days()).ok(), Some(week[0]), "year {year}");
            }
            prev_monday = Some(week[0]);
            for day in week {
                prop_assert!(days.insert(*day), "year {year} day {day} twice");
            }
        }
        prop_assert!(days.contains(&jan1) && days.contains(&dec31), "year {year}");
        let want = jan1.until(dec31).map_or(0, |s| s.get_days()) as i64 + 1;
        let in_year = days.iter().filter(|d| d.year() == year).count() as i64;
        prop_assert_eq!(in_year, want, "year {year}");
    })
    .check();
}
