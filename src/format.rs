//! Markdown to and from the editor's rich text, for one block of writing at a time. `tree` puts
//! the blocks together into a day.
//!
//! Reading never fails: anything that isn't understood is kept as plain text. The strand parts
//! read files from before thoughts were nested lists.

use std::collections::HashMap;
use std::ops::Range;

use rune::{Block, Mark, MarkRange, ParagraphInfo, TextEdit};

use crate::task;

/// The ink of a highlight's words, which is what a highlight is in the text: a `Mark::Color` with
/// this colour. Nothing else in Whorl sets a colour, so the mark can't be mistaken for one.
const HIGHLIGHT: &str = "#1c1917";

pub fn highlight() -> Mark {
    Mark::Color(HIGHLIGHT.into())
}

pub fn is_highlight(mark: &Mark) -> bool {
    matches!(mark, Mark::Color(c) if c == HIGHLIGHT)
}

/// The trunk's id. No strand in a file can take it, because ids are never empty.
pub const TRUNK: &str = "";

/// What a link in the text does, kept in the editor as a `Mark::Link` so that it moves, copies
/// and undoes with the words it sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor<'a> {
    /// `[words](~id)`: strand `id` leaves from here.
    Leave(&'a str),
    /// `[words](id~)`: strand `id` comes back here.
    Rejoin(&'a str),
    /// An ordinary link.
    Web(&'a str),
}

impl<'a> Anchor<'a> {
    pub fn of(url: &'a str) -> Anchor<'a> {
        if let Some(id) = url.strip_prefix('~').filter(|id| is_id(id)) {
            Anchor::Leave(id)
        } else if let Some(id) = url.strip_suffix('~').filter(|id| is_id(id)) {
            Anchor::Rejoin(id)
        } else {
            Anchor::Web(url)
        }
    }
}

/// The URL of a `[[wikilink]]`. Its words are the link's text, brackets and all, so the URL only
/// says what kind of link it is.
pub const WIKI: &str = "wiki:";

pub fn is_wiki(mark: &Mark) -> bool {
    mark.link_url() == Some(WIKI)
}

/// The length of the `[[wikilink]]` that `s` starts with. Its title is words: no brackets, and
/// no line break.
pub fn wiki_len(s: &str) -> Option<usize> {
    let end = s.strip_prefix("[[")?.find("]]")?;
    let title = &s[2..2 + end];
    (!title.trim().is_empty() && !title.contains(['[', ']', '\n'])).then_some(end + 4)
}

/// `text` as it reads, with each `[[wikilink]]` shown as its words.
pub fn unlinked(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for r in wiki_spans(text) {
        out.push_str(&text[at..r.start]);
        out.push_str(&text[r.start + 2..r.end - 2]);
        at = r.end;
    }
    out.push_str(&text[at..]);
    out
}

/// The titles of the `[[wikilinks]]` in `text`: what each link points at, without an alias or a
/// heading after it, or the spaces around it. One parser for the editor, the journal's links and
/// the map, so they can't disagree about what a link is.
pub fn wiki_titles(text: &str) -> Vec<&str> {
    wiki_spans(text)
        .into_iter()
        .filter_map(|r| {
            let inner = &text[r.start + 2..r.end - 2];
            let title = inner.split(['|', '#']).next().unwrap_or_default().trim();
            (!title.is_empty()).then_some(title)
        })
        .collect()
}

/// Where each `[[wikilink]]` in `text` is, left to right and never overlapping.
pub fn wiki_spans(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = vec![];
    let mut at = 0;
    while let Some(i) = text[at..].find("[[") {
        let start = at + i;
        match wiki_len(&text[start..]) {
            Some(len) => {
                out.push(start..start + len);
                at = start + len;
            }
            None => at = start + 1,
        }
    }
    out
}

/// Makes every `[[wikilink]]` in `edit` a link, and everything else that isn't one not, so the
/// marks always say what the words are. Code is left as it is.
pub fn link_wikis(edit: &mut TextEdit) {
    let spans: Vec<_> = wiki_spans(&edit.text)
        .into_iter()
        .filter(|s| !edit.marks().iter().any(|m| m.mark == Mark::Code && m.start < s.end && s.start < m.end))
        .collect();
    let mut marks = vec![];
    for m in edit.marks() {
        if is_wiki(&m.mark) {
            continue;
        }
        let mut pieces: Vec<std::ops::Range<usize>> = std::iter::once(m.start..m.end).collect();
        for s in &spans {
            pieces = pieces.into_iter().flat_map(|p| without(p, s)).collect();
        }
        marks.extend(pieces.into_iter().map(|r| MarkRange::new(r, m.mark.clone())));
    }
    marks.extend(spans.into_iter().map(|s| MarkRange::new(s, Mark::Link(WIKI.into()))));
    if marks != edit.marks() {
        edit.set_marks(marks);
    }
}

/// `r` with `cut` taken out of it: what's left either side.
fn without(r: std::ops::Range<usize>, cut: &std::ops::Range<usize>) -> Vec<std::ops::Range<usize>> {
    if cut.end <= r.start || r.end <= cut.start {
        return vec![r];
    }
    let mut out = vec![];
    if r.start < cut.start {
        out.push(r.start..cut.start);
    }
    if cut.end < r.end {
        out.push(cut.end..r.end);
    }
    out
}

/// Ids are lowercase words joined by dashes, in any script.
pub fn is_id(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

/// An id made from `words`, different from everything `taken` says is in use.
pub fn new_id(words: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut id = String::new();
    for word in words.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).take(4) {
        if !id.is_empty() {
            id.push('-');
        }
        id.extend(word.chars().flat_map(char::to_lowercase));
    }
    if id.is_empty() {
        id.push_str("tangent");
    }
    if !taken(&id) {
        return id;
    }
    (2..).map(|n| format!("{id}-{n}")).find(|id| !taken(id)).expect("an unused number")
}

pub struct Strand {
    pub id: String,
    pub title: String,
    pub body: TextEdit,
}

/// The strands of a file, trunk first.
pub fn parse(source: &str) -> Vec<Strand> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source).replace("\r\n", "\n");
    let mut parts: Vec<(String, String, Vec<&str>)> = vec![(TRUNK.into(), String::new(), vec![])];
    let mut fence = None;
    for line in source.lines() {
        let inside = fence.is_some();
        fence = match fence {
            Some(open) => (!closes_fence(line, open)).then_some(open),
            None => fence_len(line),
        };
        match strand_header(line).filter(|_| !inside) {
            // A repeated id would make every link to it ambiguous, so the second gets a new one.
            Some((id, title)) => {
                let id = new_id_like(id, &parts);
                parts.push((id, title.to_owned(), vec![]));
            }
            None => parts.last_mut().expect("the trunk").2.push(line),
        }
    }
    parts
        .into_iter()
        .map(|(id, title, lines)| Strand { id, title, body: parse_body(&lines) })
        .collect()
}

fn new_id_like(id: &str, parts: &[(String, String, Vec<&str>)]) -> String {
    let taken = |id: &str| parts.iter().any(|p| p.0 == id);
    if taken(id) { new_id(id, taken) } else { id.to_owned() }
}

/// `~~ id: Title` on its own line starts a strand.
fn strand_header(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("~~ ")?;
    let (id, title) = rest.split_once(':').unwrap_or((rest, ""));
    is_id(id.trim()).then(|| (id.trim(), title.trim()))
}

/// The backticks of a line that opens a code block.
pub fn fence_len(line: &str) -> Option<usize> {
    let ticks = leading(line, '`');
    // What follows can only be a language, which isn't kept.
    (ticks >= 3 && !line[ticks..].trim().contains(|c: char| c == '`' || c.is_whitespace())).then_some(ticks)
}

pub fn closes_fence(line: &str, open: usize) -> bool {
    let line = line.trim_end();
    leading(line, '`') == line.len() && line.len() >= open
}

/// `![alt](src)`, a picture on a line of its own: its alt text and its link. A link to the web
/// isn't a picture, and nor is one with spaces, which a link can't hold.
pub fn picture(line: &str) -> Option<(&str, &str)> {
    let inner = line.strip_prefix("![")?.strip_suffix(')')?;
    let (alt, src) = inner.split_once("](")?;
    let plain = !alt.contains(['[', ']']) && !src.is_empty() && !src.contains(|c: char| c.is_whitespace() || c == '(' || c == ')') && !src.contains("://");
    plain.then_some((alt, src))
}

/// What a block says where its words are wanted, such as a title: a picture's alt text.
pub fn words(text: &str) -> &str {
    picture(text.trim()).map_or(text, |(alt, _)| alt)
}

/// How many times `c`, an ASCII character, repeats at the start of `s`.
fn leading(s: &str, c: char) -> usize {
    s.len() - s.trim_start_matches(c).len()
}

#[cfg(test)]
pub fn write<'a>(strands: impl IntoIterator<Item = (&'a str, &'a str, &'a TextEdit)>) -> String {
    let mut out = String::new();
    for (id, title, body) in strands {
        if id != TRUNK {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str("~~ ");
            out.push_str(id);
            let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
            if !title.is_empty() {
                out.push_str(": ");
                out.push_str(&title);
            }
            out.push_str("\n\n");
        }
        out.push_str(&write_body(body));
    }
    let end = out.trim_end_matches('\n').len();
    out.truncate(end);
    out.push('\n');
    out
}

