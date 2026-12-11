//! Statistics: the numbers about the writing, and the panel that shows them.

mod shot;

use shot::Shot as Window;

use std::path::PathBuf;

use jiff::ToSpan;
use jiff::civil::{Date, Weekday};
use rune::Key;
use whorl::app::Page;
use whorl::journal::{Journal, today};
use whorl::stats::{self, Totals};

fn date(y: i16, m: i8, d: i8) -> Date {
    Date::new(y, m, d).unwrap()
}

/// A vault in a fresh folder, with a day written for each of `days`.
fn vault(name: &str, days: &[(Date, &str)]) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("whorl-stats-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    for (d, text) in days {
        std::fs::write(folder.join(format!("{d}.whorl")), text).unwrap();
    }
    folder
}

/// Some words, `n` of them, for a day.
fn words(n: usize) -> String {
    format!("{}\n", "word ".repeat(n))
}

#[test]
fn streaks_count_back_from_today_and_wait_for_it_to_be_written() {
    let days = [(date(2026, 11, 1), "a"), (date(2026, 11, 2), "b"), (date(2026, 11, 3), "c"), (date(2026, 11, 4), "d"), (date(2026, 11, 5), "e"), (date(2026, 11, 7), "f"), (date(2026, 12, 7), "g"), (date(2026, 12, 8), "h"), (date(2026, 12, 9), "i")];
    let folder = vault("streaks", &days);
    let j = Journal::open(folder.clone());
    let t = Totals::of(&j, date(2026, 12, 9));
    assert_eq!((t.days, t.current, t.longest), (9, 3, 5));
    assert_eq!(t.first, Some(date(2026, 11, 1)));
    // Tomorrow, nothing written yet: the run still stands through yesterday.
    let t = Totals::of(&j, date(2026, 12, 10));
    assert_eq!(t.current, 3);
    // Two days on, the run is over.
    assert_eq!(Totals::of(&j, date(2026, 12, 11)).current, 0);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn an_empty_journal_has_no_streaks() {
    let folder = vault("empty", &[]);
    let t = Totals::of(&Journal::open(folder.clone()), date(2026, 12, 9));
    assert_eq!((t.words, t.days, t.current, t.longest), (0, 0, 0, 0));
    assert_eq!(t.first, None);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn words_are_what_is_written_and_not_the_marks() {
    let text = "**Walked** to the bakery, and back.\n\n- The bakery has gone\n  - four five\n\nOne — two\n";
    let folder = vault("words", &[(date(2026, 12, 1), text)]);
    let j = Journal::open(folder.clone());
    // A dash on its own is not a word.
    assert_eq!(j.days[&date(2026, 12, 1)].words, 6 + 4 + 2 + 2);
    assert_eq!(Totals::of(&j, date(2026, 12, 1)).words, 14);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_days_shade_follows_its_words() {
    let folder = vault(
        "shades",
        &[(date(2026, 3, 1), "—\n"), (date(2026, 3, 2), &words(150)), (date(2026, 3, 3), &words(250)), (date(2026, 3, 4), &words(500)), (date(2026, 3, 5), &words(900))],
    );
    let j = Journal::open(folder.clone());
    let shade = |d: Date| stats::shade(j.days.get(&d).map(|day| day.words));
    assert_eq!(shade(date(2026, 3, 6)), 0);
    assert_eq!(shade(date(2026, 3, 1)), 1);
    assert_eq!(shade(date(2026, 3, 2)), 1);
    assert_eq!(shade(date(2026, 3, 3)), 2);
    assert_eq!(shade(date(2026, 3, 4)), 3);
    assert_eq!(shade(date(2026, 3, 5)), 4);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn notes_count_too_on_the_day_they_were_last_changed() {
    let today = today();
    let yesterday = today.checked_sub(1.days()).unwrap();
    // A day page yesterday, and a note written just now: its title is not a word in it.
    let folder = vault("notes-counted", &[(yesterday, &words(10))]);
    std::fs::create_dir(folder.join("Notes")).unwrap();
    std::fs::write(folder.join("Notes/Bread.whorl"), format!("# Bread\n\n{}", words(20))).unwrap();
    let j = Journal::open(folder.clone());
    let t = Totals::of(&j, today);
    assert_eq!((t.notes, t.note_words, t.words), (1, 20, 30));
    assert_eq!((t.days, t.current, t.first), (2, 2, Some(yesterday)));
    let by_day = stats::words_by_day(&j);
    assert_eq!(by_day.get(&today), Some(&20));
    assert_eq!(by_day.get(&yesterday), Some(&10));
    assert_eq!(stats::shade(by_day.get(&today).copied()), 1);
    // The year holds both, unless yesterday is still last year.
    let want = if yesterday.year() == today.year() { (2, 30) } else { (1, 20) };
    assert_eq!(stats::year_totals(&j, today.year()), want);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn deleted_pages_still_count_on_the_day_they_were_written() {
    let today = today();
    let folder = vault("deleted", &[(date(2026, 3, 1), &words(5))]);
    std::fs::create_dir_all(folder.join("Deleted/Food")).unwrap();
    // A day deleted twice, a note deleted just now, and one in a deleted folder of notes.
    std::fs::write(folder.join("Deleted/2026-03-01.whorl"), words(10)).unwrap();
    std::fs::write(folder.join("Deleted/2026-03-02 2.whorl"), words(20)).unwrap();
    std::fs::write(folder.join("Deleted/Bread.whorl"), format!("# Bread\n\n{}", words(30))).unwrap();
    std::fs::write(folder.join("Deleted/Food/Soup.whorl"), words(40)).unwrap();
    let mut j = Journal::open(folder.clone());
    assert!(j.notes.is_empty() && j.folders.is_empty(), "deleted notes aren't notes");
    let by_day = stats::words_by_day(&j);
    assert_eq!(by_day.get(&date(2026, 3, 1)), Some(&15));
    assert_eq!(by_day.get(&date(2026, 3, 2)), Some(&20));
    assert_eq!(by_day.get(&today), Some(&70));
    let t = Totals::of(&j, today);
    assert_eq!((t.words, t.notes, t.note_words), (5 + 10 + 20 + 30 + 40, 0, 0));
    // Brought back, it counts once, as a note again.
    std::fs::create_dir(folder.join("Notes")).unwrap();
    std::fs::rename(folder.join("Deleted/Bread.whorl"), folder.join("Notes/Bread.whorl")).unwrap();
    j.refresh();
    assert_eq!(stats::words_by_day(&j).get(&today), Some(&70));
    assert_eq!(Totals::of(&j, today).words, 105);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_year_is_whole_weeks_from_monday_to_monday() {
    let weeks = stats::weeks(2026);
    // January the first is a Thursday, so its week starts on the Monday before, and December the
    // thirty-first is a Thursday too.
    assert_eq!(weeks.len(), 53);
    assert_eq!(weeks[0][0], date(2025, 12, 29));
    assert_eq!(weeks[0][6], date(2026, 1, 4));
    assert_eq!(weeks[52][0], date(2026, 12, 28));
    for week in &weeks {
        assert_eq!(week[0].weekday(), Weekday::Monday);
        assert!(week.windows(2).all(|p| p[0].tomorrow().unwrap() == p[1]));
    }
    let first = date(2026, 1, 1);
    assert!(weeks.iter().flatten().any(|&d| d == first));
    assert!(weeks.iter().flatten().any(|&d| d == date(2026, 12, 31)));
    // Leap years have their own length, too.
    assert_eq!(stats::weeks(2024).len(), 53);
}

#[test]
fn a_year_totals_only_its_own_days() {
    let folder = vault("years", &[(date(2025, 12, 31), &words(30)), (date(2026, 1, 1), &words(10)), (date(2026, 6, 1), &words(20))]);
    let j = Journal::open(folder.clone());
    assert_eq!(stats::year_totals(&j, 2026), (2, 30));
    assert_eq!(stats::year_totals(&j, 2025), (1, 30));
    assert_eq!(stats::year_totals(&j, 2020), (0, 0));
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn streaks_run_across_the_year_and_the_leap_day() {
    let days = [
        (date(2025, 12, 30), "a"),
        (date(2025, 12, 31), "b"),
        (date(2026, 1, 1), "c"),
        (date(2026, 1, 2), "d"),
        (date(2028, 2, 28), "e"),
        (date(2028, 2, 29), "f"),
        (date(2028, 3, 1), "g"),
    ];
    let folder = vault("streaks-year", &days);
    let j = Journal::open(folder.clone());
    assert_eq!((Totals::of(&j, date(2026, 1, 2)).current, Totals::of(&j, date(2026, 1, 2)).longest), (4, 4));
    assert_eq!((Totals::of(&j, date(2028, 3, 1)).current, Totals::of(&j, date(2028, 3, 1)).longest), (3, 4));
    // An empty journal has no streak, no first day and nothing to show.
    let bare = Journal::open(vault("streaks-empty", &[]));
    let t = Totals::of(&bare, date(2026, 1, 2));
    assert_eq!((t.words, t.days, t.first, t.current, t.longest), (0, 0, None, 0, 0));
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn shades_thousands_and_the_year_at_their_edges() {
    let (w199, w200) = (words(199), words(200));
    let folder = vault("shade-edges", &[(date(2026, 1, 1), w199.as_str()), (date(2026, 1, 2), w200.as_str())]);
    let j = Journal::open(folder.clone());
    use whorl::stats::{shade, thousands, weeks, year_totals};
    assert_eq!(shade(None), 0);
    assert_eq!(shade(j.days.get(&date(2026, 1, 1)).map(|d| d.words)), 1);
    assert_eq!(shade(j.days.get(&date(2026, 1, 2)).map(|d| d.words)), 2);
    assert_eq!(year_totals(&j, 2026), (2, 399));
    assert_eq!(year_totals(&j, 1999), (0, 0));
    assert_eq!((thousands(0), thousands(999), thousands(1000), thousands(1234567)), ("0".into(), "999".into(), "1,000".into(), "1,234,567".into()));
    let w = weeks(2026);
    assert!(w.iter().all(|week| week.len() == 7 && week[0].weekday() == Weekday::Monday && week[6].weekday() == Weekday::Sunday));
    assert!(w[0].contains(&date(2026, 1, 1)) && w.last().unwrap().contains(&date(2026, 12, 31)));
    let _ = std::fs::remove_dir_all(folder);
}

// ---- the panel, headless ----

impl Window {

    fn text(&self) -> String {
        self.rt.state.tree.source()
    }
}

#[test]
fn the_panel_opens_from_search_and_a_day_opens_from_its_square() {
    let today = today();
    let before = today.checked_sub(3.days()).unwrap();
    let before = if before.year() == today.year() { before } else { today };
    let mut w = Window::days("open", &[(before, "Then.\n".into()), (today, "Now.\n".into())]);
    w.ctrl('k');
    w.write("statistics");
    w.press(Key::Enter);
    assert_eq!(w.rt.state.stats, Some(today.year()));
    assert!(w.rt.find("stats-dialog").is_some());
    w.click(&format!("stat-{before}"));
    assert_eq!(w.rt.state.page, Page::Day(before));
    assert_eq!(w.rt.state.stats, None);
    assert!(w.rt.find("stats-dialog").is_none());
}

#[test]
fn the_sidebar_button_opens_it_and_escape_closes_it() {
    let mut w = Window::days("button", &[(today(), "Now.\n".into())]);
    w.click("stats-open");
    assert!(w.rt.state.stats.is_some());
    w.press(Key::Escape);
    assert!(w.rt.state.stats.is_none());
}

#[test]
fn typing_while_it_is_open_writes_nothing() {
    let mut w = Window::days("typing", &[(today(), "Now.\n".into())]);
    w.click("stats-open");
    w.write("nothing\n");
    w.press(Key::Enter);
    assert_eq!(w.text(), "Now.\n");
    assert!(w.rt.state.stats.is_some());
}

#[test]
fn the_years_turn_but_not_past_this_one() {
    // A day last year, so there's a year to go back to.
    let mut w = Window::days("years", &[(date(today().year() - 1, 6, 1), "Then.\n".into()), (today(), "Now.\n".into())]);
    let this = today().year();
    w.click("stats-open");
    w.click("stats-earlier");
    assert_eq!(w.rt.state.stats, Some(this - 1));
    w.click("stats-later");
    w.click("stats-later");
    assert_eq!(w.rt.state.stats, Some(this));
}

#[test]
fn thousands_are_grouped() {
    assert_eq!(stats::thousands(0), "0");
    assert_eq!(stats::thousands(999), "999");
    assert_eq!(stats::thousands(1000), "1,000");
    assert_eq!(stats::thousands(48213), "48,213");
    assert_eq!(stats::thousands(1234567), "1,234,567");
}
