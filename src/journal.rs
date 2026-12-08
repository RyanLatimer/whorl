//! The journal on disk: a folder with one plain Markdown file for each day.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use jiff::civil::Date;
use jiff::{ToSpan, ZonedDateTime};

use crate::tree::Tree;

/// A day runs until four in the morning, so a late night still belongs to the day it was.
const TURNS_AT: i64 = 4;

pub fn today() -> Date {
    day_of(&ZonedDateTime::now())
}

fn day_of(now: &ZonedDateTime) -> Date {
    // Wall-clock hours, so a clock change can't move anything to the wrong day.
    if i64::from(now.hour()) < TURNS_AT { now.date().yesterday().unwrap_or(now.date()) } else { now.date() }
}

/// What the list and search know about a day, without keeping it open.
pub struct Day {
    pub title: String,
    /// Each block's text, in reading order.
    pub blocks: Vec<String>,
}

impl Day {
    pub fn of(t: &Tree) -> Day {
        Day { title: t.title().to_owned(), blocks: t.order().into_iter().map(|id| t[id].body.text.clone()).collect() }
    }
}

pub struct Journal {
    pub folder: PathBuf,
    pub days: BTreeMap<Date, Day>,
}

impl Journal {
    pub fn open(folder: PathBuf) -> Journal {
        let mut days = BTreeMap::new();
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if let Some(date) = date_of(&path)
                && let Ok(source) = std::fs::read_to_string(&path)
                && !source.trim().is_empty()
            {
                days.insert(date, Day::of(&Tree::parse(&source)));
            }
        }
        Journal { folder, days }
    }

    pub fn path(&self, date: Date) -> PathBuf {
        self.folder.join(format!("{date}.whorl"))
    }

    /// The nearest day with something in it on either side of `date`. Today always counts.
    pub fn beside(&self, date: Date, later: bool) -> Option<Date> {
        let now = today();
        if later {
            let next = self.days.range(date..).map(|d| *d.0).find(|&d| d > date);
            next.or((date < now).then_some(now)).map(|d| if date < now { d.min(now) } else { d })
        } else {
            let last = self.days.range(..date).next_back().map(|d| *d.0);
            if date > now { Some(last.map_or(now, |d| d.max(now))) } else { last }
        }
    }

    /// Blocks holding every word of `query`, newest day first: the day, which block, and its text.
    pub fn search(&self, query: &str, limit: usize) -> Vec<(Date, usize, &str)> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut out = Vec::new();
        if words.is_empty() {
            return out;
        }
        for (&date, day) in self.days.iter().rev() {
            for (i, text) in day.blocks.iter().enumerate() {
                let low = text.to_lowercase();
                if words.iter().all(|w| low.contains(w)) {
                    out.push((date, i, text.as_str()));
                    if out.len() == limit {
                        return out;
                    }
                }
            }
        }
        out
    }
}

fn date_of(path: &Path) -> Option<Date> {
    (path.extension()? == "whorl").then(|| path.file_stem()?.to_str()?.parse().ok()).flatten()
}

/// `~/Documents/Journal`, or `~/Journal` for someone who doesn't keep a Documents folder.
pub fn default_folder() -> PathBuf {
    let home = rune::dirs::home().unwrap_or_default();
    let documents = home.join("Documents");
    if documents.is_dir() { documents.join("Journal") } else { home.join("Journal") }
}

/// "Today", "Yesterday", or the date.
pub fn name(date: Date) -> String {
    let now = today();
    if date == now {
        "Today".into()
    } else if now.yesterday().is_ok_and(|y| y == date) {
        "Yesterday".into()
    } else {
        long(date)
    }
}

/// "Monday, December 7", with the year when it isn't this one.
pub fn long(date: Date) -> String {
    let form = if date.year() == today().year() { "%A, %B %-d" } else { "%A, %B %-d, %Y" };
    date.strftime(form).to_string()
}

/// The day `query` names: "today", "yesterday", a weekday, "dec 3" or "2026-12-03".
pub fn named(query: &str) -> Option<Date> {
    let q = query.trim().to_lowercase();
    let now = today();
    match q.as_str() {
        "" => return None,
        "today" => return Some(now),
        "yesterday" => return now.yesterday().ok(),
        "tomorrow" => return now.tomorrow().ok(),
        _ => {}
    }
    if let Ok(date) = q.parse() {
        return Some(date);
    }
    if q.len() >= 3 {
        for back in 1..=7 {
            let day = now.checked_sub(back.days()).ok()?;
            if day.strftime("%A").to_string().to_lowercase().starts_with(&q) {
                return Some(day);
            }
        }
    }
    let (month, rest) = q.split_once(' ')?;
    let mut rest = rest.split([' ', ',']).filter(|r| !r.is_empty());
    let day: i8 = rest.next()?.parse().ok()?;
    let year: Option<i16> = rest.next().and_then(|y| y.parse().ok());
    if month.len() < 3 {
        return None;
    }
    let number = (1..=12).find(|&m| Date::new(2000, m, 1).is_ok_and(|d| d.strftime("%B").to_string().to_lowercase().starts_with(month)))?;
    let this = Date::new(year.unwrap_or(now.year()), number, day).ok()?;
    // A bare date means the last one there was.
    Some(if year.is_none() && this > now { Date::new(now.year() - 1, number, day).unwrap_or(this) } else { this })
}

/// Writes beside the file and then swaps it in, so a crash never leaves half a day.
pub fn write_whole(path: &Path, source: &str) -> std::io::Result<()> {
    // Through a symlink to the file itself, so the swap doesn't replace the link.
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".saving");
    let part = path.with_file_name(name);
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&part)?;
        file.write_all(source.as_bytes())?;
        file.sync_all()?;
    }
    if let Ok(meta) = std::fs::metadata(&path) {
        std::fs::set_permissions(&part, meta.permissions())?;
    }
    std::fs::rename(&part, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_nights_belong_to_the_day_before() {
        let at = |s: &str| day_of(&s.parse::<ZonedDateTime>().unwrap()).to_string();
        assert_eq!(at("2026-12-08T03:59[America/New_York]"), "2026-12-07");
        assert_eq!(at("2026-12-08T04:00[America/New_York]"), "2026-12-08");
        // The night the clocks go back.
        assert_eq!(at("2026-11-01T03:30[America/New_York]"), "2026-10-31");
    }

    #[test]
    fn days_can_be_named() {
        let now = today();
        assert_eq!(named("yesterday"), now.yesterday().ok());
        assert_eq!(named("2025-03-04").unwrap().to_string(), "2025-03-04");
        assert_eq!(named("mar 4, 2025").unwrap().to_string(), "2025-03-04");
        assert!(named("march 4").unwrap() <= now);
        assert!(named("monday").unwrap() < now);
        assert_eq!(named("walked"), None);
        assert_eq!(named("feb 31"), None);
    }

    #[test]
    fn stepping_between_days_skips_empty_ones_and_stops_at_today() {
        let now = today();
        let day = |n: i64| now.checked_sub(n.days()).unwrap();
        let mut j = Journal { folder: PathBuf::new(), days: BTreeMap::new() };
        for n in [3, 9] {
            j.days.insert(day(n), Day::of(&Tree::parse("x")));
        }
        assert_eq!(j.beside(now, false), Some(day(3)));
        assert_eq!(j.beside(day(3), false), Some(day(9)));
        assert_eq!(j.beside(day(9), false), None);
        assert_eq!(j.beside(day(9), true), Some(day(3)));
        assert_eq!(j.beside(day(3), true), Some(now));
        assert_eq!(j.beside(now, true), None);
    }
}