// ---- blocks ----

#[derive(Default)]
struct Builder {
    text: String,
    marks: Vec<MarkRange>,
    blocks: Vec<Block>,
    soft: Vec<u32>,
}

impl Builder {
    fn line(&mut self, block: Block, inline: Option<&str>, raw: &str, boxed: bool) {
        if !self.blocks.is_empty() {
            self.text.push('\n');
        }
        self.blocks.push(block);
        match inline {
            Some(md) => parse_words(md, boxed, &mut self.text, &mut self.marks),
            None => self.text.push_str(raw),
        }
    }
}

pub fn parse_body(lines: &[&str]) -> TextEdit {
    parse_lines(lines, false)
}

/// A thought's body, whose first line can be a box as a list item's can.
pub fn parse_thought(lines: &[&str]) -> TextEdit {
    parse_lines(lines, true)
}

fn parse_lines(lines: &[&str], thought: bool) -> TextEdit {
    let mut b = Builder::default();
    let mut i = 0;
    // Whether the previous line can be continued by the next one, as Markdown's lazy wrapping.
    let mut open = false;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if line.trim().is_empty() {
            open = false;
            continue;
        }
        if let Some(ticks) = fence_len(line) {
            let end = lines[i..].iter().position(|l| closes_fence(l, ticks)).map_or(lines.len(), |n| i + n);
            // A fence with nothing but space in it is nothing: as an empty code line it is dropped
            // as a blank block when it stands alone, but written out when it shares a block with a
            // table or a thought, so one page saves two different files. Drop it here, everywhere.
            if lines[i..end].iter().any(|l| !l.trim().is_empty()) {
                for code in &lines[i..end] {
                    b.line(Block::Code, None, code, false);
                }
            }
            i = end + 1;
            open = false;
            continue;
        }
        // A lone backslash is an empty paragraph the writer left on purpose.
        if line == "\\" && lines.get(i).is_none_or(|n| n.trim().is_empty()) {
            b.line(Block::Paragraph, None, "", false);
            open = false;
            continue;
        }
        // A table's rows are kept as they're written, each one a code line marked as a row.
        if let Some(n) = table_len(&lines[i - 1..]) {
            open = false;
            // The header isn't marked, as the first line of a block can't be: the delimiter row is.
            for (k, row) in lines[i - 1..i - 1 + n].iter().enumerate() {
                if k > 0 {
                    b.soft.push(b.blocks.len() as u32);
                }
                b.line(Block::Code, None, row, false);
            }
            i += n - 1;
            continue;
        }
        if matches!(line.trim_end(), "---" | "***" | "___") {
            b.line(Block::Rule, None, "", false);
            open = false;
            continue;
        }
        let (block, rest) = block_of(line);
        let (rest, mut broken) = break_at_end(rest, lines.get(i));
        // A picture is a line of its own, however the lines around it read.
        if block == Block::Paragraph && !broken && picture(rest.trim()).is_some() {
            b.line(Block::Paragraph, None, rest.trim(), false);
            open = false;
            continue;
        }
        let quote = block == Block::Quote && b.blocks.last() == Some(&Block::Quote);
        // A box starts a list item, and a thought's first line, which is what a thought is.
        let boxed = matches!(block, Block::Bullet(_)) || (thought && block == Block::Paragraph && b.blocks.is_empty());
        if open && (block == Block::Paragraph || quote) {
            // A lone `\` line has no words to join with a space; the line it breaks to is a
            // soft line of its own below, and a joining space would sit at the end of this
            // block's words, where the writer (a picture's, trimming it) cannot keep it.
            if !(rest.is_empty() && broken) {
                b.text.push(' ');
            }
            parse_inline(rest.trim_start(), &mut b.text, &mut b.marks);
        } else {
            b.line(block, Some(rest), "", boxed);
        }
        open = !block.is_heading();
        let last = *b.blocks.last().expect("a line");
        while broken {
            let mut next = lines[i].trim_start();
            if last == Block::Quote {
                next = next.strip_prefix('>').unwrap_or(next).trim_start();
            }
            i += 1;
            let (body, again) = break_at_end(next, lines.get(i));
            b.soft.push(b.blocks.len() as u32);
            // A picture on a broken line is a picture still, held as it is written: read inline
            // it would be the words `!alt` with a link, which is a picture only once it is
            // written out and read back (and no picture at all for an empty alt, whose link
            // has nothing to sit on).
            if last == Block::Paragraph && picture(body.trim()).is_some() {
                b.line(last, None, body.trim(), false);
            } else {
                b.line(last, Some(body), "", false);
            }
            broken = again;
        }
    }
    let mut edit = TextEdit::from_parts(b.text, b.marks, b.blocks).with_soft_breaks(b.soft).allow_color(true);
    link_wikis(&mut edit);
    edit.set_caret(0);
    edit.clear_history();
    edit
}

