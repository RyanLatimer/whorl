//! The app driven as a person drives it, with no window: a vault in a fresh folder, opened on
//! today, and keys, clicks and typing through the real layout. Every test file uses this one
//! harness; a file adds only the helpers its own tests need, as an `impl` on `Shot`.
//!
//! The `shot_*` files also use it to render PNGs to `target/shots` (`cargo test --test
//! shot_<name> -- --ignored`).
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use rune::render::{Gpu, Offscreen, Renderer, OFFSCREEN_FORMAT, write_png};
use rune::{Env, Key, KeyEvent, Mods, Runtime, prefs::Prefs};
use whorl::app::{App, Page};
use whorl::journal::today;

const SIZE: (f32, f32) = (1400.0, 860.0);

pub struct Shot {
    pub rt: Runtime<App>,
    pub folder: PathBuf,
    size: (u32, u32),
    /// Frames a `settle` runs: fewer for the tests, more before a screenshot.
    frames: usize,
}

impl Drop for Shot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// A fresh folder for a window called `name`, cleared of whatever a last run left there.
fn fresh(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("whorl-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

/// Writes `text` at `folder/path`, making the folders to it.
fn put(folder: &Path, path: &str, text: &str) {
    let path = folder.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

impl Shot {
    /// The window itself: `folder` as the vault, opened on today.
    fn open(folder: PathBuf, size: (f32, f32), dark: bool, frames: usize) -> Shot {
        let app = whorl::program(|| App::new(Prefs::memory(), PathBuf::from("/nowhere")));
        let mut rt = app.headless_runtime(size, Env::new(dark, 1.0));
        rt.frame(0.0);
        let f = folder.clone();
        rt.update(move |s, tx| {
            *s = App::new(Prefs::memory(), f);
            s.page = Page::File("/nowhere/else".into());
            s.go(Page::Day(today()), tx);
        });
        let mut s = Shot { rt, folder, size: (size.0 as u32, size.1 as u32), frames };
        s.settle();
        s
    }

    /// A vault in a fresh folder holding `files` (path relative to the vault, `TODAY` standing
    /// for today's date), opened on today. Light or dark with `dark`. For screenshots, so the
    /// vault inside is called Journal, as it is on a real machine, not after a temp folder.
    pub fn new(name: &str, files: &[(&str, &str)], dark: bool) -> Shot {
        let folder = fresh(&format!("shot-{name}")).join("Journal");
        std::fs::create_dir_all(&folder).unwrap();
        for (path, text) in files {
            put(&folder, &path.replace("TODAY", &today().to_string()), text);
        }
        Shot::open(folder, SIZE, dark, 90)
    }

    /// A journal with `source` as today, or no journal at all while it's empty: the folder is
    /// then not there either, until a page is saved into it.
    pub fn day(name: &str, source: &str) -> Shot {
        Shot::sized(name, source, SIZE)
    }

    pub fn sized(name: &str, source: &str, size: (f32, f32)) -> Shot {
        let folder = fresh(name);
        if !source.is_empty() {
            put(&folder, &format!("{}.whorl", today()), source);
        }
        Shot::open(folder, size, true, 60)
    }

    /// A vault with `source` as today's page (none while it's empty), the folder there either way.
    pub fn day_folder(name: &str, source: &str) -> Shot {
        let folder = fresh(name);
        std::fs::create_dir_all(&folder).unwrap();
        if !source.is_empty() {
            put(&folder, &format!("{}.whorl", today()), source);
        }
        Shot::open(folder, SIZE, true, 60)
    }

    /// A journal with `source` as today's page, written even while it's empty.
    pub fn day_written(name: &str, source: &str) -> Shot {
        let folder = fresh(name);
        put(&folder, &format!("{}.whorl", today()), source);
        Shot::open(folder, SIZE, true, 60)
    }

    /// A journal with `source` as today and `files` beside it, relative to the vault.
    pub fn day_files(name: &str, source: &str, files: &[(&str, &str)]) -> Shot {
        let folder = fresh(name);
        std::fs::create_dir_all(&folder).unwrap();
        if !source.is_empty() {
            put(&folder, &format!("{}.whorl", today()), source);
        }
        for (path, text) in files {
            put(&folder, path, text);
        }
        Shot::open(folder, SIZE, true, 60)
    }

    /// A vault with `files` in it (paths relative to it, `TODAY` standing for today's date),
    /// opened on today.
    pub fn vault(name: &str, files: &[(&str, &str)]) -> Shot {
        let folder = fresh(name);
        for (path, text) in files {
            put(&folder, &path.replace("TODAY", &today().to_string()), text);
        }
        Shot::open(folder, SIZE, true, 60)
    }

    /// A journal with `days` written (each day's text under its date), opened on today.
    pub fn days(name: &str, days: &[(jiff::civil::Date, String)]) -> Shot {
        let folder = fresh(&format!("stats-ui-{name}"));
        std::fs::create_dir_all(&folder).unwrap();
        for (d, text) in days {
            std::fs::write(folder.join(format!("{d}.whorl")), text).unwrap();
        }
        Shot::open(folder, SIZE, true, 60)
    }

    pub fn settle(&mut self) {
        for _ in 0..self.frames {
            self.rt.frame(1.0 / 60.0);
        }
    }

    /// Lets time pass, as it does between a person's actions.
    pub fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds * 60.0) as usize {
            self.rt.frame(1.0 / 60.0);
        }
    }

    pub fn key(&mut self, key: Key, mods: Mods) {
        self.rt.key(KeyEvent { key, mods });
        self.rt.frame(1.0 / 60.0);
        self.rt.frame(1.0 / 60.0);
    }

    pub fn press(&mut self, key: Key) {
        self.key(key, Mods::default());
    }

    pub fn shift(&mut self, key: Key) {
        self.key(key, Mods { shift: true, ..Mods::default() });
    }

    pub fn alt(&mut self, key: Key) {
        self.key(key, Mods { alt: true, ..Mods::default() });
    }

    pub fn ctrl(&mut self, c: char) {
        self.key(Key::Command(c), Mods { cmd: true, ctrl: true, ..Mods::default() });
    }

    /// Types, with `\n` for Enter, `\r` for Ctrl+Enter and `\t` for Tab.
    pub fn write(&mut self, words: &str) {
        for c in words.chars() {
            if c == '\r' {
                self.key(Key::Enter, Mods { cmd: true, ctrl: true, ..Mods::default() });
                continue;
            }
            self.press(match c {
                '\n' => Key::Enter,
                '\t' => Key::Tab,
                c => Key::Text(c.into()),
            });
        }
    }

    fn at(&mut self, x: f32, y: f32) {
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
    }

    pub fn click(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("nothing on the page is called {key}"));
        self.at(x, y);
        self.settle();
    }

    pub fn click_at(&mut self, x: f32, y: f32) {
        self.at(x, y);
        self.settle();
    }

    /// Clicks like `click`, but only lets `seconds` pass afterwards.
    pub fn click_wait(&mut self, key: &str, seconds: f64) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("nothing on the page is called {key}"));
        self.at(x, y);
        self.wait(seconds);
    }

    pub fn right_click(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("nothing on the page is called {key}"));
        self.rt.pointer_move(x, y);
        self.rt.secondary_down(x, y);
        self.rt.secondary_up(x, y);
        self.settle();
    }

    pub fn go(&mut self, page: Page) {
        self.rt.update(move |s, tx| s.go(page, tx));
        self.settle();
    }

    /// Today's page, as a path.
    pub fn file(&self) -> PathBuf {
        self.folder.join(format!("{}.whorl", today()))
    }

    /// The day as it would be saved.
    pub fn source(&self) -> String {
        self.rt.state.tree.source()
    }

    #[track_caller]
    pub fn reads(&self, source: &str) {
        assert_eq!(self.source(), source);
    }

    /// The block the caret is in, as its text.
    pub fn here(&self) -> &str {
        self.rt.state.me.map_or("nowhere", |id| &self.rt.state.tree[id].body.text)
    }

    /// Renders the window to `target/shots/<name>.png` and returns the path.
    pub fn save(&mut self, name: &str) -> PathBuf {
        self.settle();
        let gpu = Gpu::headless();
        let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
        let target = Offscreen::new(&gpu.device, self.size.0, self.size.1);
        renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut self.rt);
        let rgba = target.read(&gpu.device);
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/shots").join(format!("{name}.png"));
        write_png(&path, self.size.0, self.size.1, &rgba).unwrap();
        path
    }
}

/// The text of a file, or nothing when it isn't there to read.
pub fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}
