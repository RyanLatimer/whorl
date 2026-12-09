//! Screenshots of the app, headless, for showing a feature off. Each `tests/shot_*.rs` file uses
//! this and writes PNGs to `target/shots`. Run with `cargo test --test shot_<name> -- --ignored`.
#![allow(dead_code)]

use std::path::PathBuf;

use rune::render::{Gpu, Offscreen, Renderer, OFFSCREEN_FORMAT, write_png};
use rune::{Env, Key, KeyEvent, Mods, Runtime, prefs::Prefs};
use whorl::app::{App, Page};
use whorl::journal::today;

pub struct Shot {
    pub rt: Runtime<App>,
    pub folder: PathBuf,
    size: (u32, u32),
}

impl Shot {
    /// A vault in a fresh folder holding `files` (path relative to the vault, contents), opened on
    /// today. Light or dark with `dark`.
    pub fn new(name: &str, files: &[(&str, &str)], dark: bool) -> Shot {
        let size = (1400u32, 860u32);
        // The vault inside is called Journal, as it is on a real machine, not after a temp folder.
        let folder = std::env::temp_dir().join(format!("whorl-shot-{}-{name}", std::process::id())).join("Journal");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        for (path, text) in files {
            let path = folder.join(path.replace("TODAY", &today().to_string()));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let app = whorl::program(|| App::new(Prefs::memory(), PathBuf::from("/nowhere")));
        let mut rt = app.headless_runtime((size.0 as f32, size.1 as f32), Env::new(dark, 1.0));
        rt.frame(0.0);
        let f = folder.clone();
        rt.update(move |s, tx| {
            *s = App::new(Prefs::memory(), f);
            s.page = Page::File("/nowhere/else".into());
            s.go(Page::Day(today()), tx);
        });
        let mut s = Shot { rt, folder, size };
        s.settle();
        s
    }

    pub fn settle(&mut self) {
        for _ in 0..90 {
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

    pub fn click(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("nothing on the page is called {key}"));
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.settle();
    }

    pub fn go(&mut self, page: Page) {
        self.rt.update(move |s, tx| s.go(page, tx));
        self.settle();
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

impl Drop for Shot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}
