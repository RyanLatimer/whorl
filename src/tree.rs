//! One day of the journal: paragraphs, and the thoughts each one set off.
//!
//! On disk a day is ordinary Markdown. A paragraph's thoughts are the list under it, and what a
//! thought led to is the list nested under that:
//!
//! ```text
//! Walked to work the long way today.
//!
//! - I stopped in winter, which was fair enough.
//!   - What else am I still not doing?
//! - Twenty minutes is nothing.
//! ```

use std::collections::HashSet;
use std::ops::Range;

use rune::{Block, MarkRange, TextEdit};

use crate::format::{self, Anchor};

pub type Id = u32;
/// Holds the paragraphs. It has no text of its own and is never shown.
pub const ROOT: Id = 0;

#[derive(Clone)]
pub struct Node {
    pub parent: Id,
    pub kids: Vec<Id>,
    pub body: TextEdit,
}

impl Node {
    pub fn is_blank(&self) -> bool {
        self.body.text.trim().is_empty() && !self.body.blocks().contains(&Block::Rule)
    }

    /// What a folded thought shows. A picture shows its alt text, which is usually nothing.
    pub fn first_line(&self) -> &str {
        format::words(&self.body.text).lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("")
    }
}

#[derive(Clone)]
pub struct Tree {
    /// One slot per id ever handed out, kept in id order so indexing a block is an array
    /// access, not a tree search. Ids are never reused, so a removed block is an empty slot.
    nodes: Vec<Option<Node>>,
    /// How many slots are filled, root included.
    live: usize,
    next: Id,
}

impl Default for Tree {
    fn default() -> Tree {
        let mut t = Tree::empty();
        t.add(ROOT, 0, blank());
        t
    }
}

/// An empty block. It can hold a highlight, which is a colour mark, so colours are allowed.
pub fn blank() -> TextEdit {
    TextEdit::default().rich().allow_color(true)
}

impl std::ops::Index<Id> for Tree {
    type Output = Node;
    fn index(&self, id: Id) -> &Node {
        self.nodes.get(id as usize).and_then(Option::as_ref).expect("a node in the tree")
    }
}

impl Tree {
    fn empty() -> Tree {
        let root = Node { parent: ROOT, kids: vec![], body: TextEdit::default() };
        Tree { nodes: vec![Some(root)], live: 1, next: 1 }
    }

    pub fn has(&self, id: Id) -> bool {
        self.nodes.get(id as usize).is_some_and(Option::is_some)
    }

    pub fn body(&mut self, id: Id) -> Option<&mut TextEdit> {
        self.nodes.get_mut(id as usize).and_then(Option::as_mut).map(|n| &mut n.body)
    }

    fn node(&mut self, id: Id) -> &mut Node {
        self.nodes.get_mut(id as usize).and_then(Option::as_mut).expect("a node in the tree")
    }

    pub fn paragraphs(&self) -> &[Id] {
        &self[ROOT].kids
    }

    pub fn is_paragraph(&self, id: Id) -> bool {
        id != ROOT && self[id].parent == ROOT
    }

    /// Everything in reading order: a paragraph, its thoughts and what they led to, then the next.
    pub fn order(&self) -> Vec<Id> {
        self.under(ROOT)
    }

