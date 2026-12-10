//! Screenshots of the lock screen and the encrypt dialog, in a vault called Journal.
//! Run with `cargo test --features shots --test shot_lock -- --ignored`.

use std::path::PathBuf;

use rune::render::{Gpu, Offscreen, Renderer, OFFSCREEN_FORMAT, write_png};
use rune::{Env, Key, KeyEvent, Mods, Runtime, prefs::Prefs};
use whorl::app::{App, Page};
use whorl::journal::today;

/// A window on a vault called Journal, with `files` in it, opened on today. The shared helper
/// names the vault after the test, which the lock screen would show as its title.
struct Shot {
    rt: Runtime<App>,
    root: PathBuf,
}

impl Shot {
    fn new(name: &str, files: &[(&str, &str)]) -> Shot {
        let root = std::env::temp_dir().join(format!("whorl-shot-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join("Journal");
        for (path, text) in files {
            let path = folder.join(path.replace("TODAY", &today().to_string()));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let app = whorl::program(|| App::new(Prefs::memory(), PathBuf::from("/nowhere")));
        let mut rt = app.headless_runtime((1400.0, 860.0), Env::new(false, 1.0));
        rt.frame(0.0);
        rt.update(move |s, tx| {
            *s = App::new(Prefs::memory(), folder);
            s.page = Page::File("/nowhere/else".into());
            s.go(Page::Day(today()), tx);
        });
        let mut s = Shot { rt, root };
        s.settle();
        s
    }

    fn settle(&mut self) {
        for _ in 0..90 {
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn press(&mut self, key: Key) {
        self.rt.key(KeyEvent { key, mods: Mods::default() });
        self.rt.frame(1.0 / 60.0);
        self.rt.frame(1.0 / 60.0);
    }

    fn ctrl(&mut self, c: char) {
        self.rt.key(KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ctrl: true, ..Mods::default() } });
        self.rt.frame(1.0 / 60.0);
        self.rt.frame(1.0 / 60.0);
    }

    fn write(&mut self, words: &str) {
        for c in words.chars() {
            self.press(Key::Text(c.into()));
        }
    }

    /// Renders the window to `target/shots/<name>.png`, as the shared helper does.
    fn save(&mut self, name: &str) -> PathBuf {
        self.settle();
        let gpu = Gpu::headless();
        let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
        let target = Offscreen::new(&gpu.device, 1400, 860);
        renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, &mut self.rt);
        let rgba = target.read(&gpu.device);
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/shots").join(format!("{name}.png"));
        write_png(&path, 1400, 860, &rgba).unwrap();
        path
    }
}

impl Drop for Shot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const DAY: &str = "Walked to work the long way today, down past the canal, which I haven’t done since the spring.

- The water was still enough to show the bridge upside down.
  - I should bring the camera on Thursday.
- Had a long call with Nadia about the flat.
  - She thinks the landlord will agree to a new boiler if we ask in writing.
    - Draft the email tonight.

Bought bread from the bakery on Hale Street. They’ve put the prices up again, but the rye is still the best in the city.
";

const NOTE: &str = "# Bread

Flour, water, salt, and a starter that's been alive longer than the flat.

- Feed it at eight, before work.
";

const PASS: &str = "salt and water";

/// The encrypt dialog, with a passphrase typed in, and then the lock screen once it's encrypted.
#[test]
#[ignore]
fn lock() {
    let mut s = Shot::new("lock", &[("TODAY.whorl", DAY), ("Notes/Bread.whorl", NOTE)]);
    s.ctrl('k');
    s.write("encrypt");
    s.press(Key::Enter);
    s.write(PASS);
    s.press(Key::Enter);
    s.write(PASS);
    s.press(Key::Enter);
    s.settle();
    s.ctrl('l');
    s.save("lock");
}

/// The dialog for choosing the passphrase, before anything is changed.
#[test]
#[ignore]
fn lock_setup() {
    let mut s = Shot::new("lock-setup", &[("TODAY.whorl", DAY), ("Notes/Bread.whorl", NOTE)]);
    s.ctrl('k');
    s.write("encrypt");
    s.press(Key::Enter);
    s.write(PASS);
    s.press(Key::Enter);
    s.write(PASS);
    s.save("lock-setup");
}
