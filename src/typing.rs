//! What typing does beyond inserting letters: Markdown turns into formatting as it's typed, and
//! plain quotes, dashes and dots turn into the ones a typesetter would use. Each change is its
//! own undo step, so Ctrl+Z brings back exactly what was typed: `raw` is told of the text as it
//! stood before the change.

use rune::{Block, Key, KeyEvent, Mark, TextEdit};

use crate::format;
use crate::format::highlight;
use crate::task;

/// Takes a key before the editor does. True when it has been dealt with. `item` is whether the
/// block's line is a list item, where `[ ]` makes a box.
pub fn key(edit: &mut TextEdit, ev: &KeyEvent, item: bool, raw: &mut dyn FnMut(&TextEdit)) -> bool {
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo || edit.is_composing() || edit.has_extra_carets() {
        return false;
    }
    let typed = match &ev.key {
        Key::Text(t) => t.as_str(),
        Key::Enter if !ev.mods.shift => "\n",
        _ => return false,
    };
    end_link(edit);
    if edit.anchor != edit.focus || edit.active_block() == Block::Code || edit.has_mark(&Mark::Code) {
        return false;
    }
    // Letters typed at the very start of a line go after its box, which is the first thing on it.
    if matches!(ev.key, Key::Text(_)) {
        let start = edit.line_range(edit.line_of_byte(edit.focus)).start;
        let after = edit.pills().find(|(r, _)| r.start == start).map(|(r, _)| r.end);
        if let (Some(end), true) = (after, edit.focus == start) {
            edit.set_caret(end);
        }
    }
    let at = edit.focus;
    let start = edit.line_range(edit.line_of_byte(at)).start;
    let line = edit.text[start..at].to_owned();
    match typed {
        " " if item && matches!(line.as_str(), "[ ]" | "[x]" | "[X]") => task(edit, &line, start, at, raw),
        " " | "\n" => block(edit, typed, &line, start, at, raw),
        "\"" | "'" => {
            let opens = line.chars().next_back().is_none_or(|c| c.is_whitespace() || "([{—–“‘".contains(c));
            let curly = match (typed, opens) {
                ("\"", true) => "“",
                ("\"", false) => "”",
                (_, true) => "‘",
                _ => "’",
            };
            swap(edit, typed, at, curly, raw)
        }
        // A line of only dashes is on its way to being a rule.
        "-" if line.ends_with('-') && !line.trim_matches('-').is_empty() => swap(edit, "-", at - 1, "—", raw),
        "." if line.ends_with("..") && !line.ends_with("...") => swap(edit, ".", at - 2, "…", raw),
        "*" | "_" | "`" | "~" | "=" => inline(edit, typed, &line, start, raw),
        _ => false,
    }
}

/// Text typed right after a link is ordinary text, as it is in every word processor.
pub fn end_link(edit: &mut TextEdit) {
    let at = edit.focus;
    if edit.anchor == at && edit.active_link().is_some() && edit.marks().iter().any(|m| m.end == at && m.mark.link_url().is_some()) {
        edit.set_link(None);
    }
}

/// Inserts `typed`, then replaces everything from `from` with `with` as a second step.
fn swap(edit: &mut TextEdit, typed: &str, from: usize, with: &str, raw: &mut dyn FnMut(&TextEdit)) -> bool {
    edit.insert_user(typed);
    raw(edit);
    let end = edit.focus;
    edit.break_history_group();
    edit.undo_group(|e| {
        e.set_selection(from, end);
        e.insert(with);
    });
    true
}

/// `[ ]` or `[x]` and a space, at the start of an item: the brackets become a box, and the space
/// goes after it.
fn task(edit: &mut TextEdit, line: &str, start: usize, at: usize, raw: &mut dyn FnMut(&TextEdit)) -> bool {
    raw(edit);
    edit.break_history_group();
    let done = line != "[ ]";
    let id = task::id(done, task::next(edit.pills().map(|(_, id)| id)));
    edit.undo_group(|e| {
        e.set_selection(start, at);
        e.insert_pill(id, task::shown(done));
        e.insert_user(" ");
    });
    true
}

