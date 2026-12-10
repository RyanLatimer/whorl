//! Earlier versions of each page, kept in a hidden folder in the vault so they can be looked at and
//! brought back. A version is kept as a page is saved, at most one every few minutes, and as it's
//! opened. The old ones are thinned out as they age.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::ZonedDateTime;
use jiff::civil::DateTime;

/// The folder in the vault that holds the versions, which is hidden from the sidebar.
pub const DIR: &str = ".history";
/// The least time between versions kept as a page is saved. Opening a page keeps one regardless.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// A version's file is named for when it was kept, and sorts by that.
const STAMP: &str = "%Y-%m-%d %H.%M.%S";
const STAMP_LEN: usize = 19;
/// Versions this old or older are thinned out: one a day for a month, then one a month.
const DAYS: i32 = 1;
const MONTHS_OF_DAYS: i32 = 30;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pace {
    /// Only if the newest version is old enough.
    Throttled,
    /// Whatever the newest version is, so long as this one differs.
    Now,
}

/// A version of a page: when it was kept, and where.
#[derive(Clone, Debug)]
pub struct Version {
    pub when: DateTime,
    pub path: PathBuf,
}

/// The folder in `vault` that holds the versions of `page`. None for anything outside the vault.
fn folder(vault: &Path, page: &Path) -> Option<PathBuf> {
    let rel = page.strip_prefix(vault).ok()?;
    if rel.starts_with(DIR) {
        return None;
    }
    Some(vault.join(DIR).join(rel))
}

/// The versions of `page`, the newest first.
pub fn list(vault: &Path, page: &Path) -> Vec<Version> {
    let Some(dir) = folder(vault, page) else { return vec![] };
    let mut all: Vec<Version> = crate::vfs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            let when = DateTime::strptime(STAMP, name.get(..STAMP_LEN)?).ok()?;
            (path.extension()? == "whorl").then_some(Version { when, path })
        })
        .collect();
    // Two kept in the same second are told apart by a number, which makes the name longer.
    all.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| b.path.as_os_str().len().cmp(&a.path.as_os_str().len())).then_with(|| b.path.cmp(&a.path)));
    all
}

/// Keeps `text`, what `page` says, as a version. Nothing is kept for empty text, or when the
/// newest version already says the same. In an encrypted vault the version is sealed as its page is.
pub fn keep(journal: &crate::journal::Journal, page: &Path, text: &str, pace: Pace) {
    let vault = journal.folder.as_path();
    let Some(dir) = folder(vault, page) else { return };
    if text.trim().is_empty() {
        return;
    }
    if let Some(newest) = list(vault, page).first() {
        // Too soon for another version either way, so there's no need to read the newest one
        // just to find it already says this.
        if pace == Pace::Throttled {
            let age = crate::vfs::metadata(&newest.path).and_then(|m| m.modified()).ok().and_then(|t| crate::vfs::now().duration_since(t).ok());
            if age.is_some_and(|a| a < EVERY) {
                return;
            }
        }
        if journal.read_page(&newest.path).is_ok_and(|s| s == text) {
            return;
        }
    }
    let stamp = ZonedDateTime::now().strftime(STAMP).to_string();
    // Two kept in the same second are told apart by a number.
    let path = (1..)
        .map(|n| dir.join(if n == 1 { format!("{stamp}.whorl") } else { format!("{stamp} {n}.whorl") }))
        .find(|p| !crate::vfs::exists(p))
        .expect("a name nobody has used");
    if journal.write_page(&path, text).is_ok() {
        prune(vault, page);
    }
}

/// Thins the versions of `page` out with age: all of today's and yesterday's, the newest of each
/// day for a month, and the newest of each month after that.
fn prune(vault: &Path, page: &Path) {
    let today = ZonedDateTime::now().date();
    let (mut days, mut months) = (HashSet::new(), HashSet::new());
    // The newest comes first, so it's the one kept.
    for v in list(vault, page) {
        let date = v.when.date();
        let age = date.until(today).map_or(0, |span| span.get_days());
        let kept = if age <= DAYS {
            true
        } else if age <= MONTHS_OF_DAYS {
            days.insert(date)
        } else {
            months.insert((date.year(), date.month()))
        };
        if !kept {
            let _ = crate::vfs::remove_file(&v.path);
        }
    }
}