    /// Everything that came from `id`, in reading order.
    pub fn under(&self, id: Id) -> Vec<Id> {
        let mut out = Vec::new();
        let mut stack: Vec<Id> = self[id].kids.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            out.push(id);
            stack.extend(self[id].kids.iter().rev());
        }
        out
    }

    /// `id` and everything it came from, paragraph first.
    pub fn chain(&self, id: Id) -> Vec<Id> {
        let mut out = vec![];
        let mut at = id;
        while at != ROOT {
            out.push(at);
            at = self[at].parent;
        }
        out.reverse();
        out
    }

    /// How deep `id` sits: a paragraph is 0, what it led to is 1, and so on.
    pub fn depth(&self, id: Id) -> usize {
        let mut d: usize = 0;
        let mut at = id;
        while at != ROOT {
            d += 1;
            at = self[at].parent;
        }
        d.saturating_sub(1)
    }

    /// How many blocks there are, not counting the root.
    pub fn len(&self) -> usize {
        self.live.saturating_sub(1)
    }

    /// Only the paragraphs, with nothing that came from them.
    pub fn trunk(&self) -> Tree {
        let mut nodes: Vec<Option<Node>> = vec![None; self.nodes.len()];
        let mut live = 0;
        for (id, slot) in self.nodes.iter().enumerate() {
            let Some(n) = slot else { continue };
            let id = id as Id;
            if id == ROOT || n.parent == ROOT {
                nodes[id as usize] = Some(Node { kids: if id == ROOT { n.kids.clone() } else { vec![] }, ..n.clone() });
                live += 1;
            }
        }
        Tree { nodes, live, next: self.next }
    }

    /// How many columns the page takes: one for an entry that hasn't branched.
    pub fn columns(&self) -> usize {
        // Without recursion, so a page of any depth can be laid out.
        let (mut most, mut stack) = (0, vec![(ROOT, 0)]);
        while let Some((id, depth)) = stack.pop() {
            most = most.max(depth);
            stack.extend(self[id].kids.iter().map(|&k| (k, depth + 1)));
        }
        most
    }

    /// The alt text and link of a block that is a picture.
    pub fn picture(&self, id: Id) -> Option<(&str, &str)> {
        format::picture(self[id].body.text.trim())
    }

    pub fn is_heading(&self, id: Id) -> bool {
        matches!(self[id].body.blocks()[0], Block::Heading(_))
    }

    pub fn place(&self, id: Id) -> usize {
        self[self[id].parent].kids.iter().position(|&k| k == id).expect("a child of its parent")
    }

    pub fn before(&self, id: Id) -> Option<Id> {
        Some(self[self[id].parent].kids[self.place(id).checked_sub(1)?])
    }

    pub fn after(&self, id: Id) -> Option<Id> {
        self[self[id].parent].kids.get(self.place(id) + 1).copied()
    }

    /// A blank block with nothing under it, which is only there because someone is about to type.
    pub fn is_stray(&self, id: Id) -> bool {
        id != ROOT && self[id].is_blank() && self[id].kids.is_empty() && self.len() > 1
    }

    pub fn is_blank(&self) -> bool {
        self.paragraphs().iter().all(|&p| self.subtree_blank(p))
    }

    fn subtree_blank(&self, id: Id) -> bool {
        self[id].is_blank() && self[id].kids.iter().all(|&k| self.subtree_blank(k))
    }

    pub fn title(&self) -> &str {
        self.order().iter().map(|&id| self[id].first_line()).find(|l| !l.is_empty()).unwrap_or("")
    }

    // ---- changes ----

    pub fn add(&mut self, parent: Id, at: usize, body: TextEdit) -> Id {
        let id = self.next;
        self.next += 1;
        // Ids are handed out in order, so the new block's slot is normally the end of the vec.
        if self.nodes.len() == id as usize {
            self.nodes.push(Some(Node { parent, kids: vec![], body }));
        } else {
            if self.nodes.len() <= id as usize {
                self.nodes.resize(id as usize + 1, None);
            }
            self.nodes[id as usize] = Some(Node { parent, kids: vec![], body });
        }
        self.live += 1;
        let kids = &mut self.node(parent).kids;
        kids.insert(at.min(kids.len()), id);
        id
    }

    /// Moves `id`, with everything under it, to be child `at` of `parent`.
    pub fn shift(&mut self, id: Id, parent: Id, at: usize) {
        if id == ROOT || parent == id || self.under(id).contains(&parent) {
            return;
        }
        let from = self[id].parent;
        self.node(from).kids.retain(|&k| k != id);
        let kids = &mut self.node(parent).kids;
        kids.insert(at.min(kids.len()), id);
        self.node(id).parent = parent;
        if from != parent && parent != ROOT {
            // Headings belong to the entry. A thought is only ever its words.
            self.node(id).body.set_blocks_plain();
        }
    }

    /// Takes the thoughts under `id` out, into a tree of their own: `rest` if there is any, then
    /// `lead` with them under it. `id` itself is left with nothing under it.
    pub fn lift(&mut self, id: Id, mut rest: Option<TextEdit>, mut lead: TextEdit) -> Tree {
        // `rest` and `lead` are cut from, or made for, another block: their wikilink marks must
        // say what their words are, as a slice's or a fresh block's would.
        if let Some(rest) = &mut rest {
            format::link_wikis(rest);
        }
        format::link_wikis(&mut lead);
        let mut out = Tree::empty();
        if let Some(rest) = rest {
            out.add(ROOT, usize::MAX, rest);
        }
        let at = out.add(ROOT, usize::MAX, lead);
        let kids = self[id].kids.clone();
        for &k in &kids {
            self.copy_into(k, &mut out, at);
        }
        for k in kids {
            self.remove(k);
        }
        out
    }

    fn copy_into(&self, id: Id, out: &mut Tree, parent: Id) {
        let at = out.add(parent, usize::MAX, self[id].body.clone());
        for &k in &self[id].kids {
            self.copy_into(k, out, at);
        }
    }

    /// Takes out `id` and everything under it. The day always keeps somewhere to type.
    pub fn remove(&mut self, id: Id) {
        if id == ROOT {
            return;
        }
        for k in self.under(id) {
            self.nodes[k as usize] = None;
            self.live -= 1;
        }
        let parent = self[id].parent;
        self.node(parent).kids.retain(|&k| k != id);
        self.nodes[id as usize] = None;
        self.live -= 1;
        if self.paragraphs().is_empty() {
            self.add(ROOT, 0, blank());
        }
    }

    /// Makes `id` a neighbour of what it came from. A thought that came straight from a paragraph
    /// becomes the next paragraph.
    pub fn outdent(&mut self, id: Id) -> bool {
        let parent = self[id].parent;
        if parent == ROOT {
            return false;
        }
        let (above, at) = (self[parent].parent, self.place(parent) + 1);
        self.shift(id, above, at);
        true
    }

    /// Makes `id` something that the block before it led to.
    pub fn indent(&mut self, id: Id) -> bool {
        let Some(before) = self.before(id) else { return false };
        self.shift(id, before, usize::MAX);
        true
    }

    /// Moves `id` one place up or down, into the neighbouring block's thoughts at the end of its own.
    pub fn nudge(&mut self, id: Id, down: bool) -> bool {
        let (parent, at) = (self[id].parent, self.place(id));
        if down && self.after(id).is_some() {
            self.shift(id, parent, at + 1);
        } else if !down && at > 0 {
            self.shift(id, parent, at - 1);
        } else {
            if parent == ROOT {
                return false;
            }
            let next = if down { self.after(parent) } else { self.before(parent) };
            let Some(next) = next else { return false };
            self.shift(id, next, if down { 0 } else { usize::MAX });
        }
        true
    }

    /// Breaks `id` in two at its selection. What it led to stays with the first part.
    pub fn split(&mut self, id: Id) -> Id {
        let (a, b) = self[id].body.range();
        let len = self[id].body.text.len();
        let (mut head, mut tail) = (slice(&self[id].body, 0..a), slice(&self[id].body, b..len));
        // Cutting inside a `[[wikilink]]` leaves each half with a truncated link mark over words
        // that are no longer a link (or, at the cut, not yet one). Re-mark both halves, or the
        // first save writes the brackets raw and the next escapes them, changing the file again.
        format::link_wikis(&mut head);
        format::link_wikis(&mut tail);
        self.node(id).body = head;
        let (parent, at) = (self[id].parent, self.place(id) + 1);
        let new = self.add(parent, at, tail);
        self.node(new).body.set_caret(0);
        new
    }

    /// Adds `id` to the end of the block before it, along with everything it led to.
    pub fn join(&mut self, id: Id) -> Option<Id> {
        let into = self.before(id)?;
        let kids = std::mem::take(&mut self.node(id).kids);
        for &k in &kids {
            self.node(k).parent = into;
        }
        self.node(into).kids.extend(kids);
        let tail = self[id].body.clone();
        let body = &mut self.node(into).body;
        let at = body.text.len();
        // Two sentences need a space between them; a word that was split doesn't.
        let gap = body.text.ends_with(['.', '?', '!', '…', '”']) && tail.text.starts_with(|c: char| !c.is_whitespace());
        let mut joined = glue(body, &tail, if gap { " " } else { "" });
        // Gluing can join the two halves of a `[[wikilink]]` (or leave a truncated mark where a
        // split cut one), so the joined block's marks are made to say what its words are.
        format::link_wikis(&mut joined);
        *body = joined;
        body.set_caret(at);
        self.remove(id);
        Some(into)
    }

    /// Pasted text can bring line breaks into a paragraph. Each line becomes its own, so a
    /// paragraph, or a list, is always one block. Gives the one with the caret when there was
    /// something to break.
    pub fn settle(&mut self, id: Id) -> Option<Id> {
        if !self.is_paragraph(id) {
            return None;
        }
        let mut here = None;
        let (mut id, mut last) = (id, None);
        while let Some(cut) = hard_break(&self[id].body) {
            let caret = self[id].body.focus;
            self.node(id).body.set_selection(cut, cut + 1);
            let new = self.split(id);
            if here.is_none() && caret <= cut {
                self.node(id).body.set_caret(caret);
                here = Some(id);
            }
            self.node(new).body.set_caret(caret.saturating_sub(cut + 1));
            (id, last) = (new, Some(new));
        }
        here.or(last)
    }

    // ---- files ----

    pub fn parse(source: &str) -> Tree {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source).replace("\r\n", "\n").replace('\t', "    ");
        if is_strands(&source) {
            return Tree::from_strands(&source);
        }
        let mut t = Tree::empty();
        // The open items, outermost first, with the column their text starts in.
        let mut open: Vec<(usize, Id)> = vec![];
        let mut chunk: Vec<String> = vec![];
        // Where the chunk being read goes: under the last of `open` as a new item, or on to it.
        let mut to: Option<Id> = None;
        let mut fence: Option<usize> = None;
        let mut gap = false;
        let flush = |t: &mut Tree, chunk: &mut Vec<String>, to: Option<Id>| {
            while chunk.last().is_some_and(|l| l.trim().is_empty()) {
                chunk.pop();
            }
            if chunk.is_empty() {
                return;
            }
            let lines: Vec<&str> = chunk.iter().map(String::as_str).collect();
            match to {
                Some(id) => {
                    let mut body = format::parse_thought(&lines);
                    body.set_blocks_plain();
                    t.node(id).body = body;
                }
                None => {
                    let id = t.add(ROOT, usize::MAX, format::parse_body(&lines));
                    t.settle(id);
                }
            }
            chunk.clear();
        };
        for line in source.lines() {
            let indent = line.len() - line.trim_start_matches(' ').len();
            let text = &line[indent..];
            if let Some(ticks) = fence {
                let cut = open.last().map_or(0, |o| o.0).min(indent);
                let inner = &line[cut..];
                chunk.push(inner.to_owned());
                if format::closes_fence(inner, ticks) {
                    fence = None;
                }
                continue;
            }
            if text.is_empty() {
                gap = true;
                if to.is_some() {
                    chunk.push(String::new());
                } else {
                    flush(&mut t, &mut chunk, to);
                }
                continue;
            }
            // A star is a bullet in the writing itself.
            let item = ["- ", "+ "].iter().find_map(|m| text.strip_prefix(m)).or((text == "-").then_some(""));
            if let Some(rest) = item {
                flush(&mut t, &mut chunk, to);
                while open.last().is_some_and(|o| indent < o.0) {
                    open.pop();
                }
                let parent = match open.last() {
                    Some(o) => o.1,
                    None => match t.paragraphs().last() {
                        Some(&p) => p,
                        None => t.add(ROOT, 0, blank()),
                    },
                };
                let id = t.add(parent, usize::MAX, blank());
                open.push((indent + 2, id));
                to = Some(id);
                chunk.push(rest.trim_start().to_owned());
                fence = format::fence_len(rest);
                gap = false;
                continue;
            }
            // Text out at the margin after a blank line is the entry carrying on.
            if to.is_some() && gap && indent < 2 {
                flush(&mut t, &mut chunk, to);
                open.clear();
                to = None;
            }
            let heading = to.is_none() && text.starts_with('#');
            if heading {
                flush(&mut t, &mut chunk, to);
            }
            let cut = open.last().map_or(0, |o| o.0).min(indent);
            let inner = if to.is_some() { &line[cut..] } else { line };
            fence = format::fence_len(inner);
            chunk.push(inner.to_owned());
            if heading {
                flush(&mut t, &mut chunk, to);
            }
            gap = false;
        }
        flush(&mut t, &mut chunk, to);
        if t.paragraphs().is_empty() {
            t.add(ROOT, 0, blank());
        }
        t
    }

    /// The day as a file. Blocks left empty are dropped, unless something came from them.
    pub fn source(&self) -> String {
        let kept = self.kept();
        let mut out = String::new();
        for &p in self.paragraphs().iter().filter(|p| kept.contains(p)) {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&whole(format::write_entry(&self[p].body)));
            for (i, &k) in self[p].kids.iter().filter(|k| kept.contains(k)).enumerate() {
                out.push_str(if i == 0 { "\n\n" } else { "\n" });
                self.write_thought(k, &kept, &mut out);
            }
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out
    }

    /// The blocks worth writing: any with words, and any that something worth writing came from.
    /// Read from the end, so what a block led to is known before the block is.
    fn kept(&self) -> HashSet<Id> {
        let mut kept = HashSet::new();
        for id in self.order().into_iter().rev() {
            if !self[id].is_blank() || self[id].kids.iter().any(|k| kept.contains(k)) {
                kept.insert(id);
            }
        }
        kept
    }

    /// A thought and what it led to, each a step further in. Without recursion, so however deep
    /// a page goes it can be saved.
    fn write_thought(&self, top: Id, kept: &HashSet<Id>, out: &mut String) {
        let mut stack = vec![(top, 0)];
        let mut first = true;
        while let Some((id, depth)) = stack.pop() {
            if !std::mem::replace(&mut first, false) {
                out.push('\n');
            }
            let pad = "  ".repeat(depth);
            for (i, line) in whole(format::write_body(&self[id].body)).split('\n').enumerate() {
                match (i, line.is_empty()) {
                    (0, _) => out.push_str(&format!("{pad}- {line}")),
                    (_, true) => out.push('\n'),
                    _ => out.push_str(&format!("\n{pad}  {line}")),
                }
            }
            stack.extend(self[id].kids.iter().rev().filter(|k| kept.contains(k)).map(|&k| (k, depth + 1)));
        }
    }

    /// Reads a file from when tangents were separate strands. Each becomes a thought under the
    /// paragraph, or the thought, whose words it left from.
    fn from_strands(source: &str) -> Tree {
        let strands = format::parse(source);
        let mut t = Tree::empty();
        let mut done = vec![false; strands.len()];
        for root in 0..strands.len() {
            let mut queue = vec![(root, ROOT)];
            while let Some((i, under)) = queue.pop() {
                if std::mem::replace(&mut done[i], true) {
                    continue;
                }
                let s = &strands[i];
                let mut at = under;
                for (n, line) in s.body.paragraphs().into_iter().enumerate() {
                    let mut body = slice(&s.body, line.range.clone());
                    let links: Vec<String> = body.marks().iter().filter_map(|m| m.mark.link_url()).map(str::to_owned).collect();
                    let web = |m: &MarkRange| m.mark.link_url().is_none_or(|u| matches!(Anchor::of(u), Anchor::Web(_)));
                    body.set_marks(body.marks().iter().filter(|m| web(m)).cloned().collect());
                    // A picture line that followed a `\` break was read into the strand as the
                    // words `!alt` with a link on them, not as a picture. Sliced out on its own
                    // here it would be written as `![alt](…)`, read back as a picture, and only
                    // then be one: make it the picture it is already written as, at once. The
                    // link mark itself was never dropped (a local path is a web anchor); it is
                    // the `!` and the link, taken together, that are the picture.
                    if let Some(picture) = picture_edit(&body) {
                        body = picture;
                    }
                    if n == 0 && !s.title.is_empty() && !body.text.starts_with(&s.title) {
                        // A box is only a box at the start of an item or a thought's first line.
                        // Gluing the title before a task's box with ". " puts the box mid-line,
                        // where it is written as the literal `\[ \]` and read back as plain
                        // words: the task is lost. A task first line therefore keeps its own
                        // block, with the title as its own block above it, so the box stays at
                        // the start of its item's words. (The body is added below, after the
                        // title, and `at` becomes the body's block, which later paragraphs and
                        // links from it belong under.)
                        let task_first = body.pills().next().is_some_and(|(range, id)| range.start == 0 && crate::task::done(id).is_some());
                        if task_first {
                            let mut title = TextEdit::new(s.title.clone()).rich();
                            format::link_wikis(&mut title);
                            t.add(under, usize::MAX, title);
                        } else {
                            body = glue(&TextEdit::new(s.title.clone()).rich(), &body, ". ");
                            // Gluing reads the body's first block as prose: what was code with no
                            // marks in it (a wikilink among it, say) is plain words now, so link
                            // them as words are linked, or the first save escapes them and only
                            // the next save lets them be links.
                            format::link_wikis(&mut body);
                        }
                    }
                    // A tangent's later paragraphs stay part of the one thought.
                    if under != ROOT && n > 0 {
                        let whole = glue(&t[at].body, &body, "\n");
                        t.node(at).body = whole;
                    } else {
                        at = t.add(under, usize::MAX, body);
                    }
                    for url in links {
                        if let Anchor::Leave(id) = Anchor::of(&url)
                            && let Some(k) = strands.iter().position(|s| s.id == id)
                        {
                            queue.insert(0, (k, at));
                        }
                    }
                }
            }
        }
        for id in t.order() {
            if !t.is_paragraph(id) {
                t.node(id).body.set_blocks_plain();
            }
        }
        if t.paragraphs().is_empty() {
            t.add(ROOT, 0, blank());
        }
        t
    }
}