/// A line's words. Where a box can be, `[ ]` at the start becomes one.
fn parse_words(md: &str, boxed: bool, text: &mut String, marks: &mut Vec<MarkRange>) {
    match task::split(md).filter(|_| boxed) {
        Some((done, rest)) => {
            let at = text.len();
            text.push_str(task::shown(done));
            let n = task::next(marks.iter().filter_map(|m| m.mark.pill_id()));
            marks.push(MarkRange::new(at..text.len(), Mark::Pill(task::id(done, n))));
            parse_inline(rest, text, marks);
        }
        None => parse_inline(md, text, marks),
    }
}

/// `line` without the backslash that breaks it, and whether `next` goes on in its paragraph.
fn break_at_end<'a>(line: &'a str, next: Option<&&str>) -> (&'a str, bool) {
    let slashes = line.len() - line.trim_end_matches('\\').len();
    let broken = slashes % 2 == 1 && next.is_some_and(|n| !n.trim().is_empty());
    (if broken { &line[..line.len() - 1] } else { line }, broken)
}

/// How many of `lines` make a GFM table from the start: a header, a delimiter row with as many
/// cells, and the rows under them up to a blank line.
fn table_len(lines: &[&str]) -> Option<usize> {
    let [head, delim, ..] = lines else { return None };
    let plain = !head.starts_with(' ') && block_of(head).0 == Block::Paragraph;
    if !plain || !head.contains('|') || !is_delimiter(delim) || cells(head).len() != cells(delim).len() {
        return None;
    }
    Some(2 + lines[2..].iter().take_while(|l| l.contains('|') && !l.trim().is_empty()).count())
}

/// Which lines of a block are table rows. A row is a code line with a pipe in it that is marked as
/// one, or that has a marked row under it, since a header can't carry the mark itself.
pub fn table_rows(lines: &[ParagraphInfo], text: &str) -> Vec<bool> {
    // A row just started by Enter is empty until it's typed in, and still belongs to the table.
    let piped = |l: &ParagraphInfo| {
        let line = &text[l.range.clone()];
        l.block == Block::Code && (line.contains('|') || (l.soft_break && line.trim().is_empty()))
    };
    let marked = |i: usize| lines.get(i).is_some_and(|l| l.soft_break && piped(l));
    (0..lines.len()).map(|i| piped(&lines[i]) && (marked(i) || marked(i + 1))).collect()
}

/// The cells of a table row: what lies between its pipes.
fn cells(line: &str) -> Vec<&str> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split('|').collect()
}

/// `| --- | :-: |`: every cell is dashes, with optional colons for the alignment.
fn is_delimiter(line: &str) -> bool {
    line.contains('|')
        && cells(line).iter().all(|c| {
            let c = c.trim().trim_start_matches(':').trim_end_matches(':');
            !c.is_empty() && c.bytes().all(|b| b == b'-')
        })
}

/// The length of the maths `s` starts with, `$…$` or `$$…$$`, which must close on the same line.
/// A price such as `$5 and $6` isn't maths: a closing `$` follows a space, or a digit.
fn math_len(s: &str) -> Option<usize> {
    let (open, close) = if s.starts_with("$$") { (2, "$$") } else { (1, "$") };
    let body = &s[open..];
    if body.is_empty() || body.starts_with(char::is_whitespace) {
        return None;
    }
    let mut from = 0;
    while let Some(n) = body[from..].find(close) {
        let at = from + n;
        let before = &body[..at];
        let after = &body[at + close.len()..];
        if !before.is_empty() && !before.ends_with(char::is_whitespace) && !before.ends_with('\\') && !after.starts_with(|c: char| c.is_ascii_digit()) {
            return Some(open + at + close.len());
        }
        from = at + close.len();
    }
    None
}

/// The length of the footnote label `[^name]` that `s` starts with.
fn label_len(s: &str) -> Option<usize> {
    let rest = s.strip_prefix("[^")?;
    let end = rest.find(|c: char| c == ']' || c == '[' || c.is_whitespace())?;
    // `[^a](b)` is a link to the reader, not a label.
    let closed = end > 0 && rest[end..].starts_with(']') && !rest[end + 1..].starts_with('(');
    closed.then_some(2 + end + 1)
}

/// The parts of a line that are kept as they're written: maths, and footnote labels.
fn raw_spans(line: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        let len = match rest.as_bytes()[0] {
            b'$' => math_len(rest),
            b'[' => label_len(rest),
            _ => None,
        };
        match len {
            Some(len) => {
                out.push(i..i + len);
                i += len;
            }
            None => i += rest.chars().next().map_or(1, char::len_utf8),
        }
    }
    out
}

fn block_of(line: &str) -> (Block, &str) {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let body = &line[indent..];
    let level = (indent / 2).min(3) as u8;
    let hashes = body.len() - body.trim_start_matches('#').len();
    if indent == 0 && (1..=6).contains(&hashes) && body[hashes..].starts_with(' ') {
        return (Block::Heading(hashes as u8), body[hashes..].trim());
    }
    if indent == 0 && let Some(rest) = body.strip_prefix('>') {
        return (Block::Quote, rest.strip_prefix(' ').unwrap_or(rest));
    }
    if let Some(rest) = ["* ", "- ", "+ "].iter().find_map(|m| body.strip_prefix(m)).or((body == "*").then_some("")) {
        return (Block::Bullet(level), rest);
    }
    let digits = body.len() - body.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if (1..=9).contains(&digits) && let Some(rest) = body[digits..].strip_prefix(". ") {
        return (Block::Numbered(level), rest);
    }
    (Block::Paragraph, body)
}

