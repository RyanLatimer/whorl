//! Checkboxes. `[ ]` and `[x]` at the start of a list item, or of a thought's first line, are held
//! in the text as one pill, so the caret steps over the box, deleting takes it whole, and a click
//! on it ticks it. The pill's id says whether the box is ticked and tells it apart from the others
//! in its block.

use rune::TextEdit;

/// The id of a box, ticked or not, the `n`th in its block.
pub fn id(done: bool, n: usize) -> String {
    format!("task-{}-{n}", if done { "done" } else { "open" })
}

/// Whether the pill `id` is a box, and if so whether it's ticked.
pub fn done(id: &str) -> Option<bool> {
    if id.starts_with("task-done-") {
        Some(true)
    } else if id.starts_with("task-open-") {
        Some(false)
    } else {
        None
    }
}

/// How the box is written in a file.
pub fn text(done: bool) -> &'static str {
    if done { "[x]" } else { "[ ]" }
}

/// How the box is drawn: a box, ticked or not.
pub fn shown(done: bool) -> &'static str {
    if done { "\u{2611}" } else { "\u{2610}" }
}

/// The number for a new box, past every box already in the block with the ids given.
pub fn next<'a>(ids: impl Iterator<Item = &'a str>) -> usize {
    ids.filter_map(|id| id.rsplit('-').next()?.parse::<usize>().ok()).max().map_or(0, |n| n + 1)
}

/// `[ ]` or `[x]` at the start of `md`, and what follows it. A box needs a space or the end after it.
pub fn split(md: &str) -> Option<(bool, &str)> {
    [("[ ]", false), ("[x]", true), ("[X]", true)].into_iter().find_map(|(text, done)| {
        let rest = md.strip_prefix(text)?;
        (rest.is_empty() || rest.starts_with(' ')).then_some((done, rest))
    })
}

/// Whether a line is nothing but a box, and whatever space comes with it.
pub fn is_box_only(line: &str) -> bool {
    let line = line.trim();
    if let Some((done, rest)) = split(line) {
        return rest.trim().is_empty() || rest.trim() == shown(done);
    }
    [shown(false), shown(true)].contains(&line)
}

/// Ticks or unticks the box `id` in `edit`: its brackets change and its id flips. It's one change,
/// so one undo step for the caller.
pub fn toggle(edit: &mut TextEdit, id: &str) {
    let Some(done) = done(id) else { return };
    let Some(range) = edit.pills().find(|(_, pill)| *pill == id).map(|(range, _)| range) else { return };
    let n = id.rsplit('-').next().unwrap_or_default();
    let flipped = self::id(!done, n.parse().unwrap_or(0));
    edit.undo_group(|e| {
        e.set_selection(range.start, range.end);
        e.insert_pill(flipped, shown(!done));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_is_read_from_the_start_of_words() {
        assert_eq!(split("[ ] milk"), Some((false, " milk")));
        assert_eq!(split("[x]"), Some((true, "")));
        assert_eq!(split("[X] eggs"), Some((true, " eggs")));
        assert_eq!(split("[ ]milk"), None);
        assert_eq!(split(" [ ] milk"), None);
    }

    #[test]
    fn a_line_that_is_only_a_box() {
        assert!(is_box_only("[ ]"));
        assert!(is_box_only("[x] "));
        assert!(is_box_only("\u{2610}"));
        assert!(!is_box_only("[ ] milk"));
        assert!(!is_box_only("[ ]milk"));
        assert!(!is_box_only("milk"));
    }

    #[test]
    fn numbers_go_on_past_the_ones_in_use() {
        assert_eq!(next([].into_iter()), 0);
        assert_eq!(next(["task-open-0", "task-done-4"].into_iter()), 5);
        assert_eq!(done(&id(true, 2)), Some(true));
        assert_eq!(done("mention"), None);
    }
}