/// What's kept for a page or a folder moves with it, when it's renamed, moved or deleted. `from`
/// and `to` are both inside `vault`.
pub fn follow(vault: &Path, from: &Path, to: &Path) {
    let (Ok(a), Ok(b)) = (from.strip_prefix(vault), to.strip_prefix(vault)) else { return };
    let (a, b) = (vault.join(DIR).join(a), vault.join(DIR).join(b));
    if a == b || !crate::vfs::exists(&a) {
        return;
    }
    if !crate::vfs::exists(&b) {
        if let Some(parent) = b.parent() {
            let _ = crate::vfs::create_dir_all(parent);
        }
        let _ = crate::vfs::rename(&a, &b);
        return;
    }
    // Something's kept there already, so what's kept here goes in beside it.
    for entry in crate::vfs::read_dir(&a).into_iter().flatten().flatten() {
        let there = b.join(entry.file_name());
        if !crate::vfs::exists(&there) {
            let _ = crate::vfs::rename(entry.path(), there);
        }
    }
    let _ = crate::vfs::remove_dir(&a);
}

/// The line a version is listed by: "Today, 14:03".
pub fn label(when: &DateTime) -> String {
    format!("{}, {}", crate::journal::name(when.date()), when.strftime("%H:%M"))
}

/// One line of what changed between a page now and a version of it.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// The same in both.
    Same(String),
    /// In the version, and not in the page now. Bringing it back adds this.
    Added(String),
    /// In the page now, and not in the version. Bringing it back takes this out.
    Removed(String),
}

/// Pairs above this many lines are too many to line up, so they're shown as one change.
const MOST_PAIRS: usize = 4_000_000;