/// Whether a file is from when tangents were separate strands.
pub fn is_strands(source: &str) -> bool {
    source.lines().any(|l| l.starts_with("~~ ") && !l[3..].contains("~~"))
}

/// `body` as a picture, when it is nothing but `!` before a link that a picture line would
/// carry: `!alt` linked to a local path. Its words become the picture's markdown, as a picture
/// line is held, so that it is a picture on this read and not only after a save. A strand link,
/// a web link, or a link that is only part of the words is left as it is.
fn picture_edit(body: &TextEdit) -> Option<TextEdit> {
    let alt = body.text.strip_prefix('!')?;
    let mark = body.marks().iter().find(|m| m.start == 1 && m.end == body.text.len())?;
    let url = mark.mark.link_url()?;
    if !matches!(Anchor::of(url), Anchor::Web(_)) {
        return None;
    }
    let raw = format!("![{alt}]({})", url.replace(')', "%29"));
    format::picture(&raw)?;
    Some(TextEdit::from_parts(raw, vec![], body.blocks().to_vec()).allow_color(true))
}

/// A block that's empty still has to be something for what came from it to be under.
fn whole(s: String) -> String {
    if s.is_empty() { "\\".into() } else { s }
}

/// The first line break that starts a new paragraph, not a line of the same one or a list it
/// introduces.
fn hard_break(body: &TextEdit) -> Option<usize> {
    let lines = body.paragraphs();
    // A table's rows are code lines too, but they are not a fence: the writer puts a blank line
    // between a table and a fence (and after a fence, before a table), so the break between them
    // starts a new block here, as it does on the next read. Two lines of one fence, or two rows
    // of one table, are still one block.
    let rows = format::table_rows(&lines, &body.text);
    let whole = |i: usize, a: Block, b: Block| (a.is_list() && b.is_list()) || (matches!(a, Block::Code | Block::Quote) && a.same_kind(b) && (a != Block::Code || rows[i] == rows[i + 1]));
    let intro = |w: &[rune::ParagraphInfo]| w[0].block == Block::Paragraph && w[1].block.is_list() && !body.text[w[0].range.clone()].trim().is_empty();
    lines.windows(2).enumerate().find(|(i, w)| !w[1].soft_break && !whole(*i, w[0].block, w[1].block) && !intro(w)).map(|(_, w)| w[0].range.end)
}

