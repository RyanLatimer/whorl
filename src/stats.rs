//! The numbers about the writing: words, days written, and how long runs of days have lasted. A
//! year's days go on a grid, a week to a column, each coloured by how much was written.

use jiff::civil::Date;
use jiff::ToSpan;

use crate::journal::{Day, Journal};

/// Words a day has to reach for each shade beyond the first.
const SHADES: [usize; 3] = [200, 400, 800];

/// What the whole journal comes to.
pub struct Totals {
    pub words: usize,
    /// Days with anything written in them.
    pub days: usize,
    /// The first day there's writing on.
    pub first: Option<Date>,
    /// Days running up to today, or to yesterday while today is still empty.
    pub current: usize,
    pub longest: usize,
}

impl Totals {
    /// As of `today`, which is the day the journal is in, not the clock's.
    pub fn of(journal: &Journal, today: Date) -> Totals {
        let days = &journal.days;
        let (mut longest, mut run, mut prev) = (0, 0, None::<Date>);
        for &d in days.keys() {
            run = if prev.and_then(|p| p.tomorrow().ok()) == Some(d) { run + 1 } else { 1 };
            longest = longest.max(run);
            prev = Some(d);
        }
        // A streak still stands through today until today has some writing in it.
        let mut at = Some(today).filter(|t| days.contains_key(t)).or_else(|| today.yesterday().ok());
        let mut current = 0;
        while let Some(d) = at.filter(|d| days.contains_key(d)) {
            current += 1;
            at = d.yesterday().ok();
        }
        Totals { words: days.values().map(|d| d.words).sum(), days: days.len(), first: days.keys().next().copied(), current, longest }
    }
}

/// How many days in `year` have writing in them, and how many words they hold.
pub fn year_totals(journal: &Journal, year: i16) -> (usize, usize) {
    let (Ok(start), Ok(end)) = (Date::new(year, 1, 1), Date::new(year, 12, 31)) else { return (0, 0) };
    journal.days.range(start..=end).fold((0, 0), |(n, w), (_, d)| (n + 1, w + d.words))
}

/// The shade for a day, from none for a day with nothing written to the most for the longest.
pub fn shade(day: Option<&Day>) -> u8 {
    day.map_or(0, |d| 1 + SHADES.iter().filter(|&&n| d.words >= n).count() as u8)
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