pub fn write_body(edit: &TextEdit) -> String {
    write_lines(edit, false)
}

/// A paragraph of the entry. With no blank line between them, its list is part of it.
pub fn write_entry(edit: &TextEdit) -> String {
    write_lines(edit, true)
}

fn write_lines(edit: &TextEdit, entry: bool) -> String {
    let mut lines = edit.paragraphs();
    // Blank lines left hanging at the end of a paragraph have nothing to hold them in the file.
    let mut i = lines.len();
    while i > 0 {
        i -= 1;
        let hanging = lines[i].soft_break && lines[i].range.is_empty() && lines.get(i + 1).is_none_or(|n| !n.soft_break);
        if hanging && lines[i].block != Block::Code {
            lines.remove(i);
        }
    }
    // An item is at most one level below the one before it, or it would be nested under nothing.
    let mut room = 0u8;
    for line in &mut lines {
        room = match line.block.list_level() {
            Some(l) => {
                // A line broken inside an item stays at its level.
                let level = if line.soft_break { room.saturating_sub(1) } else { l.min(room).min(3) };
                line.block = line.block.with_level(level);
                level + 1
            }
            None => 0,
        };
    }
    // A table row is a code line marked as one, and any other code line is fenced.
    let row = table_rows(&lines, &edit.text);
    let fenced: Vec<bool> = lines.iter().zip(&row).map(|(l, &r)| l.block == Block::Code && !r).collect();
    let mut out = String::new();
    let mut numbers = [0u32; 4];
    let mut fence = String::new();
    for (i, line) in lines.iter().enumerate() {
        let text = &edit.text[line.range.clone()];
        let prev = i.checked_sub(1).map(|p| &lines[p]);
        let soft = line.soft_break && line.block != Block::Code;
        if let Some(prev) = prev {
            let intro = entry && prev.block == Block::Paragraph && !edit.text[prev.range.clone()].trim().is_empty();
            let tight = (line.block.is_list() && (prev.block.is_list() || intro)) || (fenced[i] && fenced[i - 1]) || (row[i] && row[i - 1]);
            out.push_str(if soft { "\\\n" } else if tight { "\n" } else { "\n\n" });
        }
        match line.block {
            Block::Numbered(l) if !soft => {
                let l = l.min(3) as usize;
                numbers[l] += 1;
                numbers[l + 1..].fill(0);
            }
            Block::Bullet(l) if !soft => numbers[(l.min(3) as usize)..].fill(0),
            _ if !line.block.is_list() => numbers = [0; 4],
            _ => {}
        }
        // A picture's link is written as it is, its brackets and all, on a broken line as on
        // its own.
        if line.block == Block::Paragraph && picture(text.trim()).is_some() {
            out.push_str(text.trim());
            continue;
        }
        match line.block {
            Block::Code if row[i] => {
                out.push_str(text);
                continue;
            }
            Block::Code => {
                if !(i > 0 && fenced[i - 1]) {
                    let run = (i..lines.len()).take_while(|&j| fenced[j]);
                    let longest = run.map(|j| leading(&edit.text[lines[j].range.clone()], '`')).max().unwrap_or(0);
                    fence = "`".repeat(longest.max(2) + 1);
                    out.push_str(&fence);
                    out.push('\n');
                }
                out.push_str(text);
                if !fenced.get(i + 1).copied().unwrap_or(false) {
                    out.push('\n');
                    out.push_str(&fence);
                }
                continue;
            }
            Block::Rule => {
                out.push_str("---");
                continue;
            }
            Block::Paragraph if text.trim().is_empty() && !soft => {
                if lines.get(i + 1).is_none_or(|n| !n.soft_break) {
                    out.push('\\');
                }
                continue;
            }
            Block::Heading(l) if !soft => {
                out.extend(std::iter::repeat_n('#', l.clamp(1, 6) as usize));
                out.push(' ');
            }
            Block::Quote => out.push_str("> "),
            Block::Bullet(l) => {
                out.extend(std::iter::repeat_n("  ", l.min(3) as usize));
                // A dash is a thought.
                out.push_str(if soft { "  " } else { "* " });
            }
            Block::Numbered(l) => {
                let l = l.min(3) as usize;
                out.extend(std::iter::repeat_n("  ", l));
                if soft {
                    out.push_str("  ");
                } else {
                    out.push_str(&format!("{}. ", numbers[l]));
                }
            }
            _ => {}
        }
        // A box is written only where it's read back as one: at the start of an item, or of a
        // thought's first line.
        let boxed = !soft && (line.block.is_list() || (!entry && i == 0 && line.block == Block::Paragraph));
        write_line(edit, line.range.clone(), boxed, &mut out);
    }
    // An untouched empty strand is nothing at all, not one blank paragraph.
    if edit.text.is_empty() && edit.blocks() == [Block::Paragraph] {
        out.clear();
    }
    out
}

// ---- footnotes and the drawn page ----

/// The footnotes of a page: each label's number, in the order its first reference comes, and the
/// notes that have text.
#[derive(Debug, Default, PartialEq)]
pub struct Notes {
    numbers: HashMap<String, usize>,
    /// The notes with a definition, in number order.
    pub list: Vec<Note>,
}

#[derive(Debug, PartialEq)]
pub struct Note {
    pub number: usize,
    /// The note's text as Markdown, without its label.
    pub source: String,
}