/// `range` of some rich text, as its own.
pub fn slice(e: &TextEdit, range: Range<usize>) -> TextEdit {
    let marks = e.marks().iter().filter_map(|m| {
        let (a, b) = (m.start.max(range.start), m.end.min(range.end));
        (a < b).then(|| MarkRange::new(a - range.start..b - range.start, m.mark.clone()))
    });
    let (first, last) = (e.line_of_byte(range.start), e.line_of_byte(range.end));
    let soft = e.soft_breaks().iter().filter(|&&l| l as usize > first && l as usize <= last).map(|l| l - first as u32).collect();
    let mut out = TextEdit::from_parts(&e.text[range.clone()], marks.collect(), e.blocks()[first..=last].to_vec()).with_soft_breaks(soft).allow_color(true);
    // A cut can truncate a wikilink's mark, or end where one begins: the slice's marks are made
    // to say what its words are, as the text it came from was.
    format::link_wikis(&mut out);
    out.clear_history();
    out
}

fn glue(a: &TextEdit, b: &TextEdit, between: &str) -> TextEdit {
    let at = a.text.len() + between.len();
    let marks = a.marks().iter().cloned().chain(b.marks().iter().map(|m| MarkRange::new(m.start + at..m.end + at, m.mark.clone())));
    let lines = a.blocks().len() as u32 - u32::from(!between.contains('\n'));
    let mut blocks = a.blocks().to_vec();
    blocks.extend(&b.blocks()[usize::from(!between.contains('\n'))..]);
    let soft = a.soft_breaks().iter().copied().chain(b.soft_breaks().iter().map(|l| l + lines)).collect();
    let mut out = TextEdit::from_parts(format!("{}{between}{}", a.text, b.text), marks.collect(), blocks).with_soft_breaks(soft).allow_color(true);
    // Gluing can complete a wikilink across the join, complete one that a cut truncated, or
    // turn a first line that was code into prose: the marks are made to say what the words are.
    format::link_wikis(&mut out);
    out.clear_history();
    out
}

