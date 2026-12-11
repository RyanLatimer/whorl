//! Tear model test for a page being edited: a real `Tree` taken through what the editor does
//! to it (typing, new blocks, indent, outdent, moving, splitting, joining, removing), with
//! the page saved and read back after every step.
//!
//! What must hold (facts the real code shows):
//! - `reload-same-page`: reading the saved file gives back the same blocks, at the same
//!   depths, with the same words, in the same order (what's dropped is only blank blocks
//!   with nothing under them, as `Tree::source` says).
//! - `save-stable`: saving what was read back writes the same file.
//! - `tree-shape`: every block is its parent's child exactly once, in reading order once.
//! - `links-match-words`: a block's link marks say what its `[[…]]` words are — Enter inside
//!   a wikilink, or Backspace joining its halves, re-marks them, or the file changes again
//!   on the next save as the brackets come to be escaped.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World, g};

use rune::TextEdit;
use whorl::format;
use whorl::tree::{Id, ROOT, Tree, blank};

/// What people type into a block: words, and what Markdown would read as something else
/// if the writer didn't escape it, at the start of a block where it matters most.
const WORDS: [&str; 18] = [
    "Bread", "rye", "it's", "- not a list", "+ nor this", "# not a heading", "1. not numbered", "> not quoted", "```", "~~ old strand", "*a*", "[[Bread]]", "x_y", "\\", "end\\", "| a | b |",
    "$5", "---",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Edit {
    /// The block at `at` (in reading order) now says `words` joined by spaces.
    Type { at: usize, words: Vec<usize> },
    /// A new blank block after `at`, or (`under`) as the last thing `at` led to.
    Add { at: usize, under: bool },
    Indent { at: usize },
    Outdent { at: usize },
    Nudge { at: usize, down: bool },
    /// Breaks the block at `at` at byte `cut` of its words (moved to a character boundary).
    Split { at: usize, cut: usize },
    Join { at: usize },
    Remove { at: usize },
}

pub struct Page {
    tree: Tree,
}

fn pick(tree: &Tree, at: usize) -> Id {
    let order = tree.order();
    order[at % order.len()]
}

/// Every block that's written out, in reading order, with its depth and words.
fn shape(tree: &Tree) -> Vec<(usize, String)> {
    let order = tree.order();
    let kept: std::collections::HashSet<Id> = {
        let mut kept = std::collections::HashSet::new();
        for &id in order.iter().rev() {
            if !tree[id].is_blank() || tree[id].kids.iter().any(|k| kept.contains(k)) {
                kept.insert(id);
            }
        }
        kept
    };
    // A block's words, give or take spaces at its edges, which Markdown can't hold.
    order.into_iter().filter(|id| kept.contains(id)).map(|id| (tree.depth(id), tree[id].body.text.trim().to_owned())).collect()
}

/// Whether every block's link marks say what its `[[…]]` words are: re-marking a copy of
/// each block changes no marks.
fn links_match_words(tree: &Tree) -> bool {
    tree.order().into_iter().all(|id| {
        let mut fixed = tree[id].body.clone();
        format::link_wikis(&mut fixed);
        fixed.marks() == tree[id].body.marks()
    })
}

pub struct PageHost;

impl Host for PageHost {
    type App = Page;
    type Action = Edit;
    type Reply = String;
    type Snap = Vec<(usize, String)>;

    fn open(&self, _ctx: &HostCtx) -> Result<Page, Failure> {
        Ok(Page { tree: Tree::default() })
    }

    fn act(&self, page: &mut Page, edit: Edit, _ctx: &HostCtx) -> Result<String, Failure> {
        let t = &mut page.tree;
        match edit {
            Edit::Type { at, words } => {
                let id = pick(t, at);
                let text = words.iter().map(|&w| WORDS[w % WORDS.len()]).collect::<Vec<_>>().join(" ");
                // As the editor's `typed` does after letters go in: wikilinks marked, and a
                // paragraph with line breaks settled into one block per line.
                if let Some(body) = t.body(id) {
                    *body = TextEdit::new(text).rich().allow_color(true);
                    format::link_wikis(body);
                }
                t.settle(id);
            }
            Edit::Add { at, under } => {
                let id = pick(t, at);
                if under {
                    t.add(id, usize::MAX, blank());
                } else {
                    let (parent, place) = (t[id].parent, t.place(id) + 1);
                    t.add(parent, place, blank());
                }
            }
            Edit::Indent { at } => drop(t.indent(pick(t, at))),
            Edit::Outdent { at } => drop(t.outdent(pick(t, at))),
            Edit::Nudge { at, down } => drop(t.nudge(pick(t, at), down)),
            Edit::Split { at, cut } => {
                let id = pick(t, at);
                let text = &t[id].body.text;
                let mut cut = cut.min(text.len());
                while !text.is_char_boundary(cut) {
                    cut -= 1;
                }
                if let Some(body) = t.body(id) {
                    body.set_caret(cut);
                }
                t.split(id);
            }
            Edit::Join { at } => drop(t.join(pick(t, at))),
            Edit::Remove { at } => t.remove(pick(t, at)),
        }
        Ok(t.source())
    }

    fn observe(&self, page: &Page, _ctx: &HostCtx) -> Option<Vec<(usize, String)>> {
        Some(shape(&page.tree))
    }
}

pub struct PageTest;

impl Test for PageTest {
    type State = ();
    type Action = Edit;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "page".into(),
            description: Some("A page edited block by block and saved after every step reads back as the same page".into()),
            max_steps: Some(20),
            bug: None,
            services: None,
            hosts: vec!["page".into()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("page", PageHost)
    }

    fn state(&self) {}

    fn choices(&self, _w: &World<'_, ()>) -> Vec<Choice<Edit>> {
        let at = || g::int(0, 7);
        let op = |name: &str| g::constant(name.to_owned());
        vec![
            Choice::generated("type", g::object([("op", op("type")), ("at", at()), ("words", g::array(g::int(0, WORDS.len() as i64 - 1)).min_len(1).max_len(4))])).weight(5),
            Choice::generated("add", g::object([("op", op("add")), ("at", at()), ("under", g::boolean())])).weight(4),
            Choice::generated("indent", g::object([("op", op("indent")), ("at", at())])).weight(2),
            Choice::generated("outdent", g::object([("op", op("outdent")), ("at", at())])).weight(2),
            Choice::generated("nudge", g::object([("op", op("nudge")), ("at", at()), ("down", g::boolean())])),
            Choice::generated("split", g::object([("op", op("split")), ("at", at()), ("cut", g::int(0, 30))])),
            Choice::generated("join", g::object([("op", op("join")), ("at", at())])),
            Choice::generated("remove", g::object([("op", op("remove")), ("at", at())])),
        ]
    }

    fn act(&self, w: &mut World<'_, ()>, edit: Edit) -> Result<(), Failure> {
        w.send("page", edit);
        Ok(())
    }

    fn reply(&self, _w: &mut World<'_, ()>, _sent: &tear_host::Sent, _reply: Value) -> Result<(), Failure> {
        Ok(())
    }

    fn check(&self, w: &World<'_, ()>) -> Result<(), Failure> {
        let tree = &w.app::<Page>("page").tree;
        // The tree hangs together.
        let order = tree.order();
        let mut seen = std::collections::HashSet::new();
        for &id in &order {
            if !seen.insert(id) {
                return Err(Failure::assert("tree-shape", format!("block {id} twice in reading order")));
            }
            let parent = tree[id].parent;
            if tree[parent].kids.iter().filter(|&&k| k == id).count() != 1 {
                return Err(Failure::assert("tree-shape", format!("block {id} isn't its parent {parent}'s child once")));
            }
        }
        if order.len() != tree.len() || tree.paragraphs().is_empty() || tree[ROOT].kids.is_empty() {
            return Err(Failure::assert("tree-shape", format!("{} blocks in order, {} in the tree", order.len(), tree.len())));
        }
        // Saved and read back, it's the same page; saved again, the same file.
        if !links_match_words(tree) {
            return Err(Failure::assert("links-match-words", "a block's link marks disagree with its [[…]] words"));
        }
        let file = tree.source();
        let back = Tree::parse(&file);
        let (want, got) = (shape(tree), shape(&back));
        if got != want {
            return Err(Failure::mismatch("reload-same-page", serde_json::json!({ "page": want, "file": file }), serde_json::json!({ "page": got, "file": file })));
        }
        let again = back.source();
        if again != file {
            return Err(Failure::mismatch("save-stable", &file, &again));
        }
        Ok(())
    }
}
