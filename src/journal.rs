//! The journal on disk: a folder with one plain Markdown file for each day, and one inside it for
//! notes, which are about a subject rather than a day.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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

/// What's open: a day of the journal, a note, or a file from somewhere else.
#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Day(Date),
    Note(PathBuf),
    File(PathBuf),
}

pub struct Note {
    /// Empty until it's given one.
    pub title: String,
    /// What it says, for the list when it has no title, and for search.
    pub text: Day,
    pub changed: SystemTime,
}

impl Note {
    /// What to call it in a list.
    pub fn name(&self) -> &str {
        [self.title.as_str(), &self.text.title].into_iter().find(|s| !s.is_empty()).unwrap_or(UNTITLED)
    }

    fn read(path: &Path) -> Option<Note> {
        let source = std::fs::read_to_string(path).ok().filter(|s| !s.trim().is_empty())?;
        let (title, body) = titled(&source, path);
        let changed = std::fs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        Some(Note { title, text: Day::of(&Tree::parse(body)), changed })
    }
}

pub const UNTITLED: &str = "Untitled";

/// A note's title and the rest of it. The title is the heading it starts with, or else the name
/// of its file.
pub fn titled<'a>(source: &'a str, path: &Path) -> (String, &'a str) {
    let start = source.trim_start_matches(['\u{feff}', '\n', '\r']);
    if let Some(rest) = start.strip_prefix("# ").filter(|_| !crate::tree::is_strands(source)) {
        let (title, body) = rest.split_once('\n').unwrap_or((rest, ""));
        return (title.trim().to_owned(), body);
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let unnamed = stem.strip_prefix(UNTITLED).is_some_and(|n| n.chars().all(|c| c == ' ' || c.is_ascii_digit()));
    (if unnamed { String::new() } else { stem.into_owned() }, source)
}

/// A file in `folder` for something called `title`, which is either `now` or not there yet.
pub fn free(folder: &Path, title: &str, now: Option<&Path>) -> PathBuf {
    // Only what every system allows in a file's name.
    let plain: String = title.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).collect();
    let short: String = plain.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
    let mut stem = short.trim_matches(['.', ' ']);
    if stem.is_empty() || ["con", "prn", "aux", "nul"].contains(&stem.to_lowercase().as_str()) {
        stem = UNTITLED;
    }
    let same = |p: &Path| now.is_some_and(|n| n == p || (n.exists() && n.canonicalize().ok() == p.canonicalize().ok()));
    let names = std::iter::once(stem.to_owned()).chain((2..).map(|n| format!("{stem} {n}")));
    names.map(|n| folder.join(format!("{n}.whorl"))).find(|p| same(p) || !p.exists()).expect("a name nobody has used")
}

pub struct Journal {
    pub folder: PathBuf,
    pub days: BTreeMap<Date, Day>,
    pub notes: BTreeMap<PathBuf, Note>,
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
        let mut journal = Journal { folder, days, notes: BTreeMap::new() };
        for entry in std::fs::read_dir(journal.notes_folder()).into_iter().flatten().flatten() {
            if entry.path().extension().is_some_and(|e| e == "whorl") {
                journal.read_note(&entry.path());
            }
        }
        journal
    }

    pub fn notes_folder(&self) -> PathBuf {
        self.folder.join("Notes")
    }

    /// Where notes go when they're deleted.
    pub fn deleted_folder(&self) -> PathBuf {
        self.folder.join("Deleted")
    }

    pub fn read_note(&mut self, path: &Path) {
        if let Some(note) = Note::read(path) {
            self.notes.insert(path.to_owned(), note);
        }
    }

    /// Every note, the last one written in first.
    pub fn recent_notes(&self) -> Vec<(&PathBuf, &Note)> {
        let mut all: Vec<_> = self.notes.iter().collect();
        all.sort_by_key(|n| std::cmp::Reverse(n.1.changed));
        all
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

    /// Notes with every word of `query` in their title, then blocks with every word in them: the
    /// page, and which block of it. Newest first, notes before days.
    pub fn search(&self, query: &str, limit: usize) -> Vec<(Page, Option<usize>)> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return vec![];
        }
        let has = |text: &str| {
            let low = text.to_lowercase();
            words.iter().all(|w| low.contains(w))
        };
        let notes = self.recent_notes();
        let titles = notes.iter().filter(|n| has(&n.1.title)).map(|n| (Page::Note(n.0.clone()), None));
        let pages = notes.iter().map(|n| (Page::Note(n.0.clone()), &n.1.text)).chain(self.days.iter().rev().map(|d| (Page::Day(*d.0), d.1)));
        let blocks = pages.flat_map(|(page, text)| text.blocks.iter().enumerate().filter(|b| has(b.1)).map(move |b| (page.clone(), Some(b.0))));
        titles.chain(blocks).take(limit).collect()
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
    fn a_note_is_called_by_its_heading_or_its_file() {
        let of = |source: &'static str, file: &str| titled(source, Path::new(file));
        assert_eq!(of("# What is it: really?\n\nOne.\n", "x.whorl"), ("What is it: really?".into(), "\nOne.\n"));
        assert_eq!(of("One.\n", "Bread.whorl"), ("Bread".into(), "One.\n"));
        assert_eq!(of("One.\n", "Untitled 2.whorl"), (String::new(), "One.\n"));
        let file = |title| free(Path::new("/nowhere"), title, None).file_name().unwrap().to_str().unwrap().to_owned();
        assert_eq!(file("What is it: really?"), "What is it really.whorl");
        assert_eq!(file("../.."), "Untitled.whorl");
        assert_eq!(file(""), "Untitled.whorl");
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
        let mut j = Journal { folder: PathBuf::new(), days: BTreeMap::new(), notes: BTreeMap::new() };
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
