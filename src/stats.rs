//! The numbers about the writing: words, days written, and how long runs of days have lasted. A
//! year's days go on a grid, a week to a column, each coloured by how much was written.
//!
//! Day pages are dated by their name. A note has no date, so its words are put on the day it was
//! last changed, which is all that is known about when they were written. What's been deleted
//! still counts: its words were written all the same, and it's kept in the Deleted folder.

use std::collections::BTreeMap;
use std::time::SystemTime;

use jiff::civil::Date;
use jiff::ToSpan;

use crate::journal::{self, Journal};

/// Words a day has to reach for each shade beyond the first.
const SHADES: [usize; 3] = [200, 400, 800];

/// What the whole journal comes to.
pub struct Totals {
    /// Every word written, in day pages and in notes alike, deleted or not.
    pub words: usize,
    /// Days with anything written in them, in a day page or in a note changed that day, deleted
    /// or not.
    pub days: usize,
    /// The first day there's writing on.
    pub first: Option<Date>,
    /// Days running up to today, or to yesterday while today is still empty.
    pub current: usize,
    pub longest: usize,
    /// How many notes there are, not counting deleted ones.
    pub notes: usize,
    /// The words in them.
    pub note_words: usize,
}

impl Totals {
    /// As of `today`, which is the day the journal is in, not the clock's.
    pub fn of(journal: &Journal, today: Date) -> Totals {
        let by_day = words_by_day(journal);
        let (mut longest, mut run, mut prev) = (0, 0, None::<Date>);
        for &d in by_day.keys() {
            run = if prev.and_then(|p| p.tomorrow().ok()) == Some(d) { run + 1 } else { 1 };
            longest = longest.max(run);
            prev = Some(d);
        }
        // A streak still stands through today until today has some writing in it.
        let mut at = Some(today).filter(|t| by_day.contains_key(t)).or_else(|| today.yesterday().ok());
        let mut current = 0;
        while let Some(d) = at.filter(|d| by_day.contains_key(d)) {
            current += 1;
            at = d.yesterday().ok();
        }
        let note_words = journal.notes.values().map(|n| n.text.words).sum();
        Totals {
            words: journal.days.values().map(|d| d.words).sum::<usize>() + note_words + journal.deleted.values().map(|g| g.words).sum::<usize>(),
            days: by_day.len(),
            first: by_day.keys().next().copied(),
            current,
            longest,
            notes: journal.notes.len(),
            note_words,
        }
    }
}

/// How many words were written on each day that has any: a day page's by its date, and a note's
/// on the day it was last changed, and the same for what's in the Deleted folder. A note whose
/// time of changing couldn't be read is in the totals, but on no day.
pub fn words_by_day(journal: &Journal) -> BTreeMap<Date, usize> {
    let mut by_day: BTreeMap<Date, usize> = journal.days.iter().map(|(d, day)| (*d, day.words)).collect();
    for note in journal.notes.values() {
        if note.changed != SystemTime::UNIX_EPOCH {
            *by_day.entry(journal::day_at(note.changed)).or_insert(0) += note.text.words;
        }
    }
    for gone in journal.deleted.values() {
        if let Some(on) = gone.on {
            *by_day.entry(on).or_insert(0) += gone.words;
        }
    }
    by_day
}

/// How many days in `year` have writing in them, and how many words they hold.
pub fn year_totals(journal: &Journal, year: i16) -> (usize, usize) {
    let (Ok(start), Ok(end)) = (Date::new(year, 1, 1), Date::new(year, 12, 31)) else { return (0, 0) };
    words_by_day(journal).range(start..=end).fold((0, 0), |(n, w), (_, words)| (n + 1, w + words))
}

/// The shade for a day, from none for a day with nothing written to the most for the longest.
/// `None` is a day with nothing in it; `Some(0)` is a day something was written on, nothing of it
/// counting as a word.
pub fn shade(words: Option<usize>) -> u8 {
    words.map_or(0, |w| 1 + SHADES.iter().filter(|&&n| w >= n).count() as u8)
}

/// The weeks that `year` falls in, each as its seven days from Monday. The first and last may
/// reach into the years either side.
pub fn weeks(year: i16) -> Vec<[Date; 7]> {
    let Ok(jan) = Date::new(year, 1, 1) else { return vec![] };
    let Ok(dec) = Date::new(year, 12, 31) else { return vec![] };
    let mut monday = jan.checked_sub(i64::from(jan.weekday().to_monday_zero_offset()).days()).ok();
    let mut weeks = vec![];
    while let Some(m) = monday.filter(|m| *m <= dec) {
        weeks.push(std::array::from_fn(|i| m.checked_add((i as i64).days()).unwrap_or(m)));
        monday = m.checked_add(7.days()).ok();
    }
    weeks
}

/// `1234567` as `1,234,567`.
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