impl Notes {
    /// The footnotes in `bodies`, which are the page's blocks in the order they're on it.
    pub fn of<'a>(bodies: impl IntoIterator<Item = &'a TextEdit>) -> Notes {
        let mut refs: Vec<String> = Vec::new();
        let mut defs: HashMap<String, String> = HashMap::new();
        let mut def_order: Vec<String> = Vec::new();
        for body in bodies {
            // A body with no `[^` in it has no footnote to give or take, definitions included.
            if !body.text.contains("[^") {
                continue;
            }
            for p in body.paragraphs() {
                let text = &body.text[p.range.clone()];
                if p.block == Block::Code && !row_line(p.block, p.soft_break, text) {
                    continue;
                }
                // Both a definition and a reference start with `[^`; a paragraph without one
                // can contribute neither, whatever else it says.
                if !text.contains("[^") {
                    continue;
                }
                // A definition's own label isn't a reference, but what it says can be.
                let mut skip = 0;
                if let Some(len) = label_len(text).filter(|&n| text[n..].starts_with(": ")) {
                    let label = &text[2..len - 1];
                    if !defs.contains_key(label) {
                        let start = p.range.start + len + 2;
                        defs.insert(label.to_owned(), slice_source(body, start..p.range.end));
                        def_order.push(label.to_owned());
                    }
                    skip = len + 2;
                }
                for r in raw_spans(&text[skip..]) {
                    let span = &text[skip + r.start..skip + r.end];
                    if span.starts_with("[^") && !refs.iter().any(|l| l.as_str() == &span[2..span.len() - 1]) {
                        refs.push(span[2..span.len() - 1].to_owned());
                    }
                }
            }
        }
        let mut numbers: HashMap<String, usize> = HashMap::new();
        for label in refs.iter().chain(&def_order) {
            if !numbers.contains_key(label) {
                numbers.insert(label.clone(), numbers.len() + 1);
            }
        }
        let mut list: Vec<Note> = numbers
            .iter()
            .filter_map(|(label, &number)| defs.get(label).map(|source| Note { number, source: source.clone() }))
            .collect();
        list.sort_by_key(|n| n.number);
        Notes { numbers, list }
    }

    /// The number a footnote's label is shown with.
    pub fn number(&self, label: &str) -> Option<usize> {
        self.numbers.get(label).copied()
    }

    /// A cheap stand-in for the whole thing, for memo keys: the same notes, numbered the same,
    /// hash the same. (The map's iteration order isn't stable, so its entries are summed.)
    pub fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut sum = 0u64;
        for (label, number) in &self.numbers {
            let mut e = std::collections::hash_map::DefaultHasher::new();
            label.hash(&mut e);
            number.hash(&mut e);
            sum = sum.wrapping_add(e.finish());
        }
        sum.hash(&mut h);
        for note in &self.list {
            note.number.hash(&mut h);
            note.source.hash(&mut h);
        }
        h.finish()
    }
}

/// The Markdown of a span of a block's text.
fn slice_source(body: &TextEdit, range: Range<usize>) -> String {
    write_body(&crate::tree::slice(body, range))
}

/// A table row, which is a code line marked as one.
fn row_line(block: Block, soft: bool, text: &str) -> bool {
    block == Block::Code && soft && text.contains('|')
}

/// Whether a block has what the page draws rather than shows as typed: a table, maths or a
/// footnote.
pub fn is_rich(edit: &TextEdit) -> bool {
    edit.paragraphs().iter().any(|p| {
        let text = &edit.text[p.range.clone()];
        if p.block == Block::Code {
            row_line(p.block, p.soft_break, text)
        } else {
            // A raw span starts at a `$` or a `[^`: without either there is none to find, and
            // `contains` (a substring search) is far cheaper than scanning char by char.
            (text.contains('$') || text.contains("[^")) && !raw_spans(text).is_empty()
        }
    })
}

/// The block as Markdown for the page to draw. Its footnote labels become their numbers, and its
/// definitions are left out, as they're drawn at the foot of the page.
pub fn read_source(edit: &TextEdit, notes: &Notes) -> String {
    let mut out = String::new();
    let mut fence: Option<usize> = None;
    for line in write_body(edit).lines() {
        let inside = fence.is_some();
        fence = match fence {
            Some(open) => (!closes_fence(line, open)).then_some(open),
            None => fence_len(line),
        };
        if inside || fence.is_some() {
            out.push_str(line);
        } else if label_len(line).is_some_and(|n| line[n..].starts_with(": ")) || (line.trim().is_empty() && (out.is_empty() || out.ends_with("\n\n"))) {
            // A definition goes, and the space above it with it.
            continue;
        } else {
            out.push_str(&superscripts(line, notes));
        }
        out.push('\n');
    }
    out.trim_end().to_owned()
}