fn block(edit: &mut TextEdit, typed: &str, line: &str, start: usize, at: usize, raw: &mut dyn FnMut(&TextEdit)) -> bool {
    if edit.active_block() != Block::Paragraph {
        return false;
    }
    let block = match (typed, line) {
        (" ", "#") => Block::Heading(1),
        (" ", "##") => Block::Heading(2),
        (" ", "###") => Block::Heading(3),
        (" ", "1.") => Block::Numbered(0),
        (" ", "-" | "*" | "+") => Block::Bullet(0),
        (" ", ">") => Block::Quote,
        ("\n", "```") => Block::Code,
        ("\n", "---" | "***") => Block::Rule,
        _ => return false,
    };
    raw(edit);
    edit.break_history_group();
    let n = edit.line_of_byte(at) as u32;
    edit.undo_group(|e| {
        // It's no longer a line of the paragraph above, and the next isn't a line of it.
        e.set_soft_breaks(e.soft_breaks().iter().copied().filter(|&l| l != n && l != n + 1).collect());
        e.set_selection(start, at);
        e.insert("");
        if block == Block::Rule { e.insert_rule() } else { e.set_block(block) }
    });
    true
}

/// `**bold*` plus the last star becomes bold.
fn inline(edit: &mut TextEdit, typed: &str, line: &str, start: usize, raw: &mut dyn FnMut(&TextEdit)) -> bool {
    let full = format!("{line}{typed}");
    let fences = [("**", Mark::Bold), ("~~", Mark::Strike), ("`", Mark::Code), ("*", Mark::Italic), ("_", Mark::Italic), ("==", highlight())];
    for (fence, mark) in fences {
        let Some(body) = full.strip_suffix(fence) else { continue };
        let c = fence.as_bytes()[0] as char;
        let Some(open) = body.rfind(fence) else { continue };
        let words = &body[open + fence.len()..];
        let before = &body[..open];
        let word_before = c == '_' && before.ends_with(char::is_alphanumeric);
        if words.trim() != words || words.is_empty() || before.ends_with(c) || body.ends_with(c) || word_before {
            continue;
        }
        let (a, b) = (start + open, start + body.len());
        edit.insert_user(typed);
        raw(edit);
        let end = edit.focus;
        edit.break_history_group();
        edit.undo_group(|e| {
            e.set_selection(b, end);
            e.insert("");
            e.set_selection(a, a + fence.len());
            e.insert("");
            e.set_selection(a, b - fence.len());
            e.set_mark(mark.clone());
            e.set_caret(b - fence.len());
        });
        // The next letter is outside the formatting that just closed.
        edit.remove_mark(&mark);
        return true;
    }
    false
}

// ---- tables ----

/// Whether the caret is in a table row.
pub fn in_table(edit: &TextEdit) -> bool {
    row_at(edit, edit.line_of_byte(edit.focus))
}

fn row_at(edit: &TextEdit, line: usize) -> bool {
    format::table_rows(&edit.paragraphs(), &edit.text).get(line).copied().unwrap_or(false)
}

/// Whether `line` is a table's header, the row that isn't marked and has the delimiter under it.
fn header_at(edit: &TextEdit, line: usize) -> bool {
    row_at(edit, line) && !edit.soft_breaks().contains(&(line as u32))
}

/// Enter in a table starts another row under the caret's, or on an empty row ends the table.
pub fn table_enter(edit: &mut TextEdit) {
    let mut line = edit.line_of_byte(edit.focus);
    // Enter on the header adds below the delimiter row, which has to stay under it.
    if header_at(edit, line) {
        line += 1;
    }
    let range = edit.line_range(line);
    if edit.text[range.clone()].trim().is_empty() {
        let mut soft = edit.soft_breaks().to_vec();
        soft.retain(|&l| l as usize != line);
        edit.set_soft_breaks(soft);
        edit.set_block(Block::Paragraph);
        return;
    }
    edit.set_caret(range.end);
    edit.insert("\n");
    let mut soft = edit.soft_breaks().to_vec();
    soft.push(line as u32 + 1);
    soft.sort_unstable();
    soft.dedup();
    edit.set_soft_breaks(soft);
    edit.set_block(Block::Code);
}

/// Tab moves to the next cell of a table, or back to the one before with Shift.
pub fn table_tab(edit: &mut TextEdit, back: bool) {
    let line = edit.line_of_byte(edit.focus);
    let range = edit.line_range(line);
    let starts = cell_starts(&edit.text[range.clone()]);
    let at = edit.focus - range.start;
    // None is before the first cell, where the caret is when it's in a row's lead-in.
    let cur = starts.iter().rposition(|&s| s <= at);
    let to = if back {
        match cur {
            Some(k) if k > 0 => Some((line, starts[k - 1])),
            _ => (line > 0 && row_at(edit, line - 1)).then(|| last_cell(edit, line - 1)).flatten(),
        }
    } else {
        let within = match cur {
            None => starts.first(),
            Some(k) => starts.get(k + 1),
        };
        within.map(|&s| (line, s)).or_else(|| (row_at(edit, line + 1)).then(|| first_cell(edit, line + 1)).flatten())
    };
    if let Some((line, s)) = to {
        let start = edit.line_range(line).start;
        edit.set_caret(start + s);
    }
}