/// What changes from `now` to `version`, line by line, in the order they read.
pub fn changes(now: &str, version: &str) -> Vec<Change> {
    let (a, b): (Vec<&str>, Vec<&str>) = (now.lines().collect(), version.lines().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let mut out: Vec<Change> = a[..head].iter().map(|l| Change::Same(l.to_string())).collect();
    middle(&a[head..a.len() - tail], &b[head..b.len() - tail], &mut out);
    out.extend(a[a.len() - tail..].iter().map(|l| Change::Same(l.to_string())));
    out
}

/// The lines between the same start and end, lined up by their longest common run.
fn middle(a: &[&str], b: &[&str], out: &mut Vec<Change>) {
    let (n, m) = (a.len(), b.len());
    if n * m > MOST_PAIRS {
        out.extend(a.iter().map(|l| Change::Removed(l.to_string())));
        out.extend(b.iter().map(|l| Change::Added(l.to_string())));
        return;
    }
    // `run[i * w + j]` is the longest run of lines in common from a[i..] and b[j..].
    let w = m + 1;
    let mut run = vec![0u32; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            run[i * w + j] = if a[i] == b[j] { run[(i + 1) * w + j + 1] + 1 } else { run[(i + 1) * w + j].max(run[i * w + j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            out.push(Change::Same(a[i].to_string()));
            (i, j) = (i + 1, j + 1);
        } else if j == m || (i < n && run[(i + 1) * w + j] >= run[i * w + j + 1]) {
            out.push(Change::Removed(a[i].to_string()));
            i += 1;
        } else {
            out.push(Change::Added(b[j].to_string()));
            j += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::ToSpan;

    fn text(changes: &[Change]) -> Vec<String> {
        changes
            .iter()
            .map(|c| match c {
                Change::Same(s) => format!(" {s}"),
                Change::Added(s) => format!("+{s}"),
                Change::Removed(s) => format!("-{s}"),
            })
            .collect()
    }

    #[test]
    fn changes_line_up_what_was_added_and_taken_out() {
        let now = "One.\nTwo.\nThree.\nFour.\n";
        let then = "One.\nTwo, earlier.\nThree.\nFive.\nFour.\n";
        assert_eq!(text(&changes(now, then)), [" One.", "-Two.", "+Two, earlier.", " Three.", "+Five.", " Four."]);
        assert_eq!(text(&changes(now, now)).iter().filter(|l| !l.starts_with(' ')).count(), 0);
        assert_eq!(text(&changes("", "New.\n")), ["+New."]);
        assert_eq!(text(&changes("Gone.\n", "")), ["-Gone."]);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("whorl-history-{}-{name}", std::process::id()));
        let _ = crate::vfs::remove_dir_all(&dir);
        crate::vfs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn old_versions_are_thinned_out() {
        let vault = scratch("prune");
        let page = vault.join("Notes/Bread.whorl");
        let dir = vault.join(DIR).join("Notes/Bread.whorl");
        crate::vfs::create_dir_all(&dir).unwrap();
        let today = ZonedDateTime::now().date();
        let at = |days: i64, hour: u32| {
            let date = today.checked_sub(days.days()).unwrap();
            format!("{date} {hour:02}.00.00")
        };
        // Two today, two yesterday, three a week back, and two more than a year ago.
        for name in [at(0, 9), at(0, 15), at(1, 8), at(1, 20), at(7, 8), at(7, 10), at(7, 22), at(400, 9), at(400, 10)] {
            crate::vfs::write(dir.join(format!("{name}.whorl")), name.as_str()).unwrap();
        }
        assert_eq!(list(&vault, &page).len(), 9);
        prune(&vault, &page);
        let left: Vec<String> = list(&vault, &page).iter().map(|v| v.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        // All of the last two days, the newest of the week, and the newest of the year before.
        let want = [at(0, 15), at(0, 9), at(1, 20), at(1, 8), at(7, 22), at(400, 10)];
        assert_eq!(left.len(), want.len(), "{left:?}");
        for (name, want) in left.iter().zip(want) {
            assert!(name.starts_with(&want), "{name} is not {want}");
        }
        let _ = crate::vfs::remove_dir_all(vault);
    }

    #[test]
    fn thinning_keeps_the_newest_of_the_day_at_its_edge() {
        let vault = scratch("prune-edge");
        let page = vault.join("Notes/Bread.whorl");
        let dir = vault.join(DIR).join("Notes/Bread.whorl");
        crate::vfs::create_dir_all(&dir).unwrap();
        let today = ZonedDateTime::now().date();
        let at = |days: i64, hour: u32| format!("{} {hour:02}.00.00", today.checked_sub(days.days()).unwrap());
        for name in [at(29, 8), at(29, 20), at(30, 8), at(30, 21), at(31, 8), at(31, 22), at(32, 8), at(32, 23)] {
            crate::vfs::write(dir.join(format!("{name}.whorl")), name.as_str()).unwrap();
        }
        prune(&vault, &page);
        let left: Vec<String> = list(&vault, &page).iter().map(|v| v.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        // The newest of each day through thirty days back, then the newest of the month: the
        // thirty-second day survives only when its month is not the thirty-first's.
        let mut want = vec![format!("{}.whorl", at(29, 20)), format!("{}.whorl", at(30, 21)), format!("{}.whorl", at(31, 22))];
        let (d31, d32) = (today.checked_sub(31.days()).unwrap(), today.checked_sub(32.days()).unwrap());
        if (d31.year(), d31.month()) != (d32.year(), d32.month()) {
            want.push(format!("{}.whorl", at(32, 23)));
        }
        assert_eq!(left, want);
        let _ = crate::vfs::remove_dir_all(vault);
    }

    #[test]
    fn a_page_keeps_a_version_when_it_changes_and_not_again_too_soon() {
        let vault = scratch("keep");
        let page = vault.join("Notes/Soup.whorl");
        keep(&crate::journal::Journal::open(vault.clone()), &page, "One.\n", Pace::Throttled);
        keep(&crate::journal::Journal::open(vault.clone()), &page, "One.\n", Pace::Now);
        assert_eq!(list(&vault, &page).len(), 1, "the same text isn't kept twice");
        keep(&crate::journal::Journal::open(vault.clone()), &page, "Two.\n", Pace::Throttled);
        assert_eq!(list(&vault, &page).len(), 1, "a new version waits for the throttle");
        keep(&crate::journal::Journal::open(vault.clone()), &page, "Two.\n", Pace::Now);
        let all = list(&vault, &page);
        assert_eq!(all.len(), 2);
        assert_eq!(crate::vfs::read_to_string(&all[0].path).unwrap(), "Two.\n");
        // Nothing's kept for a page outside the vault, or for an empty one.
        keep(&crate::journal::Journal::open(vault.clone()), &vault.join("elsewhere.whorl"), "Nope.\n", Pace::Now);
        keep(&crate::journal::Journal::open(vault.clone()), &vault.join("Notes/Empty.whorl"), "  \n", Pace::Now);
        assert!(!vault.join(DIR).join("Notes/Empty.whorl").exists());
        let _ = crate::vfs::remove_dir_all(vault);
    }

    #[test]
    fn history_goes_where_its_page_goes() {
        let vault = scratch("follow");
        let bread = vault.join("Notes/Bread.whorl");
        keep(&crate::journal::Journal::open(vault.clone()), &bread, "Flour.\n", Pace::Now);
        let kept = vault.join(DIR).join("Notes/Bread.whorl");
        let deleted = vault.join("Deleted/Bread.whorl");
        follow(&vault, &bread, &deleted);
        assert!(!kept.exists() && vault.join(DIR).join("Deleted/Bread.whorl").exists());
        assert_eq!(list(&vault, &deleted).len(), 1);
        // A folder takes what's kept inside it, and a page that's still there keeps its own.
        keep(&crate::journal::Journal::open(vault.clone()), &vault.join("Notes/Food/Soup.whorl"), "Hot.\n", Pace::Now);
        follow(&vault, &vault.join("Notes/Food"), &vault.join("Notes/Meals"));
        assert_eq!(list(&vault, &vault.join("Notes/Meals/Soup.whorl")).len(), 1);
        let _ = crate::vfs::remove_dir_all(vault);
    }
}