trait Plain {
    fn set_blocks_plain(&mut self);
}

impl Plain for TextEdit {
    /// Drops headings, which a thought has no use for.
    fn set_blocks_plain(&mut self) {
        let plain = |b: &Block| match b {
            Block::Heading(_) => Block::Paragraph,
            b => *b,
        };
        let blocks: Vec<Block> = self.blocks().iter().map(plain).collect();
        if blocks != self.blocks() {
            self.set_blocks(blocks);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `source` is already in the form Whorl writes, so a round trip leaves it alone.
    #[track_caller]
    fn stable(source: &str) -> Tree {
        let t = Tree::parse(source);
        assert_eq!(t.source(), source);
        t
    }

    fn texts(t: &Tree) -> Vec<(usize, String)> {
        t.order().into_iter().map(|id| (t.chain(id).len() - 1, t[id].body.text.clone())).collect()
    }

    #[test]
    fn a_day_round_trips() {
        let t = stable("One.\n\n- a\n  - b\n    - c\n  - d\n- e\n\nTwo with **bold**.\n\nThree.\n\n- f\n");
        let shape: Vec<_> = texts(&t).into_iter().map(|(d, s)| format!("{d}{s}")).collect();
        assert_eq!(shape, ["0One.", "1a", "2b", "3c", "2d", "1e", "0Two with bold.", "0Three.", "1f"]);
    }

    #[test]
    fn long_thoughts_keep_their_paragraphs() {
        let t = stable("One.\n\n- a\\\n  b\n\n  second\n  - kid\n\n    more\n- c\n\n# Head\n\n> said\n\n1. x\n2. y\n\n```\n- code\n\n# code\n```\n\n- from code\n");
        assert_eq!(t[t.paragraphs()[0]].kids.len(), 2);
        assert_eq!(t.paragraphs().len(), 5);
    }

    #[test]
    fn a_fence_after_a_table_is_settled_at_once() {
        // An empty fence after a table (here unclosed, as a hand-written file may leave it) used
        // to be written out on the first save, sharing the table's block, then dropped on the
        // next: the blank line the writer puts before a fence made it a block of its own, and an
        // empty block is dropped. An empty fence is nothing in any block, so it goes at once.
        let t = Tree::parse("| a | b |\n| --- | :-: |\n```\n");
        assert_eq!(t.source(), "| a | b |\n| --- | :-: |\n");
        assert_eq!(Tree::parse(&t.source()).source(), t.source());
        // A fence with code in it after a table is a block of its own from the first read, as
        // the blank line before it makes it on the next.
        let t = Tree::parse("| a | b |\n| --- | :-: |\n```\ncode\n```\n");
        assert_eq!(t.paragraphs().len(), 2);
        assert_eq!(t.source(), "| a | b |\n| --- | :-: |\n\n```\ncode\n```\n");
        assert_eq!(Tree::parse(&t.source()).source(), t.source());
        // In a thought an empty fence is nothing either, rather than kept only there.
        assert_eq!(Tree::parse("Para.\n\n- thought\n  ```\n  ```\n").source(), "Para.\n\n- thought\n");
    }

    #[test]
    fn bullets_are_writing_and_dashes_are_thoughts() {
        let t = stable("One:\n\n* a\n  * b\n* c\n\n- thought\n\n  * d\n    * e\n  - kid\n- * f\n  * g\n\nTwo.\n");
        let shape: Vec<_> = texts(&t).into_iter().map(|(d, s)| format!("{d}{s}")).collect();
        assert_eq!(shape, ["0One:", "0a\nb\nc", "1thought\nd\ne", "2kid", "1f\ng", "0Two."]);
    }

    #[test]
    fn blank_blocks_vanish_unless_something_came_from_them() {
        let mut t = Tree::default();
        assert_eq!(t.source(), "");
        let p = t.paragraphs()[0];
        let a = t.add(p, 0, blank());
        assert_eq!(t.source(), "");
        t.add(a, 0, TextEdit::new("b").rich());
        assert_eq!(t.source(), "\\\n\n- \\\n  - b\n");
        stable(&t.source());
    }

    #[test]
    fn splitting_and_joining_undo_each_other() {
        let mut t = Tree::parse("One **two** three.\n\n- a\n");
        let before = t.source();
        let p = t.paragraphs()[0];
        t.body(p).unwrap().set_caret(6);
        let new = t.split(p);
        assert_eq!(t.source(), "One **tw**\n\n- a\n\n**o** three.\n");
        assert_eq!(t.join(new), Some(p));
        assert_eq!(t.source(), before);
        assert_eq!(t[p].body.focus, 6);
    }

    #[test]
    fn splitting_inside_a_wikilink_and_joining_back_leave_no_half_link() {
        // Enter after the first `[`: neither half is a link, so both are written escaped at
        // once, and the file is the same on the next save instead of gaining escapes then.
        let mut t = Tree::parse("[[Bread]]\n");
        let p = t.paragraphs()[0];
        t.body(p).unwrap().set_caret(1);
        let new = t.split(p);
        assert_eq!(t.source(), "\\[\n\n\\[Bread\\]\\]\n");
        assert_eq!(Tree::parse(&t.source()).source(), t.source());
        // Backspace joining the halves makes the link whole again, marks and all.
        assert_eq!(t.join(new), Some(p));
        assert_eq!(t.source(), "[[Bread]]\n");
        assert_eq!(Tree::parse(&t.source()).source(), t.source());
    }

    #[test]
    fn moving_keeps_everything_under_a_thought() {
        let mut t = Tree::parse("One\n\n- a\n  - b\n- c\n\nTwo\n\n- d\n");
        let find = |t: &Tree, s: &str| t.order().into_iter().find(|&i| t[i].body.text == s).unwrap();
        let a = find(&t, "a");
        assert!(t.nudge(a, true) && t.nudge(a, true));
        assert_eq!(t.source(), "One\n\n- c\n\nTwo\n\n- a\n  - b\n- d\n");
        assert!(t.outdent(a));
        assert_eq!(t.source(), "One\n\n- c\n\nTwo\n\n- d\n\na\n\n- b\n");
        assert!(t.indent(a) && !t.indent(find(&t, "One")));
        assert_eq!(t.source(), "One\n\n- c\n\nTwo\n\n- d\n- a\n  - b\n");
        let b = find(&t, "b");
        t.shift(a, b, 0);
        assert_eq!(t.source(), "One\n\n- c\n\nTwo\n\n- d\n- a\n  - b\n");
    }

    #[test]
    fn pasted_lines_become_paragraphs() {
        let mut t = Tree::default();
        let p = t.paragraphs()[0];
        t.body(p).unwrap().paste("one\ntwo\nthree");
        let last = t.settle(p).unwrap();
        assert_eq!(t.source(), "one\n\ntwo\n\nthree\n");
        assert_eq!(t[last].body.focus, 5);
    }

    #[test]
    fn a_strand_starting_with_code_settles_in_one_save() {
        // Gluing the strand's title onto its first block reads the code as prose, so a
        // wikilink in it is linked at once rather than escaped on the first save only.
        let t = Tree::parse("~~ a: A Title\n\n```\n[[Bread]] linked.\n```\n");
        assert_eq!(t.source(), "A Title. [[Bread]] linked.\n");
        assert_eq!(Tree::parse(&t.source()).source(), t.source());
    }

    #[test]
    fn a_strand_title_does_not_swallow_a_task_box() {
        // The title gets its own block above the task, so the box stays at the start of its
        // item instead of mid-line, written as a literal `\[ \]` and read back as plain words.
        for (line, shown) in [("- [ ] open task\n", "A Title\n\n* [ ] open task\n"), ("- [x] done task\n", "A Title\n\n* [x] done task\n")] {
            let t = Tree::parse(&format!("~~ strand-one: A Title\n{line}"));
            assert_eq!(t.source(), shown, "{line:?}");
            assert_eq!(Tree::parse(&t.source()).source(), t.source(), "{line:?}");
        }
    }

    #[test]
    fn a_strand_picture_after_a_break_is_a_picture_at_once() {
        // On the line after a lone `\`, the picture was read as the words `!alt text` with a
        // link on them, and was a picture only after a save and reopen.
        let t = Tree::parse("~~ strand-one: A Title\n\\\n![alt text](Attachments/x.png)\n");
        assert!(t.order().iter().any(|&id| t.picture(id) == Some(("alt text", "Attachments/x.png"))), "{:?}", t.source());
        assert_eq!(Tree::parse(&t.source()).source(), t.source());
    }

    #[test]
    fn old_files_open_with_their_tangents_as_thoughts() {
        let t = Tree::parse("The [lamp](~a) was [lit](a~).\n\nNext.\n\n~~ a: Old lamp\n\nIt had [nine](~b) keepers.\n\nMore.\n\n~~ b\n\nDeep.\n\n~~ lost\n\nNobody.\n");
        assert_eq!(t.source(), "The lamp was lit.\n\n- Old lamp. It had nine keepers.\n\n  More.\n  - Deep.\n\nNext.\n\nNobody.\n");
    }

    /// A file nested deeper than anyone writes by hand — from an editor or a sync — still opens,
    /// measures and saves, without the stack giving out.
    #[test]
    fn a_very_deep_file_opens_and_saves() {
        let depth = 2_000;
        let mut source = String::from("One.\n");
        for d in 0..depth {
            source.push_str(&format!("{}- level {d}\n", "  ".repeat(d)));
        }
        let t = Tree::parse(&source);
        assert_eq!(t.columns(), depth + 1);
        let out = t.source();
        assert_eq!(Tree::parse(&out).source(), out);
    }

    /// Hand-typed or damaged files may be read oddly, but nothing is lost after the first save.
    #[test]
    fn any_file_settles_after_one_save() {
        let pieces = ["- ", "  ", "    ", "\n", "\n\n", "a", "b c", "# ", "> ", "1. ", "```\n", "\\", "*", "**", "  * ", "é", "* ", "-", "\t", "~~ x", "---\n", "`"];
        let mut seed = 11u64;
        for _ in 0..30_000 {
            let mut source = String::new();
            for _ in 0..14 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                source.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
            }
            let once = Tree::parse(&source).source();
            assert_eq!(Tree::parse(&once).source(), once, "{source:?}");
            let letters = |s: &str| s.chars().filter(|c| c.is_alphabetic()).collect::<String>();
            if !source.contains("~~") && !source.contains("```") {
                assert_eq!(letters(&once), letters(&source), "{source:?}");
            }
        }
    }
}
