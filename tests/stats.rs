//! Statistics: the numbers about the writing, and the panel that shows them.

use std::path::PathBuf;

use jiff::ToSpan;
use jiff::civil::{Date, Weekday};
use rune::{Env, Key, KeyEvent, Mods, Runtime, prefs::Prefs};
use whorl::app::{App, Page};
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
    let shade = |d: Date| stats::shade(j.days.get(&d));
    assert_eq!(shade(date(2026, 3, 6)), 0);
    assert_eq!(shade(date(2026, 3, 1)), 1);
    assert_eq!(shade(date(2026, 3, 2)), 1);
    assert_eq!(shade(date(2026, 3, 3)), 2);
    assert_eq!(shade(date(2026, 3, 4)), 3);
    assert_eq!(shade(date(2026, 3, 5)), 4);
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

// ---- the panel, headless ----

struct Window {
    rt: Runtime<App>,
    folder: PathBuf,
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Window {
    /// A journal with `days` written, opened on today.
    fn new(name: &str, days: &[(Date, String)]) -> Window {
        let folder = std::env::temp_dir().join(format!("whorl-stats-{}-ui-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        for (d, text) in days {
            std::fs::write(folder.join(format!("{d}.whorl")), text).unwrap();
        }
        let app = whorl::program(|| App::new(Prefs::memory(), PathBuf::from("/nowhere")));
        let mut rt = app.headless_runtime((1400.0, 860.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let f = folder.clone();
        rt.update(move |s, tx| {
            *s = App::new(Prefs::memory(), f);
            s.page = Page::File("/nowhere/else".into());
            s.go(Page::Day(today()), tx);
        });
        let mut w = Window { rt, folder };
        w.settle();
        w
    }

    fn settle(&mut self) {
        for _ in 0..60 {
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn key(&mut self, key: Key, mods: Mods) {
        self.rt.key(KeyEvent { key, mods });
        self.rt.frame(1.0 / 60.0);
        self.rt.frame(1.0 / 60.0);
    }

    fn press(&mut self, key: Key) {
        self.key(key, Mods::default());
    }

    fn ctrl(&mut self, c: char) {
        self.key(Key::Command(c), Mods { cmd: true, ctrl: true, ..Mods::default() });
    }

    fn write(&mut self, words: &str) {
        for c in words.chars() {
            self.press(match c {
                '\n' => Key::Enter,
                c => Key::Text(c.into()),
            });
        }
    }

    fn click(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("nothing on the page is called {key}"));
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.settle();
    }

    fn text(&self) -> String {
        self.rt.state.tree.source()
    }
}

#[test]
fn the_panel_opens_from_search_and_a_day_opens_from_its_square() {
    let today = today();
    let before = today.checked_sub(3.days()).unwrap();
    let before = if before.year() == today.year() { before } else { today };
    let mut w = Window::new("open", &[(before, "Then.\n".into()), (today, "Now.\n".into())]);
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
    let mut w = Window::new("button", &[(today(), "Now.\n".into())]);
    w.click("stats-open");
    assert!(w.rt.state.stats.is_some());
    w.press(Key::Escape);
    assert!(w.rt.state.stats.is_none());
}

#[test]
fn typing_while_it_is_open_writes_nothing() {
    let mut w = Window::new("typing", &[(today(), "Now.\n".into())]);
    w.click("stats-open");
    w.write("nothing\n");
    w.press(Key::Enter);
    assert_eq!(w.text(), "Now.\n");
    assert!(w.rt.state.stats.is_some());
}

#[test]
fn the_years_turn_but_not_past_this_one() {
    // A day last year, so there's a year to go back to.
    let mut w = Window::new("years", &[(date(today().year() - 1, 6, 1), "Then.\n".into()), (today(), "Now.\n".into())]);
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