/// `line` with each footnote label in it written as its number, raised.
fn superscripts(line: &str, notes: &Notes) -> String {
    const RAISED: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    let mut out = String::new();
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        if rest.starts_with('$') && let Some(n) = math_len(rest) {
            out.push_str(&rest[..n]);
            i += n;
        } else if let Some(n) = label_len(rest)
            && let Some(number) = notes.number(&rest[2..n - 1])
        {
            out.extend(number.to_string().chars().map(|c| RAISED[c as usize - '0' as usize]));
            i += n;
        } else {
            let c = rest.chars().next().expect("a character");
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

// ---- inline ----

const ESCAPED: &[char] = &['\\', '*', '_', '`', '~', '[', ']', '<'];

/// A line's words, with its boxes. A box is written `[ ]` where `boxed` says one can be, and
/// anywhere else as the brackets it stands for, so it reads back as text.
fn write_line(edit: &TextEdit, range: std::ops::Range<usize>, boxed: bool, out: &mut String) {
    let mut pills: Vec<(std::ops::Range<usize>, &str)> = edit.pills().filter(|(r, _)| range.start <= r.start && r.end <= range.end).collect();
    pills.sort_by_key(|(r, _)| r.start);
    let mut at = range.start;
    for (pill, id) in pills {
        write_inline(edit, at..pill.start, at == range.start, out);
        match task::done(id) {
            Some(done) if boxed && pill.start == range.start => {
                out.push_str(task::text(done));
                // A box is only a box with a space after it, so words that follow it get one.
                if edit.text[pill.end..range.end].starts_with(|c: char| !c.is_whitespace()) {
                    out.push(' ');
                }
            }
            Some(done) => escape(task::text(done), Here { at: 0, line_start: false, text: "", edges: &[], raw: &[], escape_dollars: false }, out),
            None => escape(&edit.text[pill.clone()], Here { at: 0, line_start: false, text: "", edges: &[], raw: &[], escape_dollars: false }, out),
        }
        at = pill.end;
    }
    write_inline(edit, at..range.end, at == range.start, out);
}

/// Formatting that has opened but not closed: the mark, how it's written, and where it starts.
struct Open {
    mark: Mark,
    fence: &'static str,
    at: usize,
}

fn parse_inline(md: &str, text: &mut String, marks: &mut Vec<MarkRange>) {
    let mut open: Vec<Open> = Vec::new();
    let mut rest = md;
    let base = text.len();
    while let Some(c) = rest.chars().next() {
        if c == '\\' && let Some(next) = rest[1..].chars().next() && next.is_ascii_punctuation() {
            text.push(next);
            rest = &rest[2..];
            continue;
        }
        // Maths and footnote labels are kept as typed, so nothing inside them is read as markup.
        let kept = match c {
            '$' => math_len(rest),
            '[' => label_len(rest),
            _ => None,
        };
        if let Some(len) = kept {
            text.push_str(&rest[..len]);
            rest = &rest[len..];
            continue;
        }
        if let Some((len, inner, mark)) = span_at(rest) {
            let start = text.len();
            if mark == Mark::Code || is_wiki(&mark) {
                text.push_str(inner);
            } else {
                parse_inline(inner, text, marks);
            }
            if text.len() > start {
                marks.push(MarkRange::new(start..text.len(), mark));
            }
            rest = &rest[len..];
            continue;
        }
        let source_before = md[..md.len() - rest.len()].chars().next_back();
        if let Some(i) = open.iter().rposition(|o| closes(o, rest, source_before, text.len())) {
            let o = open.remove(i);
            // Whatever opened inside and never closed was only punctuation.
            let mut inner = open.split_off(i);
            while let Some(stray) = inner.pop() {
                put_back(&stray, text, marks);
            }
            marks.push(MarkRange::new(o.at..text.len(), o.mark));
            rest = &rest[if o.fence == "<u>" { 4 } else { o.fence.len() }..];
            continue;
        }
        if let Some((fence, mark)) = opens(rest, source_before) {
            open.push(Open { mark, fence, at: text.len() });
            rest = &rest[fence.len()..];
            continue;
        }
        text.push(c);
        rest = &rest[c.len_utf8()..];
    }
    while let Some(stray) = open.pop() {
        put_back(&stray, text, marks);
    }
    debug_assert!(text.len() >= base);
}

const FENCES: [(&str, Mark); 6] = [
    ("<u>", Mark::Underline),
    ("**", Mark::Bold),
    ("~~", Mark::Strike),
    ("*", Mark::Italic),
    ("_", Mark::Italic),
    ("==", Mark::Color(String::new())),
];

fn opens(rest: &str, before: Option<char>) -> Option<(&'static str, Mark)> {
    let (fence, mark) = FENCES.into_iter().find(|(f, _)| rest.starts_with(f))?;
    let after = rest[fence.len()..].chars().next()?;
    let blocked = fence != "<u>" && after.is_whitespace() || fence == "_" && before.is_some_and(char::is_alphanumeric);
    let mark = if fence == "==" { highlight() } else { mark };
    (!blocked).then_some((fence, mark))
}

fn closes(o: &Open, rest: &str, before: Option<char>, len: usize) -> bool {
    if o.at == len {
        return false;
    }
    if o.fence == "<u>" {
        return rest.starts_with("</u>");
    }
    let Some(after) = rest.strip_prefix(o.fence) else { return false };
    // A lone `*` inside `**bold**` doesn't belong to either pair of stars around it.
    let halved = o.fence == "*" && leading(rest, '*') == 2;
    !before.is_some_and(char::is_whitespace) && !halved && !(o.fence == "_" && after.starts_with(char::is_alphanumeric))
}

fn put_back(o: &Open, text: &mut String, marks: &mut [MarkRange]) {
    text.insert_str(o.at, o.fence);
    for m in marks {
        if m.start >= o.at {
            m.start += o.fence.len();
        }
        if m.end > o.at {
            m.end += o.fence.len();
        }
    }
}

/// The code or link `s` starts with: its whole length, what's inside, and its mark.
fn span_at(s: &str) -> Option<(usize, &str, Mark)> {
    if s.starts_with('`') {
        // A run of backticks closes at the next run of the same length.
        let ticks = leading(s, '`');
        let mut at = ticks;
        while let Some(n) = s[at..].find('`') {
            let close = at + n;
            let run = leading(&s[close..], '`');
            if run == ticks {
                let inner = &s[ticks..close];
                let padded = inner.len() > 2 && inner.starts_with(' ') && inner.ends_with(' ') && inner.contains('`');
                let inner = if padded { &inner[1..inner.len() - 1] } else { inner };
                return (!inner.is_empty()).then_some((close + ticks, inner, Mark::Code));
            }
            at = close + run;
        }
        return None;
    }
    if let Some(len) = wiki_len(s) {
        return Some((len, &s[..len], Mark::Link(WIKI.into())));
    }
    if s.starts_with('[') {
        let close = closing_bracket(s)?;
        let target = s[close + 1..].strip_prefix('(')?;
        let end = target.find(')')?;
        let url = target[..end].trim();
        if close > 1 && !url.is_empty() {
            return Some((close + 2 + end + 1, &s[1..close], Mark::Link(url.replace("%29", ")"))));
        }
    }
    None
}

fn closing_bracket(s: &str) -> Option<usize> {
    let mut depth = 0;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Writes outermost to innermost; code is innermost because nothing inside it is parsed.
/// Every kind has its own rank, so the order marks are written in never depends on the
/// order they happen to be stored in.
fn rank(mark: &Mark) -> u8 {
    match mark {
        Mark::Link(_) => 0,
        Mark::Underline => 1,
        Mark::Bold => 2,
        m if is_highlight(m) => 3,
        Mark::Strike => 4,
        Mark::Italic => 5,
        Mark::Code => 6,
        _ => 7,
    }
}

/// The words of `range`, which start a line when `start` is set: its leading space goes, as Markdown
/// ignores it there.
fn write_inline(edit: &TextEdit, range: std::ops::Range<usize>, start: bool, out: &mut String) {
    let text = &edit.text;
    let line = &text[range.clone()];
    let range = if start { range.end - line.trim_start().len()..range.end } else { range };
    // Emphasis can't open or close against a space, so marks are written around the words only.
    let mut marks: Vec<(usize, usize, &Mark)> = edit
        .marks()
        .iter()
        .filter(|m| rank(&m.mark) < 7)
        .filter_map(|m| {
            let (a, b) = (m.start.max(range.start), m.end.min(range.end));
            let s = text.get(a..b)?;
            if m.mark == Mark::Code {
                return (a < b).then_some((a, b, &m.mark));
            }
            let a2 = a + (s.len() - s.trim_start().len());
            let b2 = b - (s.len() - s.trim_end().len());
            (a2 < b2).then_some((a2, b2, &m.mark))
        })
        .collect();
    marks.sort_by_key(|m| rank(m.2));

    let mut cuts: Vec<usize> = marks.iter().flat_map(|m| [m.0, m.1]).chain([range.start, range.end]).collect();
    cuts.sort_unstable();
    cuts.dedup();
    // Maths and labels are written as typed only when no formatting starts or ends inside them,
    // since the reader sees the markup and would otherwise find a different span.
    let raw: Vec<Range<usize>> = raw_spans(&text[range.clone()])
        .into_iter()
        .map(|r| r.start + range.start..r.end + range.start)
        .filter(|r| !cuts.iter().any(|&c| r.start < c && c < r.end))
        .collect();
    // A dollar sign that could open or close maths is escaped unless it's kept. Formatting written
    // beside one can change where it pairs, so it's escaped too when a mark starts or ends by it.
    let dollars: Vec<usize> = text[range.clone()].match_indices('$').map(|(i, _)| range.start + i).collect();
    let maths = dollars.iter().any(|&p| math_len(&text[p..range.end]).is_some());
    let marked = dollars.iter().any(|p| marks.iter().any(|m| m.0 == *p || m.1 == *p || m.0 == p + 1 || m.1 == p + 1));
    let escape_dollars = dollars.len() >= 2 && (maths || marked);

    // Pieces of one formatting each, with the space at their edges split off.
    let mut pieces: Vec<(usize, usize)> = Vec::new();
    for w in cuts.windows(2) {
        if marks.iter().any(|m| *m.2 == Mark::Code && m.0 <= w[0] && w[1] <= m.1) {
            pieces.push((w[0], w[1]));
            continue;
        }
        let s = &text[w[0]..w[1]];
        let a = w[0] + (s.len() - s.trim_start().len());
        let b = w[0] + s.trim_end().len().max(a - w[0]);
        pieces.extend([(w[0], a), (a, b), (b, w[1])].into_iter().filter(|p| p.0 < p.1));
    }
    let covering = |p: (usize, usize)| -> Vec<&Mark> { marks.iter().filter(|m| m.0 <= p.0 && p.1 <= m.1).map(|m| m.2).collect() };

    let line_start = out.len();
    // Where highlights start and end, which an `=` beside one has to be escaped for.
    let edges: Vec<usize> = marks.iter().filter(|m| is_highlight(m.2)).flat_map(|m| [m.0, m.1]).collect();
    let mut open: Vec<&Mark> = Vec::new();
    for (i, &piece) in pieces.iter().enumerate() {
        let mut want = covering(piece);
        if text[piece.0..piece.1].trim().is_empty() && !want.contains(&&Mark::Code) {
            // Emphasis runs across a space only when it's open on both sides of it.
            let next = pieces.get(i + 1).map(|&p| covering(p)).unwrap_or_default();
            let shared = want.iter().zip(&open).zip(&next).take_while(|((a, b), c)| a == b && a == c).count();
            want = want.into_iter().enumerate().filter(|(i, m)| *i < shared || rank(m) < 2).map(|(_, m)| m).collect();
        }
        let keep = open.iter().zip(&want).take_while(|(a, b)| a == b).count();
        for mark in open.drain(keep..).rev() {
            close_mark(mark, out);
        }
        for mark in &want[keep..] {
            out.push_str(match mark {
                Mark::Link(url) if url == WIKI => "",
                Mark::Link(_) => "[",
                Mark::Underline => "<u>",
                Mark::Bold => "**",
                Mark::Strike => "~~",
                Mark::Italic => "*",
                m if is_highlight(m) => "==",
                _ => "",
            });
        }
        open = want;
        let at = piece.0;
        let piece = &text[piece.0..piece.1];
        if open.iter().any(|m| is_wiki(m)) {
            out.push_str(piece);
        } else if open.last() == Some(&&Mark::Code) {
            let longest = piece.split(|c| c != '`').map(str::len).max().unwrap_or(0);
            let ticks = "`".repeat(longest + 1);
            let pad = if longest > 0 { " " } else { "" };
            out.push_str(&format!("{ticks}{pad}{piece}{pad}{ticks}"));
        } else {
            let here = Here { at, line_start: start && out.len() == line_start, text, edges: &edges, raw: &raw, escape_dollars };
            escape(piece, here, out);
        }
    }
    for mark in open.drain(..).rev() {
        close_mark(mark, out);
    }
}

fn close_mark(mark: &Mark, out: &mut String) {
    match mark {
        Mark::Link(url) if url == WIKI => {}
        Mark::Link(url) => out.push_str(&format!("]({})", url.replace(')', "%29"))),
        Mark::Underline => out.push_str("</u>"),
        Mark::Bold => out.push_str("**"),
        Mark::Strike => out.push_str("~~"),
        Mark::Italic => out.push('*'),
        m if is_highlight(m) => out.push_str("=="),
        _ => {}
    }
}

/// Where a piece of writing is, and which signs in it must be written as they are.
struct Here<'a> {
    /// Where the piece begins in the block.
    at: usize,
    /// Whether it begins a line, where a word could read as a heading, quote, list or rule.
    line_start: bool,
    text: &'a str,
    /// Where highlights start and end, which an `=` beside one has to be escaped for.
    edges: &'a [usize],
    /// Maths and footnote labels, which are written as they are.
    raw: &'a [Range<usize>],
    /// Whether a `$` could open or close maths, and so has to be escaped.
    escape_dollars: bool,
}

/// `s` escaped. An `=` is escaped when it's beside another, or beside where a highlight starts or
/// ends, so it can't be read as one of its fences.
fn escape(s: &str, here: Here<'_>, out: &mut String) {
    let Here { at, line_start, text, edges, raw, escape_dollars } = here;
    // Words that would read as a heading, quote, list or rule at the start of a line.
    let mut skip = 0;
    if line_start {
        let digits = s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0 && s[digits..].starts_with('.') {
            out.push_str(&s[..digits]);
            out.push_str("\\.");
            skip = digits + 1;
        } else if s.starts_with(['#', '>', '-', '+']) {
            out.push('\\');
            out.push_str(&s[..1]);
            skip = 1;
        }
    }
    let rest = &s[skip..];
    for (i, c) in rest.char_indices() {
        // `snake_case` reads fine as it is; only an underscore at a word's edge needs escaping.
        let in_word = c == '_'
            && rest[..i].ends_with(char::is_alphanumeric)
            && rest[i + 1..].starts_with(char::is_alphanumeric);
        let p = at + skip + i;
        let eq = |q: usize| text.as_bytes().get(q) == Some(&b'=');
        let beside = c == '=' && (p > 0 && eq(p - 1) || eq(p + 1) || edges.contains(&p) || edges.contains(&(p + 1)));
        // Maths and footnote labels are written as they are.
        let kept = raw.iter().any(|r| r.contains(&p));
        if c == '$' {
            if escape_dollars && !kept {
                out.push('\\');
            }
        } else if (ESCAPED.contains(&c) && !in_word && !kept) || beside {
            out.push('\\');
        }
        out.push(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewrite(source: &str) -> String {
        let strands = parse(source);
        write(strands.iter().map(|s| (s.id.as_str(), s.title.as_str(), &s.body)))
    }

    /// `source` is already in the form Whorl writes, so a round trip leaves it alone.
    #[track_caller]
    fn stable(source: &str) {
        assert_eq!(rewrite(source), source);
    }

    #[test]
    fn a_branching_file_round_trips() {
        stable(
            "# The Lamp\n\nShe climbed as [every keeper](~keepers) had.\n\nThe [sea](keepers~) was flat.\n\n\
             ~~ keepers: The ones before\n\nThere were *nine*.\n\n~~ loose\n\nNobody links here.\n",
        );
    }

    #[test]
    fn every_block_round_trips() {
        stable(
            "## Two\n\nPlain.\n\n> Quoted\n\n> Again\n\n* one\n  * nested\n* two\n\nBetween.\n\n1. first\n2. second\n\n\
             ---\n\n```\nlet x = \"~~ not: a strand\";\n\n# not a heading\n```\n\n\\\n\nAfter a blank.\n",
        );
    }

    #[test]
    fn every_mark_round_trips() {
        stable("**bold** *italic* ~~gone~~ <u>under</u> `code` [web](https://example.com/a_b)\n");
        stable("[**bold *both* bold**](~x) and ***all***\n");
        stable("a `` `tick` `` b\n");
    }

    #[test]
    fn bold_and_highlight_nest_the_same_way_every_time() {
        // Bold is written outside a highlight, whichever way they were nested to begin with:
        // the marks' stored order must not change what a save writes.
        stable("**==both==**\n");
        assert_eq!(rewrite("==**both**==\n"), "**==both==**\n");
    }

    #[test]
    fn soft_breaks_stay_in_their_paragraph() {
        stable("Roses\\\nViolets\\\nSugar\n\nNext\n");
        stable("> Roses\\\n> Violets\n\n* one\\\n  more\n* two\n");
        assert_eq!(parse("a\\\nb\n")[0].body.soft_breaks(), [1]);
    }

    #[test]
    fn a_picture_after_a_soft_break_is_a_picture() {
        // A picture line after a `\` break was read inline, as `!alt` with a link: a picture
        // only after a save, and not at all with an empty alt, whose link has nothing to sit on.
        stable("\\\n![alt text](Attachments/x.png)\n");
        stable("\\\n![](Attachments/x.png)\n");
        stable("words\\\n![alt text](Attachments/x.png)\n");
    }

    #[test]
    fn typed_punctuation_survives() {
        for text in [
            "# not a heading", "- not a list", "* not a list", "*", "1. not a list", "> not a quote", "~~ not: a strand", "---", "***",
            "2 * 3 * 4", "a_b_c _d_", "[x](y)", "back\\slash", "ends in \\", "`tick", "<u>", "\\", "```", "~~gone~~",
        ] {
            let edit = TextEdit::new(text).rich();
            let file = write([(TRUNK, "", &edit)]);
            let back = parse(&file);
            assert_eq!(back.len(), 1, "{file:?}");
            assert_eq!(back[0].body.text, text, "{file:?}");
            assert!(back[0].body.marks().is_empty(), "{file:?}");
            assert_eq!(back[0].body.blocks(), [Block::Paragraph], "{file:?}");
        }
    }

    #[test]
    fn overlapping_marks_survive() {
        let marks = vec![MarkRange::new(0..7, Mark::Bold), MarkRange::new(4..11, Mark::Italic)];
        let edit = TextEdit::from_parts("one two three", marks, vec![Block::Paragraph]);
        let back = parse(&write([(TRUNK, "", &edit)]));
        assert_eq!(back[0].body.text, "one two three");
        // The space where bold ends and italic goes on may lose its italic; the words don't.
        assert_eq!(back[0].body.marks()[0], edit.marks()[0]);
        let italic: Vec<_> = back[0].body.marks()[1..].iter().map(|m| &back[0].body.text[m.range()]).collect();
        assert_eq!(italic, ["two", "thr"]);
    }

    #[test]
    fn wrapped_markdown_joins_into_one_paragraph() {
        assert_eq!(parse("one\ntwo\n\nthree")[0].body.text, "one two\nthree");
    }

    #[test]
    fn repeated_ids_are_told_apart() {
        let ids: Vec<_> = parse("~~ a\n\n~~ a\n\n~~ a\n").into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["", "a", "a-2", "a-3"]);
    }

    #[test]
    fn wikilink_titles_are_what_they_point_at() {
        assert_eq!(wiki_titles("See [[Bakery]] and [[Walks|the walks]], [[Notes#Top]]."), ["Bakery", "Walks", "Notes"]);
        // Empty ones and ones over a line break are not links; the spaces around a title aren't part of it.
        assert_eq!(wiki_titles("[[]] [[broken\nlink]] [[ Spaced ]]"), ["Spaced"]);
        assert!(wiki_titles("no links, [[only one bracket]").is_empty());
        assert!(wiki_titles("[[|only an alias]]").is_empty());
        assert_eq!(wiki_titles("[[a]] [[a]]"), ["a", "a"]);
    }

    #[test]
    fn anchors() {
        assert_eq!(Anchor::of("~x"), Anchor::Leave("x"));
        assert_eq!(Anchor::of("x~"), Anchor::Rejoin("x"));
        assert_eq!(Anchor::of("https://a.b/~x"), Anchor::Web("https://a.b/~x"));
        assert_eq!(new_id("The Old Lamp!", |_| false), "the-old-lamp");
        assert_eq!(new_id("—", |_| false), "tangent");
    }

    /// Damaged or hand-typed input may be read oddly, but never panics, and settles after one save.
    #[test]
    fn any_input_is_read_without_panicking_and_then_stays_put() {
        let pieces = [
            "*", "**", "_", "`", "``", "~~", "~~ a: b\n", "[", "](", ")", "\\", "\n", "\n\n", "> ", "- ", "1. ", "  ", "# ", "é", "a", " ",
            "<u>", "</u>", "```\n", "---\n", "(~a)", "字",
        ];
        let mut seed = 7u64;
        for _ in 0..20_000 {
            let mut source = String::new();
            for _ in 0..12 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                source.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
            }
            let first = parse(&source);
            let second = parse(&write(first.iter().map(|s| (s.id.as_str(), s.title.as_str(), &s.body))));
            // Space at a line's ends means nothing in Markdown, so it isn't kept.
            let lines = |t: &str| t.trim().lines().map(|l| l.trim().to_owned()).collect::<Vec<_>>();
            let words = |s: &[Strand]| s.iter().map(|s| (s.id.clone(), lines(&s.body.text))).collect::<Vec<_>>();
            assert_eq!(words(&first), words(&second), "{source:?}");
        }
    }
}