fn first_cell(edit: &TextEdit, line: usize) -> Option<(usize, usize)> {
    cell_starts(&edit.text[edit.line_range(line)]).first().map(|&s| (line, s))
}

fn last_cell(edit: &TextEdit, line: usize) -> Option<(usize, usize)> {
    cell_starts(&edit.text[edit.line_range(line)]).last().map(|&s| (line, s))
}

/// Where each cell of a row starts, as an offset into it.
fn cell_starts(row: &str) -> Vec<usize> {
    let after = |p: usize| if row[p..].starts_with(' ') { p + 1 } else { p };
    let lead = row.len() - row.trim_start().len();
    let mut at = lead;
    let mut starts = Vec::new();
    if row[at..].starts_with('|') {
        at += 1;
        starts.push(after(at));
    } else {
        starts.push(lead);
    }
    while let Some(n) = row[at..].find('|') {
        at += n + 1;
        starts.push(after(at));
    }
    starts.retain(|&s| s < row.len());
    starts
}

/// A table of two columns, with its header under the caret's line, which is left empty or moved
/// down, and the caret in the first cell.
pub fn insert_table(edit: &mut TextEdit) {
    if edit.active_block() == Block::Code && !in_table(edit) {
        return;
    }
    let rows = ["|  |  |", "| --- | --- |", "|  |  |"];
    let line = edit.line_of_byte(edit.focus);
    if !edit.text[edit.line_range(line)].trim().is_empty() {
        let end = edit.line_range(line).end;
        edit.set_caret(end);
        edit.insert("\n");
    }
    let first = edit.line_of_byte(edit.focus);
    let at = edit.line_range(first).start;
    edit.set_caret(at);
    edit.insert(&rows.join("\n"));
    let mut soft = edit.soft_breaks().to_vec();
    soft.extend((1..rows.len() as u32).map(|k| first as u32 + k));
    soft.sort_unstable();
    soft.dedup();
    edit.set_soft_breaks(soft);
    for k in 0..rows.len() {
        let start = edit.line_range(first + k).start;
        edit.set_caret(start);
        edit.set_block(Block::Code);
    }
    edit.set_caret(edit.line_range(first).start + 2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    fn type_into(edit: &mut TextEdit, s: &str) {
        edit.set_return_inserts_newline(true);
        for c in s.chars() {
            let k = if c == '\n' { Key::Enter } else { Key::Text(c.to_string()) };
            let ev = KeyEvent { key: k, mods: Mods::default() };
            if !key(edit, &ev, false, &mut |_| ()) {
                edit.key(&ev, None);
            }
        }
    }

    fn typed(s: &str) -> TextEdit {
        let mut edit = TextEdit::new("").rich();
        type_into(&mut edit, s);
        edit
    }

    #[test]
    fn punctuation_is_set_properly() {
        assert_eq!(typed("\"It's fine,\" she said--mostly...").text, "“It’s fine,” she said—mostly…");
    }

    #[test]
    fn markdown_becomes_formatting() {
        let e = typed("a **b c** d *e* f_g_h `x`");
        assert_eq!(e.text, "a b c d e f_g_h x");
        let marks: Vec<_> = e.marks().iter().map(|m| (&e.text[m.range()], m.mark.clone())).collect();
        assert_eq!(marks, [("b c", Mark::Bold), ("e", Mark::Italic), ("x", Mark::Code)]);
    }

    #[test]
    fn line_starts_become_blocks() {
        let e = typed("## Two\nplain\n> said");
        assert_eq!(e.text, "Two\nplain\nsaid");
        assert_eq!(e.blocks(), [Block::Heading(2), Block::Paragraph, Block::Quote]);
        let e = typed("a\n---\nb");
        assert_eq!(e.blocks(), [Block::Paragraph, Block::Rule, Block::Paragraph]);
        assert!(e.text.ends_with('b'));
    }

    #[test]
    fn undo_gives_back_what_was_typed() {
        let mut e = typed("so--");
        assert_eq!(e.text, "so—");
        e.undo();
        assert_eq!(e.text, "so--");
    }

    #[test]
    fn typing_after_a_link_is_not_part_of_it() {
        let mut e = TextEdit::new("lamp").rich();
        e.set_selection(0, 4);
        e.set_link(Some("~lamp"));
        e.set_caret(4);
        type_into(&mut e, " x");
        assert_eq!(e.marks()[0].range(), 0..4);
    }
}
